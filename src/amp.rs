//! 内蔵アンプ（docs/DESIGN.md §13）。
//!
//! ```text
//! DI（1.0 = 1 V）→ [4 倍] 3 極管の段 × N → トーンスタック → Master → パワーアンプ [1 倍]
//!   → 出力トランス・キャビネット・マイク
//! ```

pub mod cabinet;
pub mod oversample;
pub mod power;
pub mod tonestack;
pub mod triode;

use std::f32::consts::PI;

use crate::patch::Patch;
use cabinet::Cabinet;
use oversample::{Oversampler, FACTOR};
use power::PowerAmp;
use tonestack::ToneStack;
use triode::{TriodeTable, CATHODE_R, GAIN, GAIN_UNBYPASSED, MILLER_CAPACITANCE};

pub const MAX_STAGES: usize = 6;
/// DI の 1.0 を何 V とみなすか（ストラトの強いストロークで数百 mV〜1 V）
const INPUT_VOLTS: f32 = 1.0;
/// グリッド抵抗 [Ω]、Drive の可変抵抗 [Ω]、前の段の出力インピーダンス（rp ∥ Ra）[Ω]
const GRID_STOPPER: f32 = 68e3;
const DRIVE_POT: f32 = 1e6;
const PLATE_OUT: f32 = 38e3;
/// 3 段目より後ろの段のあいだの分圧（実物にない段なので、ゲインが増えすぎないよう固定で絞る）
const EXTRA_STAGE_DIVIDER: f32 = 0.08;
/// 結合コンデンサ [F] と次の段のグリッド抵抗（リーク）[Ω]。ハイパスの角は約 7 Hz
const COUPLING_C: f32 = 22e-9;
const GRID_LEAK: f32 = 1e6;
/// グリッド電流がコンデンサを充電する経路の抵抗（グリッド抵抗 + グリッドとカソードの間）[Ω]
const GRID_CHARGE_R: f32 = GRID_STOPPER + 2e3;
/// 1 段目のカソードのパスコン [F]。Fender は 25 μF（全帯域で利得が出る）、Marshall は 0.68 μF
/// （約 300 Hz より下の利得を下げ、低音が後ろの段で歪みすぎないようにする）。Stack Type で対数補間する
const FIRST_CATHODE_FENDER: f32 = 25e-6;
const FIRST_CATHODE_MARSHALL: f32 = 0.68e-6;
/// パワーアンプが飽和し始める入力 [V]
const POWER_AMP_VOLTS: f32 = 6.0;
/// 出力の基準の大きさ（既定の設定で DI と同じくらいの大きさになるように）
const OUTPUT_SCALE: f32 = 0.9;
/// Drive と Master で上がった利得を出力でどれだけ戻すか（1 = 線形の範囲で完全に戻す）。
/// 歪むと利得は伸びないので、完全には戻さない。DTM で使いやすいよう、
/// 2 つのつまみは主に歪みの量を変え、音量はあまり変えないようにする
const LEVEL_COMPENSATION: f32 = 0.8;
const COMPENSATION_MIN: f32 = 0.25;
const COMPENSATION_MAX: f32 = 16.0;
/// Drive / Master を動かしたときに音がとぎれないよう、なめらかに追う時定数 [s]
const KNOB_SMOOTH: f32 = 0.01;

/// A カーブ（対数）の可変抵抗の分圧比
fn audio_taper(x: f32) -> f32 {
    (10f32.powf(2.0 * x.clamp(0.0, 1.0)) - 1.0) / 99.0
}

pub struct Amp {
    fs: f32,
    os: Oversampler,
    triode: TriodeTable,
    /// 段ごと: ミラー容量のローパス（係数と状態）
    miller_a: [f32; MAX_STAGES],
    miller_y: [f32; MAX_STAGES],
    /// 段の入力にかける結合コンデンサの電圧 [V]（i 段目の前。最後の要素は最後の段の後ろ）
    coupling: [f32; MAX_STAGES + 1],
    /// カソードのパスコンによる低域の棚（ローパスの係数と状態）
    cathode_a: [f32; MAX_STAGES],
    cathode_y: [f32; MAX_STAGES],
    tone: ToneStack,
    power: PowerAmp,
    cab: Cabinet,
    drive: f32,
    master: f32,
    knob_a: f32,
}

impl Amp {
    /// 表を作るので割り当てがある。初期化のときに呼ぶ
    pub fn new(fs: f32) -> Self {
        let hi = fs * FACTOR as f32;
        let mut power = PowerAmp::default();
        power.set_rate(hi);
        Self {
            fs,
            os: Oversampler::new(),
            triode: TriodeTable::new(),
            miller_a: [1.0; MAX_STAGES],
            miller_y: [0.0; MAX_STAGES],
            coupling: [0.0; MAX_STAGES + 1],
            cathode_a: [1.0; MAX_STAGES],
            cathode_y: [0.0; MAX_STAGES],
            tone: ToneStack::default(),
            power,
            cab: Cabinet::new(fs),
            drive: -1.0,
            master: -1.0,
            knob_a: 1.0 - (-1.0 / (KNOB_SMOOTH * fs)).exp(),
        }
    }

    pub fn reset(&mut self) {
        self.os.reset();
        self.miller_y = [0.0; MAX_STAGES];
        self.coupling = [0.0; MAX_STAGES + 1];
        self.cathode_y = [0.0; MAX_STAGES];
        self.tone.reset();
        self.power.reset();
        self.cab.reset();
    }

    /// `buf` をその場で処理する（左）。部屋の反射で広がった右は `right` に書く
    pub fn process(&mut self, p: &Patch, buf: &mut [f32], right: &mut [f32]) {
        let hi = self.fs * FACTOR as f32;
        let stages = p.preamp_stages.clamp(1, MAX_STAGES);
        self.tone.update(p.bass, p.middle, p.treble, p.stack_type, hi);
        self.cab.update(p.speaker_size, p.mic_position, p.mic_distance, p.cab_back, p.room);

        let drive_target = audio_taper(p.drive);
        let master_target = audio_taper(p.master);
        // 既定の位置（Drive 0.5, Master 0.4）での利得を基準にする
        let reference = audio_taper(0.5) * audio_taper(0.4);
        let compensation =
            (reference / (drive_target * master_target).max(1e-6)).powf(LEVEL_COMPENSATION)
                // 上げ切ったときはすでに飽和していて利得が伸びていないので、絞りすぎない
                .clamp(COMPENSATION_MIN, COMPENSATION_MAX);
        if self.drive < 0.0 {
            self.drive = drive_target;
            self.master = master_target;
        }
        // ミラー容量のローパス: 段に入る側のインピーダンス × ミラー容量
        // （2 段目は Drive の可変抵抗の位置で変わるので、ブロックごとに求める）
        for i in 0..stages {
            let r = match i {
                0 => GRID_STOPPER,
                1 => GRID_STOPPER + PLATE_OUT * self.drive + DRIVE_POT * self.drive * (1.0 - self.drive),
                _ => GRID_STOPPER + PLATE_OUT,
            };
            let fc = (1.0 / (2.0 * PI * r * MILLER_CAPACITANCE)).min(0.45 * hi);
            self.miller_a[i] = 1.0 - (-2.0 * PI * fc / hi).exp();
            // パスコンの角の周波数より下では帰還で利得が下がる
            let ck = if i == 0 {
                let t = p.stack_type.clamp(0.0, 1.0);
                FIRST_CATHODE_FENDER.powf(1.0 - t) * FIRST_CATHODE_MARSHALL.powf(t)
            } else {
                p.cathode_cap
            };
            let fk = (1.0 / (2.0 * PI * CATHODE_R * ck)).min(0.45 * hi);
            self.cathode_a[i] = 1.0 - (-2.0 * PI * fk / hi).exp();
        }
        let dt_c = 1.0 / (hi * COUPLING_C);
        let bias = self.triode.bias;
        let shelf = 1.0 - GAIN_UNBYPASSED / GAIN;

        for (x, r) in buf.iter_mut().zip(right.iter_mut()) {
            self.drive += self.knob_a * (drive_target - self.drive);
            self.master += self.knob_a * (master_target - self.master);
            let mut up = [0.0; FACTOR];
            self.os.up(*x * INPUT_VOLTS, &mut up);
            for v in up.iter_mut() {
                let mut s = *v;
                for i in 0..stages {
                    let atten = match i {
                        0 => 1.0,
                        1 => self.drive,
                        _ => EXTRA_STAGE_DIVIDER,
                    };
                    // 前の段からの結合コンデンサ（1 段目はギターから直接）
                    let node = if i == 0 { s } else { s - self.coupling[i] };
                    self.miller_y[i] += self.miller_a[i] * (node * atten - self.miller_y[i]);
                    let g = self.miller_y[i];
                    if i > 0 {
                        // グリッドが正になるとグリッド電流が流れ、コンデンサを速く充電する（ブロッキング）。
                        // ふだんはグリッドリークを通してゆっくり戻る（= 結合コンデンサのハイパス）
                        let grid_current = (g + bias).max(0.0) / GRID_CHARGE_R;
                        self.coupling[i] += dt_c * (node / GRID_LEAK + grid_current);
                    }
                    // カソードのパスコン: 低域だけ利得を GAIN_UNBYPASSED / GAIN に下げる
                    self.cathode_y[i] += self.cathode_a[i] * (g - self.cathode_y[i]);
                    s = self.triode.process(g - shelf * self.cathode_y[i]);
                }
                // 最後の段の後ろの結合コンデンサ（トーンスタックの前）
                let node = s - self.coupling[MAX_STAGES];
                self.coupling[MAX_STAGES] += dt_c * node / GRID_LEAK;
                s = node;
                s = self.tone.process(s);
                s = s * self.master / POWER_AMP_VOLTS;
                *v = self.power.process(s, p.sag);
            }
            let y = self.os.down(&up);
            let (l, rr) = self.cab.process(y);
            let g = OUTPUT_SCALE * compensation;
            *x = l * g;
            *r = rr * g;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 大きな音の後に `delay` 秒置いてから小さな音を流したときの、小さな音への応答の振幅。
    /// キャビネットの共振が運んでくる大きな音の余韻は、小さな音の極性を逆にした 2 台の差で打ち消す
    fn after_burst(delay: f32) -> f32 {
        let p = Patch { drive: 1.0, preamp_stages: 3, room: 0.0, ..Patch::default() };
        let fs = 48_000.0;
        let burst = (0.2 * fs) as usize;
        let gap = (delay * fs) as usize;
        let n = burst + gap + (0.004 * fs) as usize;
        let mut out = [vec![0.0f32; n], vec![0.0f32; n]];
        for (k, sign) in [1.0f32, -1.0].into_iter().enumerate() {
            let mut a = Amp::new(fs);
            let buf = &mut out[k];
            for (i, x) in buf.iter_mut().enumerate() {
                let s = (std::f32::consts::TAU * 1000.0 * i as f32 / fs).sin();
                // 大きな音でグリッドを正に振り、結合コンデンサを充電させる
                *x = if i < burst { s } else { 0.02 * sign * s };
            }
            let mut right = vec![0.0f32; n];
            for (chunk, r) in buf.chunks_mut(32).zip(right.chunks_mut(32)) {
                a.process(&p, chunk, r);
            }
        }
        let tail = n - (0.002 * fs) as usize;
        (tail..n).map(|i| 0.5 * (out[0][i] - out[1][i])).fold(0f32, |m, x| m.max(x.abs()))
    }

    #[test]
    fn loud_burst_blocks_then_recovers() {
        let just_after = after_burst(0.0);
        let later = after_burst(0.4);
        assert!(just_after.is_finite() && later.is_finite());
        assert!(just_after < later * 0.8, "just after {just_after}, later {later}");
    }

    #[test]
    fn small_cathode_cap_thins_the_bass() {
        let tone = |ck: f32, f: f32| {
            let p = Patch { cathode_cap: ck, drive: 0.3, ..Patch::default() };
            let mut a = Amp::new(48_000.0);
            let fs = 48_000.0;
            let n = 24_000;
            let mut buf: Vec<f32> =
                (0..n).map(|i| 0.01 * (std::f32::consts::TAU * f * i as f32 / fs).sin()).collect();
            let mut right = vec![0.0f32; n];
            for (chunk, r) in buf.chunks_mut(32).zip(right.chunks_mut(32)) {
                a.process(&p, chunk, r);
            }
            buf[n / 2..].iter().fold(0f32, |m, x| m.max(x.abs()))
        };
        // 低域だけが下がり、高域は変わらない
        let low = tone(0.1e-6, 150.0) / tone(100e-6, 150.0);
        // 0.1 μF の角は約 2 kHz なので、その上で比べる
        let high = tone(0.1e-6, 8000.0) / tone(100e-6, 8000.0);
        assert!(low < 0.8, "low {low}");
        assert!((high - 1.0).abs() < 0.15, "high {high}");
    }
}
