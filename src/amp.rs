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
use crate::util::filters::DcBlocker;
use cabinet::Cabinet;
use oversample::{Oversampler, FACTOR};
use power::PowerAmp;
use tonestack::ToneStack;
use triode::{TriodeTable, MILLER_CAPACITANCE};

pub const MAX_STAGES: usize = 6;
/// DI の 1.0 を何 V とみなすか（ストラトの強いストロークで数百 mV〜1 V）
const INPUT_VOLTS: f32 = 1.0;
/// グリッド抵抗 [Ω]、Drive の可変抵抗 [Ω]、前の段の出力インピーダンス（rp ∥ Ra）[Ω]
const GRID_STOPPER: f32 = 68e3;
const DRIVE_POT: f32 = 1e6;
const PLATE_OUT: f32 = 38e3;
/// 3 段目より後ろの段のあいだの分圧（実物にない段なので、ゲインが増えすぎないよう固定で絞る）
const EXTRA_STAGE_DIVIDER: f32 = 0.08;
/// 結合コンデンサ 22 nF と次の段のグリッド抵抗 1 MΩ
const COUPLING_HZ: f32 = 7.2;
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
    /// 段ごと: ミラー容量のローパス（係数と状態）、結合コンデンサ
    miller_a: [f32; MAX_STAGES],
    miller_y: [f32; MAX_STAGES],
    coupling: [DcBlocker; MAX_STAGES],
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
        let mut coupling = [DcBlocker::default(); MAX_STAGES];
        for c in coupling.iter_mut() {
            c.set_cutoff(COUPLING_HZ, hi);
        }
        let mut power = PowerAmp::default();
        power.set_rate(hi);
        Self {
            fs,
            os: Oversampler::new(),
            triode: TriodeTable::new(),
            miller_a: [1.0; MAX_STAGES],
            miller_y: [0.0; MAX_STAGES],
            coupling,
            tone: ToneStack::default(),
            power,
            cab: Cabinet::default(),
            drive: -1.0,
            master: -1.0,
            knob_a: 1.0 - (-1.0 / (KNOB_SMOOTH * fs)).exp(),
        }
    }

    pub fn reset(&mut self) {
        self.os.reset();
        self.miller_y = [0.0; MAX_STAGES];
        for c in self.coupling.iter_mut() {
            c.reset();
        }
        self.tone.reset();
        self.power.reset();
        self.cab.reset();
    }

    /// `buf` をその場で処理する
    pub fn process(&mut self, p: &Patch, buf: &mut [f32]) {
        let hi = self.fs * FACTOR as f32;
        let stages = p.preamp_stages.clamp(1, MAX_STAGES);
        self.tone.update(p.bass, p.middle, p.treble, p.stack_type, hi);
        self.cab.update(p.speaker_size, p.mic_position, p.mic_distance, self.fs);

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
        }

        for x in buf.iter_mut() {
            self.drive += self.knob_a * (drive_target - self.drive);
            self.master += self.knob_a * (master_target - self.master);
            let mut up = [0.0; FACTOR];
            self.os.up(*x * INPUT_VOLTS, &mut up);
            for v in up.iter_mut() {
                let mut s = *v;
                for i in 0..stages {
                    s *= match i {
                        0 => 1.0,
                        1 => self.drive,
                        _ => EXTRA_STAGE_DIVIDER,
                    };
                    self.miller_y[i] += self.miller_a[i] * (s - self.miller_y[i]);
                    s = self.triode.process(self.miller_y[i]);
                    s = self.coupling[i].process(s);
                }
                s = self.tone.process(s);
                s = s * self.master / POWER_AMP_VOLTS;
                *v = self.power.process(s, p.sag);
            }
            let y = self.os.down(&up);
            *x = self.cab.process(y) * OUTPUT_SCALE * compensation;
        }
    }
}
