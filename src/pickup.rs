//! 磁気ピックアップ（docs/DESIGN.md §5）:
//!
//! ```text
//! 弦の変位と速度（モード和、開口の幅で平均）→ 磁束の非線形 Φ(u, r) の時間微分 → ピックアップの組み合わせ → コイルの RLC
//! ```
//!
//! 磁石は弦を引き寄せる負のばねでもあり、垂直偏波の周波数を少し下げる（string.rs が `magnet_stiffness` と `pull_weight` で使う）。
//!
//! 部屋の交流の磁界がコイルに起こす電圧（ハム、§8.6）も、弦の信号と一緒に RLC の前に足す（`Hum`）。

use std::f32::consts::PI;

use crate::patch::Patch;
use crate::util::filters::Biquad;
use crate::util::rng::hash_bipolar;

/// コイルの直流抵抗 [Ω/H]（巻き数が増えると L と一緒に R も増える。3 H で 6 kΩ）
const COIL_R_PER_HENRY: f32 = 2000.0;
/// ボリュームポット 250 kΩ とアンプの入力 1 MΩ の並列
const LOAD_R: f32 = 200e3;
/// ポールピースの半径 [m]。磁束を Φ ∝ 1/((h − u)² + r² + a²) とするときの a
const POLE_RADIUS: f32 = 2.4e-3;
/// 既定の高さ [m]。ここでの小さな振幅の感度を 1 にそろえる
const HEIGHT_REF: f32 = 2.5e-3;
/// 既定の高さ・Magnet Strength 1・断面積 1 mm² の弦にかかる引力の負のばね [N/m]
const MAGNET_PULL: f32 = 10.0;
const PULL_AREA: f32 = 1e-6;

/// ハムの倍音の数
const HUM_HARMONICS: usize = 11;
/// 部屋の磁界の第 n 倍音の大きさ（奇数次が多い）。電圧は微分なのでさらに n 倍になる
const HUM_FIELD: [f32; HUM_HARMONICS] = [1.0, 0.02, 0.25, 0.01, 0.12, 0.0, 0.06, 0.0, 0.03, 0.0, 0.015];
/// Hum = 1 のときの電圧の RMS [V]
const HUM_VOLTS: f32 = 3e-3;
/// ハムバッカーの 2 つのコイルの差（一様な磁界でも打ち消し残る割合）と、
/// 磁界の音源までの距離 [m]（磁界 ∝ 1/d³ なので、間隔 s のコイルで強さが 3s/d 違う）
const HUMBUCK_MISMATCH: f32 = 0.03;
const HUM_SOURCE_DISTANCE: f32 = 1.0;

/// ハムの電圧（DESIGN §8.6「ハムの実装の方針」）。基本の位相を回し、倍音は複素数の掛け算で作る
#[derive(Clone, Copy, Debug)]
pub struct Hum {
    /// 第 n 倍音の cos・sin の係数（RMS が 1 になるようにそろえてある）
    coef: [(f32, f32); HUM_HARMONICS],
    /// 基本の位相（e^{iθ}）と、1 サンプルの回転
    re: f32,
    im: f32,
    step: (f32, f32),
    key: (bool, f32),
    /// 今の大きさ（RLC の前の単位で）
    gain: f32,
}

impl Default for Hum {
    fn default() -> Self {
        let mut coef = [(0.0, 0.0); HUM_HARMONICS];
        let mut power = 0.0;
        for (i, c) in coef.iter_mut().enumerate() {
            let a = HUM_FIELD[i] * (i + 1) as f32;
            let ph = PI * hash_bipolar(7, i as u32);
            *c = (a * ph.cos(), a * ph.sin());
            power += 0.5 * a * a;
        }
        let norm = 1.0 / power.sqrt();
        for c in coef.iter_mut() {
            *c = (c.0 * norm, c.1 * norm);
        }
        Self { coef, re: 1.0, im: 0.0, step: (1.0, 0.0), key: (false, 0.0), gain: 0.0 }
    }
}

impl Hum {
    /// `scale` は 1 V を RLC の前の単位に直す係数
    pub fn update(&mut self, p: &Patch, fs: f32, scale: f32) {
        let key = (p.mains_60, fs);
        if key != self.key {
            self.key = key;
            let f = if p.mains_60 { 60.0 } else { 50.0 };
            let (s, c) = (2.0 * PI * f / fs).sin_cos();
            self.step = (c, s);
        }
        let cancel = if p.coil_spacing > 0.0 {
            HUMBUCK_MISMATCH + 3.0 * p.coil_spacing / HUM_SOURCE_DISTANCE
        } else {
            1.0
        };
        self.gain = p.hum.max(0.0) * HUM_VOLTS * cancel * scale;
    }

    #[inline]
    pub fn process(&mut self) -> f32 {
        if self.gain == 0.0 {
            return 0.0;
        }
        let (c1, s1) = (self.re, self.im);
        let (mut c, mut s) = (c1, s1);
        let mut y = 0.0;
        for &(a, b) in &self.coef {
            y += a * c + b * s;
            (c, s) = (c * c1 - s * s1, s * c1 + c * s1);
        }
        // 基本の位相を回し、丸め誤差で大きさがずれないよう 1 に戻す
        let (sc, ss) = self.step;
        let (re, im) = (c1 * sc - s1 * ss, s1 * sc + c1 * ss);
        let g = 1.5 - 0.5 * (re * re + im * im);
        self.re = re * g;
        self.im = im * g;
        y * self.gain
    }

    pub fn reset(&mut self) {
        self.re = 1.0;
        self.im = 0.0;
    }
}

/// 磁束の非線形（DESIGN §5「磁束の非線形と引力の実装の方針」）
///
/// ```text
/// Φ(u, r) ∝ 1 / ((h − u)² + r² + a²)
/// 出力 = Φ_u u̇ + Φ_r ṙ
/// ```
///
/// u はポールピースへ近づく向きの変位、r は横の変位 [m]。既定の高さで u = r = 0 のとき Φ_u = 1 になるよう割っておく
#[derive(Clone, Copy, Debug, Default)]
pub struct Flux {
    h: f32,
    a2: f32,
    /// (h₀² + a²)² / h₀（2 は分子の 2 と打ち消してある）
    norm: f32,
}

impl Flux {
    pub fn new(p: &Patch) -> Self {
        let a2 = POLE_RADIUS * POLE_RADIUS;
        let d0 = HEIGHT_REF * HEIGHT_REF + a2;
        Self { h: p.pickup_height, a2, norm: d0 * d0 / HEIGHT_REF }
    }

    /// 変位 `u`, `r` と速度 `ud`, `rd` から、磁束の時間微分（振幅が小さく既定の高さなら ≈ `ud`）
    #[inline]
    pub fn output(&self, u: f32, r: f32, ud: f32, rd: f32) -> f32 {
        let dh = self.h - u;
        let d = dh * dh + r * r + self.a2;
        (dh * ud - r * rd) * self.norm / (d * d)
    }
}

/// 磁石が弦を引く負のばね [N/m]。`area` は弦の断面積 [m²]（巻線を含めた鋼の量）
pub fn magnet_stiffness(p: &Patch, area: f32) -> f32 {
    let a2 = POLE_RADIUS * POLE_RADIUS;
    let falloff = (HEIGHT_REF * HEIGHT_REF + a2) / (p.pickup_height * p.pickup_height + a2);
    MAGNET_PULL * p.magnet.max(0.0) * (area / PULL_AREA) * falloff * falloff
}

/// 位置 `x` のピックアップの磁石が、第 n モードを引く重み: φ_n² をコイルの位置で平均したもの
pub fn pull_weight(p: &Patch, x: f32, l: f32, n: usize) -> f32 {
    let k = n as f32 * PI / l;
    let sq = |x: f32| if x > 0.0 && x < l { (k * x).sin().powi(2) } else { 0.0 };
    if p.coil_spacing > 0.0 {
        0.5 * (sq(x - 0.5 * p.coil_spacing) + sq(x + 0.5 * p.coil_spacing))
    } else {
        sq(x)
    }
}

/// 位置 `x`（ブリッジから [m]）にあるピックアップが、長さ `l` の弦の第 n モードを拾う重み。
/// モードの形 sin(nπx/l) を、開口の幅で平均したもの（sinc 型）。2 つのコイルは足し合わせる
pub fn mode_weight(p: &Patch, x: f32, l: f32, n: usize) -> f32 {
    let k = n as f32 * PI / l;
    let aperture = sinc(0.5 * k * p.aperture);
    let shape = |x: f32| if x > 0.0 && x < l { (k * x).sin() } else { 0.0 };
    let coils = if p.coil_spacing > 0.0 {
        0.5 * (shape(x - 0.5 * p.coil_spacing) + shape(x + 0.5 * p.coil_spacing))
    } else {
        shape(x)
    };
    coils * aperture
}

/// ブリッジ側・ネック側のピックアップの位置（ブリッジから [m]）と、出力に混ぜる割合
pub fn pickups(p: &Patch) -> [(f32, f32); 2] {
    let mix = p.pickup_mix.clamp(0.0, 1.0);
    [(p.bridge_pos * p.scale, 1.0 - mix), (p.neck_pos * p.scale, mix)]
}

#[inline]
pub fn sinc(u: f32) -> f32 {
    if u.abs() < 1e-4 {
        1.0
    } else {
        u.sin() / u
    }
}

/// コイルとケーブルの RLC。ピックアップを電圧源 + 直列の R と L、負荷を C ∥ R_load として
///
/// ```text
/// H(s) = 1 / (LC s² + (L/R_load + RC) s + 1 + R/R_load)
/// ```
///
/// 共振 1/(2π√(LC))（既定で約 4 kHz）にピークがあり、その上は −12 dB/oct で落ちる。
/// 直流の利得は 1 にそろえる（ノブで音量が変わらないように）
#[derive(Clone, Copy, Debug, Default)]
pub struct Rlc {
    filter: Biquad,
    key: (f32, f32, f32),
}

/// H(s) の分母の係数（s² , s, 1）
fn rlc_coefs(p: &Patch) -> (f64, f64, f64) {
    let (l, c) = (p.inductance as f64, p.cable_capacitance as f64);
    let r = COIL_R_PER_HENRY as f64 * l;
    let rl = LOAD_R as f64;
    (l * c, l / rl + r * c, 1.0 + r / rl)
}

/// 周波数 `f` [Hz] での RLC の利得（直流で 1）。画面の表示用
pub fn rlc_gain(p: &Patch, f: f32) -> f32 {
    let (a2, a1, a0) = rlc_coefs(p);
    let w = 2.0 * std::f64::consts::PI * f as f64;
    (a0 / (a0 - a2 * w * w).hypot(a1 * w)) as f32
}

impl Rlc {
    pub fn update(&mut self, p: &Patch, fs: f32) {
        let key = (p.inductance, p.cable_capacitance, fs);
        if key == self.key {
            return;
        }
        self.key = key;
        let (a2, a1, a0) = rlc_coefs(p);
        // 共振で周波数がずれないように、そこで双一次変換を合わせる
        let w0 = (a0 / a2).sqrt().min(0.95 * PI as f64 * fs as f64);
        let k = w0 / (w0 / (2.0 * fs as f64)).tan();
        let d0 = a2 * k * k + a1 * k + a0;
        let d1 = 2.0 * (a0 - a2 * k * k);
        let d2 = a2 * k * k - a1 * k + a0;
        let g = a0 / d0;
        self.filter.set(
            [g as f32, (2.0 * g) as f32, g as f32],
            [(d1 / d0) as f32, (d2 / d0) as f32],
        );
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        self.filter.process(x)
    }

    pub fn reset(&mut self) {
        self.filter.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gain_at(rlc: &mut Rlc, f: f32, fs: f32) -> f32 {
        rlc.reset();
        let mut peak = 0f32;
        let n = (fs * 0.2) as usize;
        for i in 0..n {
            let y = rlc.process((2.0 * PI * f * i as f32 / fs).sin());
            if i > n / 2 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn rlc_has_resonance() {
        let p = Patch::default();
        let mut rlc = Rlc::default();
        rlc.update(&p, 48_000.0);
        let low = gain_at(&mut rlc, 100.0, 48_000.0);
        let res = gain_at(&mut rlc, 3500.0, 48_000.0);
        let high = gain_at(&mut rlc, 15_000.0, 48_000.0);
        assert!((low - 1.0).abs() < 0.05, "low {low}");
        assert!(res > 1.5, "resonance {res}");
        assert!(high < 0.2, "high {high}");
    }

    /// 振幅 `amp` [m] の正弦波で垂直に揺らしたときの（基本の大きさ, 2 次 / 基本）
    fn harmonics(h: f32, amp: f32) -> (f32, f32) {
        let flux = Flux::new(&Patch { pickup_height: h, ..Patch::default() });
        let n = 1024;
        let (mut c1, mut s1, mut c2, mut s2) = (0.0, 0.0, 0.0, 0.0);
        for i in 0..n {
            let ph = 2.0 * PI * i as f32 / n as f32;
            let y = flux.output(amp * ph.sin(), 0.0, amp * ph.cos(), 0.0);
            c1 += y * ph.cos();
            s1 += y * ph.sin();
            c2 += y * (2.0 * ph).cos();
            s2 += y * (2.0 * ph).sin();
        }
        let h1 = c1.hypot(s1) * 2.0 / n as f32;
        (h1 / amp, c2.hypot(s2) / c1.hypot(s1))
    }

    /// ハムを 1 秒鳴らした RMS [V]（scale = 1）
    fn hum_rms(p: &Patch) -> f32 {
        let mut hum = Hum::default();
        hum.update(p, 48_000.0, 1.0);
        let x: Vec<f32> = (0..48_000).map(|_| hum.process()).collect();
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn humbucker_cancels_hum() {
        let single = hum_rms(&Patch { hum: 1.0, ..Patch::default() });
        assert!((single / HUM_VOLTS - 1.0).abs() < 0.02, "{single}");
        let bucker = hum_rms(&Patch { hum: 1.0, coil_spacing: 18e-3, ..Patch::default() });
        let wide = hum_rms(&Patch { hum: 1.0, coil_spacing: 50e-3, ..Patch::default() });
        let db = 20.0 * (bucker / single).log10();
        assert!((-24.0..-18.0).contains(&db), "{db} dB");
        assert!(wide > bucker * 1.5);
        assert_eq!(hum_rms(&Patch { hum: 0.0, ..Patch::default() }), 0.0);
    }

    #[test]
    fn hum_repeats_at_the_mains_period() {
        for (mains_60, period) in [(false, 960), (true, 800)] {
            let mut hum = Hum::default();
            hum.update(&Patch { hum: 1.0, mains_60, ..Patch::default() }, 48_000.0, 1.0);
            // 長く回しても位相の大きさがずれない
            let x: Vec<f32> = (0..480_000 + period).map(|_| hum.process()).collect();
            let n = x.len();
            let diff = (0..period).map(|i| (x[n - period + i] - x[n - 2 * period + i]).abs()).fold(0.0, f32::max);
            assert!(diff < 1e-5, "{mains_60}: {diff}");
            assert!(x.iter().all(|v| v.abs() < 5.0 * HUM_VOLTS));
        }
    }

    #[test]
    fn flux_is_linear_for_small_motion_at_default_height() {
        let flux = Flux::new(&Patch::default());
        assert!((flux.output(1e-7, 0.0, 0.3, 0.0) - 0.3).abs() < 1e-4);
        // ポールピースの真上では、横の動きは 1 次では出ない
        assert!(flux.output(0.0, 1e-7, 0.0, 0.3).abs() < 1e-4);
    }

    #[test]
    fn large_motion_adds_even_harmonics() {
        let (_, small) = harmonics(2.5e-3, 0.05e-3);
        let (_, large) = harmonics(2.5e-3, 0.5e-3);
        assert!(small < 0.02 && large > 0.05, "{small} {large}");
        // 離すと音量が下がり、きれいになる
        let (level_far, far) = harmonics(8e-3, 0.5e-3);
        assert!(level_far < 0.2 && far < large, "{level_far} {far}");
        // 詰めすぎると急に歪む
        let (_, close) = harmonics(0.5e-3, 0.5e-3);
        assert!(close > large * 2.0, "{close}");
    }

    #[test]
    fn magnet_pulls_less_from_far() {
        let near = magnet_stiffness(&Patch { pickup_height: 1e-3, ..Patch::default() }, 1e-6);
        let real = magnet_stiffness(&Patch::default(), 1e-6);
        let far = magnet_stiffness(&Patch { pickup_height: 10e-3, ..Patch::default() }, 1e-6);
        assert!((real - MAGNET_PULL).abs() < 1e-3);
        assert!(near > real * 2.0 && far < real * 0.1, "{near} {far}");
        assert_eq!(magnet_stiffness(&Patch { magnet: 0.0, ..Patch::default() }, 1e-6), 0.0);
    }

    #[test]
    fn node_at_pickup_position() {
        // ピックアップがモードの節にあれば拾わない
        let p = Patch { aperture: 1e-6, ..Patch::default() };
        let l = 0.6;
        assert!(mode_weight(&p, 0.3, l, 2).abs() < 1e-3);
        assert!(mode_weight(&p, 0.3, l, 1).abs() > 0.99);
    }
}
