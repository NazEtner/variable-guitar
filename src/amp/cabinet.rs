//! 出力トランス・キャビネット・マイク・部屋（docs/DESIGN.md §13.3, §13.4）。すべて線形なので元のレートで回す。
//!
//! - 出力トランス: 低域と高域の帯域
//! - スピーカーの最低共振 f_s と箱（密閉 ↔ 開放）
//! - コーン: 縁を固定した円板のモード (m, n) を共振器として並べ、ピストン運動の上に足す。
//!   周波数は固有値 λ²_{mn} の比と口径で決まり（f ∝ 1/a²）、マイクの下のモードの形で重みが決まる
//! - センターキャップ: 中心の小さなドームが別に高域を出す
//! - マイク: 距離で床の反射と近接効果。部屋の壁・天井の鏡像音源から左右のマイクへの初期反射を足し、ここでステレオになる

use std::f32::consts::PI;

use crate::util::filters::Biquad;
use crate::util::rng::hash_bipolar;

/// 12 インチのときの最低共振 [Hz] と、最初の分割振動 (0, 1) の周波数 [Hz]
const FS_12IN: f32 = 85.0;
const BREAKUP_12IN: f32 = 1100.0;
/// 縁を固定した円板のモード（周方向の次数 m, λ²）。周波数は λ² に比例する
const PLATE: [(u32, f64); 16] = [
    (0, 10.216),
    (1, 21.260),
    (2, 34.877),
    (0, 39.771),
    (3, 51.030),
    (1, 60.829),
    (4, 69.666),
    (2, 84.583),
    (0, 89.104),
    (5, 90.739),
    (3, 111.02),
    (6, 114.21),
    (1, 120.08),
    (4, 140.11),
    (2, 153.81),
    (0, 158.18),
];
/// 紙のコーンの Q と、分割振動の強さ
const CONE_Q: f32 = 6.0;
const BREAKUP_GAIN: f32 = 1.4;
/// ピストン運動の音圧が落ち始める周波数（最初の分割振動に対する比）
const PISTON_RATIO: f32 = 2.5;
/// コーン全体（ボイスコイルのインダクタンスと、高い周波数ほど増える紙の内部損失）で
/// 高域が急に落ち始める周波数（最初の分割振動に対する比）。12 インチで約 5 kHz
const ROLLOFF_RATIO: f32 = 4.5;
/// ボイスコイルは中心を押すので、軸対称でないモードはコーンのむらの分だけ（この割合で）鳴る
const ASYMMETRIC_DRIVE: f32 = 0.3;
/// センターキャップの共振（12 インチのとき）[Hz] と強さ
const DUST_CAP_12IN: f32 = 6000.0;
const DUST_CAP_GAIN: f32 = 0.15;
/// 密閉箱の内部の定在波（箱の寸法 0.70 × 0.50 × 0.28 m の半波長）[Hz] と山の高さ [dB]
const BOX_MODES: [f32; 3] = [245.0, 343.0, 612.0];
const BOX_GAIN_DB: f32 = 2.5;
/// 開放型で背面の音が回り込んで打ち消し始める周波数（12 インチのとき）[Hz]
const DIPOLE_12IN: f32 = 180.0;
/// キャビネットの中心の床からの高さ [m]
const CAB_HEIGHT: f32 = 0.35;
const SPEED_OF_SOUND: f32 = 343.0;
const FLOOR_REFLECTION: f32 = 0.7;
/// 部屋の寸法 [m]、キャビネット（音源）と左右のルームマイクの位置 [m]
const ROOM: [f32; 3] = [5.0, 4.0, 3.0];
const SOURCE: [f32; 3] = [1.2, 2.0, 0.35];
const ROOM_MICS: [[f32; 3]; 2] = [[2.7, 1.6, 1.4], [2.7, 2.5, 1.5]];
const WALL_REFLECTION: f32 = 0.7;
/// 壁で吸われて高域が落ちる [Hz]
const WALL_DAMP_HZ: f32 = 5000.0;
/// 遅延線の長さ [s]（部屋の反射の最長の経路が収まる）
const MAX_DELAY_S: f32 = 0.05;
const ROOM_TAPS: usize = 7;

/// RBJ の双二次フィルタ
fn rbj(kind: &str, f: f32, q: f32, gain_db: f32, fs: f32) -> ([f32; 3], [f32; 2]) {
    let w = 2.0 * PI * (f / fs).min(0.49);
    let (sn, cs) = w.sin_cos();
    let alpha = sn / (2.0 * q);
    let a = 10f32.powf(gain_db / 40.0);
    let (b, a_) = match kind {
        "lp" => ([(1.0 - cs) / 2.0, 1.0 - cs, (1.0 - cs) / 2.0], [1.0 + alpha, -2.0 * cs, 1.0 - alpha]),
        "hp" => ([(1.0 + cs) / 2.0, -(1.0 + cs), (1.0 + cs) / 2.0], [1.0 + alpha, -2.0 * cs, 1.0 - alpha]),
        // 山の高さが 1 の帯域通過
        "bp" => ([alpha, 0.0, -alpha], [1.0 + alpha, -2.0 * cs, 1.0 - alpha]),
        _ => (
            [1.0 + alpha * a, -2.0 * cs, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * cs, 1.0 - alpha / a],
        ),
    };
    let n = a_[0];
    ([b[0] / n, b[1] / n, b[2] / n], [a_[1] / n, a_[2] / n])
}

/// 第 1 種ベッセル関数 J_m と変形ベッセル関数 I_m（べき級数。ここで使う x ≤ 13 なら十分）
fn bessel(m: u32, x: f64, modified: bool) -> f64 {
    let half = x / 2.0;
    let mut term = half.powi(m as i32) / (1..=m).map(|k| k as f64).product::<f64>();
    let mut sum = term;
    for k in 1..60 {
        term *= half * half / (k as f64 * (k + m) as f64);
        if !modified {
            term = -term;
        }
        sum += term;
        if term.abs() < 1e-15 * sum.abs().max(1e-300) {
            break;
        }
    }
    sum
}

/// 縁を固定した円板のモードの形（半径 ρ = r/a での値）
fn plate_shape(m: u32, lambda2: f64, rho: f64) -> f64 {
    let l = lambda2.sqrt();
    bessel(m, l * rho, false) - bessel(m, l, false) / bessel(m, l, true) * bessel(m, l * rho, true)
}

/// 長さを変えずに使う遅延線（分数の遅れは線形補間）
struct DelayLine {
    buf: Box<[f32]>,
    pos: usize,
}

impl DelayLine {
    fn new(len: usize) -> Self {
        Self { buf: vec![0.0; len.max(4)].into_boxed_slice(), pos: 0 }
    }

    #[inline]
    fn push(&mut self, x: f32) {
        self.pos = (self.pos + 1) % self.buf.len();
        self.buf[self.pos] = x;
    }

    #[inline]
    fn read(&self, delay: f32) -> f32 {
        let n = self.buf.len();
        let d = delay.clamp(0.0, (n - 2) as f32);
        let i = d as usize;
        let f = d - i as f32;
        let a = self.buf[(self.pos + n - i) % n];
        let b = self.buf[(self.pos + n - i - 1) % n];
        a + f * (b - a)
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
    }
}

pub struct Cabinet {
    fs: f32,
    ot_hp: Biquad,
    ot_lp: Biquad,
    resonance: Biquad,
    box_modes: [Biquad; 3],
    dipole_a: f32,
    dipole_y: f32,
    dipole_amount: f32,
    piston: Biquad,
    cone: [Biquad; PLATE.len()],
    cone_gain: [f32; PLATE.len()],
    /// モードの形の最大値と、円板全体での平均（マイクによらないので最初に求めておく）
    shape_peak: [f64; PLATE.len()],
    shape_mean: [f64; PLATE.len()],
    rolloff: [Biquad; 2],
    dust_cap: Biquad,
    dust_cap_gain: f32,
    /// 近接効果（低域の棚）
    prox_a: f32,
    prox_y: f32,
    prox_gain: f32,
    /// 近いマイクと床の反射、部屋の反射に使う遅延線
    delay: DelayLine,
    reflect_delay: f32,
    reflect_gain: f32,
    room_delay: [[f32; ROOM_TAPS]; 2],
    room_gain: [[f32; ROOM_TAPS]; 2],
    room_lp_a: f32,
    room_lp_y: [f32; 2],
    key: [f32; 6],
}

impl Cabinet {
    /// 遅延線を確保するので初期化のときに呼ぶ
    pub fn new(fs: f32) -> Self {
        let shape_peak = PLATE.map(|(m, l2)| {
            (0..=50).map(|i| plate_shape(m, l2, i as f64 / 50.0).abs()).fold(0.0, f64::max)
        });
        let mut shape_mean = [0.0; PLATE.len()];
        for (k, &(m, l2)) in PLATE.iter().enumerate() {
            if m == 0 {
                shape_mean[k] = (0..100)
                    .map(|i| {
                        let r = (i as f64 + 0.5) / 100.0;
                        2.0 * r * plate_shape(0, l2, r) / 100.0
                    })
                    .sum::<f64>()
                    / shape_peak[k];
            }
        }
        Self {
            fs,
            ot_hp: Biquad::default(),
            ot_lp: Biquad::default(),
            resonance: Biquad::default(),
            box_modes: [Biquad::default(); 3],
            dipole_a: 0.0,
            dipole_y: 0.0,
            dipole_amount: 0.0,
            piston: Biquad::default(),
            cone: [Biquad::default(); PLATE.len()],
            cone_gain: [0.0; PLATE.len()],
            shape_peak,
            shape_mean,
            rolloff: [Biquad::default(); 2],
            dust_cap: Biquad::default(),
            dust_cap_gain: 0.0,
            prox_a: 0.0,
            prox_y: 0.0,
            prox_gain: 0.0,
            delay: DelayLine::new((MAX_DELAY_S * fs) as usize + 4),
            reflect_delay: 1.0,
            reflect_gain: 0.0,
            room_delay: [[0.0; ROOM_TAPS]; 2],
            room_gain: [[0.0; ROOM_TAPS]; 2],
            room_lp_a: 0.0,
            room_lp_y: [0.0; 2],
            key: [f32::NAN; 6],
        }
    }

    /// `size` はスピーカーの口径 [inch]、`mic_pos` 0 = センター … 1 = 端、`mic_dist` [m]、
    /// `back` 0 = 密閉 … 1 = 開放、`room` 部屋の反射の量
    pub fn update(&mut self, size: f32, mic_pos: f32, mic_dist: f32, back: f32, room: f32) {
        let key = [size, mic_pos, mic_dist, back, room, self.fs];
        if key == self.key {
            return;
        }
        self.key = key;
        let fs = self.fs;
        let ny = 0.45 * fs;
        let (b, a) = rbj("hp", 60.0, 0.6, 0.0, fs);
        self.ot_hp.set(b, a);
        let (b, a) = rbj("lp", 15_000f32.min(ny), 0.6, 0.0, fs);
        self.ot_lp.set(b, a);

        let rel = 12.0 / size;
        let closed = 1.0 - back;
        // 密閉箱は中の空気がばねになって f_s が上がり、共振が鋭くなる
        let f_s = FS_12IN * rel * (1.0 + 0.3 * closed);
        let (b, a) = rbj("hp", f_s.min(ny), 0.7 + 0.6 * closed, 0.0, fs);
        self.resonance.set(b, a);
        for (f, &fm) in self.box_modes.iter_mut().zip(&BOX_MODES) {
            let (b, a) = rbj("peak", fm.min(ny), 6.0, BOX_GAIN_DB * closed, fs);
            f.set(b, a);
        }
        // 開放型: 背面の逆相の音が回り込み、低域を打ち消す（1 次のハイパスに近づける）
        self.dipole_a = 1.0 - (-2.0 * PI * (DIPOLE_12IN * rel).min(ny) / fs).exp();
        self.dipole_amount = back;

        // コーン: ピストン運動は最初の分割振動のあたりから落ちる
        let base = BREAKUP_12IN * rel * rel;
        let (b, a) = rbj("lp", (base * PISTON_RATIO).min(ny), 0.7, 0.0, fs);
        self.piston.set(b, a);
        // マイクの下の半径。近いマイクはその点の速度、遠いマイクはコーン全体の平均を拾う
        let rho = (0.1 + 0.85 * mic_pos) as f64;
        let a_radius = size * 0.0254 * 0.5;
        let far = (mic_dist / (mic_dist + a_radius)) as f64;
        for (k, &(m, l2)) in PLATE.iter().enumerate() {
            let fk = base * (l2 / PLATE[0].1) as f32;
            if fk >= ny {
                self.cone_gain[k] = 0.0;
                continue;
            }
            let (b, a) = rbj("bp", fk, CONE_Q, 0.0, fs);
            self.cone[k].set(b, a);
            // 形の最大値で正規化した、マイクの下での値と、円板全体での平均（m > 0 は 0）
            let near = plate_shape(m, l2, rho) / self.shape_peak[k];
            let pick = (1.0 - far) * near + far * self.shape_mean[k];
            let drive = if m == 0 { 1.0 } else { ASYMMETRIC_DRIVE * hash_bipolar(31, k as u32) };
            // 同じ力で押しても、高いモードほど動く質量の割に速度が出ない（質量則で 1/f）
            self.cone_gain[k] = BREAKUP_GAIN * drive * pick as f32 * base / fk;
        }
        let fr = (base * ROLLOFF_RATIO).min(ny);
        for (i, f) in self.rolloff.iter_mut().enumerate() {
            let (b, a) = rbj("lp", fr, [0.54, 1.31][i], 0.0, fs);
            f.set(b, a);
        }
        let (b, a) = rbj("bp", (DUST_CAP_12IN * rel).min(ny), 2.0, 0.0, fs);
        self.dust_cap.set(b, a);
        // センターキャップの正面でいちばん強く、端へ行くと聞こえなくなる
        self.dust_cap_gain = DUST_CAP_GAIN * (1.0 - mic_pos).powi(2) * (1.0 - far as f32 * 0.5);

        // 近接効果: 近いほど 150 Hz より下が持ち上がる
        self.prox_a = 1.0 - (-2.0 * PI * 150.0 / fs).exp();
        self.prox_gain = (0.03 / mic_dist).min(2.0);
        // 床の反射: 経路の差だけ遅れ、距離に反比例して弱まる
        let path = (mic_dist * mic_dist + 4.0 * CAB_HEIGHT * CAB_HEIGHT).sqrt();
        self.reflect_delay = (path - mic_dist) / SPEED_OF_SOUND * fs;
        self.reflect_gain = FLOOR_REFLECTION * mic_dist / path;

        // 部屋: ルームマイクへの直接音と、6 面の鏡像音源（1 次反射）
        for (ch, mic) in ROOM_MICS.iter().enumerate() {
            let dist = |p: [f32; 3]| ((p[0] - mic[0]).powi(2) + (p[1] - mic[1]).powi(2) + (p[2] - mic[2]).powi(2)).sqrt();
            let mut taps = [(dist(SOURCE), 1.0); ROOM_TAPS];
            for axis in 0..3 {
                for wall in 0..2 {
                    let mut img = SOURCE;
                    img[axis] = if wall == 0 { -SOURCE[axis] } else { 2.0 * ROOM[axis] - SOURCE[axis] };
                    taps[1 + axis * 2 + wall] = (dist(img), WALL_REFLECTION);
                }
            }
            for (i, (d, r)) in taps.iter().enumerate() {
                // 近いマイクより後に届く分だけ遅らせ、距離に反比例して弱める（1 m で 1）
                self.room_delay[ch][i] = ((d - mic_dist) / SPEED_OF_SOUND * fs).max(1.0);
                self.room_gain[ch][i] = room * r / d.max(0.5);
            }
        }
        self.room_lp_a = 1.0 - (-2.0 * PI * WALL_DAMP_HZ.min(ny) / fs).exp();
    }

    /// 1 サンプルを処理し、左右のマイクの出力を返す
    #[inline]
    pub fn process(&mut self, x: f32) -> (f32, f32) {
        let mut y = self.ot_lp.process(self.ot_hp.process(x));
        y = self.resonance.process(y);
        for f in self.box_modes.iter_mut() {
            y = f.process(y);
        }
        self.dipole_y += self.dipole_a * (y - self.dipole_y);
        y -= self.dipole_amount * self.dipole_y;

        // ピストン運動 + 分割振動のモード
        let mut cone = self.piston.process(y);
        for (f, g) in self.cone.iter_mut().zip(&self.cone_gain) {
            if *g != 0.0 {
                cone += g * f.process(y);
            }
        }
        for f in self.rolloff.iter_mut() {
            cone = f.process(cone);
        }
        let mut out = cone + self.dust_cap_gain * self.dust_cap.process(y);

        self.prox_y += self.prox_a * (out - self.prox_y);
        out += self.prox_gain * self.prox_y;

        self.delay.push(out);
        let close = (out + self.reflect_gain * self.delay.read(self.reflect_delay)) / (1.0 + self.reflect_gain);
        let mut lr = [close; 2];
        for ch in 0..2 {
            let mut r = 0.0;
            for i in 0..ROOM_TAPS {
                r += self.room_gain[ch][i] * self.delay.read(self.room_delay[ch][i]);
            }
            self.room_lp_y[ch] += self.room_lp_a * (r - self.room_lp_y[ch]);
            lr[ch] += self.room_lp_y[ch];
        }
        (lr[0], lr[1])
    }

    pub fn reset(&mut self) {
        self.ot_hp.reset();
        self.ot_lp.reset();
        self.resonance.reset();
        self.piston.reset();
        for f in self.box_modes.iter_mut().chain(self.cone.iter_mut()).chain(self.rolloff.iter_mut()) {
            f.reset();
        }
        self.dust_cap.reset();
        self.dipole_y = 0.0;
        self.prox_y = 0.0;
        self.room_lp_y = [0.0; 2];
        self.delay.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bessel_values() {
        // J0(2.4048) ≈ 0（最初の零点）、I0(1) ≈ 1.26607
        assert!(bessel(0, 2.404_825_6, false).abs() < 1e-6);
        assert!((bessel(0, 1.0, true) - 1.266_066).abs() < 1e-5);
        assert!((bessel(1, 1.0, false) - 0.440_051).abs() < 1e-5);
    }

    #[test]
    fn clamped_plate_edge_is_still() {
        for &(m, l2) in PLATE.iter() {
            assert!(plate_shape(m, l2, 1.0).abs() < 1e-6, "({m}, {l2})");
        }
    }

    /// インパルス応答の、`f` を中心とする 1/3 オクターブの平均の大きさ [dB]
    fn band_db(ir: &[f32], f: f32, fs: f32) -> f32 {
        let mut acc = 0.0;
        for k in 0..9 {
            let w = std::f32::consts::TAU * f * 2f32.powf((k as f32 - 4.0) / 24.0) / fs;
            let (mut re, mut im) = (0.0f32, 0.0f32);
            for (i, x) in ir.iter().enumerate() {
                re += x * (w * i as f32).cos();
                im -= x * (w * i as f32).sin();
            }
            acc += re * re + im * im;
        }
        10.0 * (acc / 9.0).log10()
    }

    #[test]
    fn twelve_inch_rolls_off_above_five_khz() {
        let fs = 48_000.0;
        let mut c = Cabinet::new(fs);
        c.update(12.0, 0.3, 0.05, 0.0, 0.0);
        let ir: Vec<f32> = (0..1 << 14).map(|i| c.process(if i == 0 { 1.0 } else { 0.0 }).0).collect();
        let mid = band_db(&ir, 1000.0, fs);
        // 中域から 3 kHz まではほぼ平らで、その上は急に落ちる（分割振動の山が高域に残らない）
        assert!((band_db(&ir, 3000.0, fs) - mid).abs() < 8.0);
        assert!(band_db(&ir, 8000.0, fs) < mid - 20.0);
        assert!(band_db(&ir, 12_000.0, fs) < band_db(&ir, 8000.0, fs) - 5.0);
    }

    #[test]
    fn room_makes_stereo_and_stays_finite() {
        let mut c = Cabinet::new(48_000.0);
        c.update(12.0, 0.3, 0.05, 0.0, 0.5);
        let (mut dl, mut dr) = (0f32, 0f32);
        for i in 0..48_000 {
            let x = if i == 0 { 1.0 } else { 0.0 };
            let (l, r) = c.process(x);
            assert!(l.is_finite() && r.is_finite());
            dl += l.abs();
            dr += (l - r).abs();
        }
        assert!(dl > 0.0 && dr > 0.01 * dl, "{dl} {dr}");
        // 部屋がなければ左右は同じ
        let mut c = Cabinet::new(48_000.0);
        c.update(12.0, 0.3, 0.05, 0.0, 0.0);
        for i in 0..4800 {
            let (l, r) = c.process(if i == 0 { 1.0 } else { 0.0 });
            assert_eq!(l, r);
        }
    }
}

