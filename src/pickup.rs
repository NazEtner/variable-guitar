//! 磁気ピックアップ（docs/DESIGN.md §5）:
//!
//! ```text
//! 弦の変位と速度（モード和、開口の幅で平均）→ 磁束の非線形 Φ(u, r) の時間微分 → ピックアップの組み合わせ → コイルの RLC
//! ```
//!
//! 磁石は弦を引き寄せる負のばねでもあり、垂直偏波の周波数を少し下げる（string.rs が `magnet_stiffness` と `pull_weight` で使う）。

use std::f32::consts::PI;

use crate::patch::Patch;
use crate::util::filters::Biquad;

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

impl Rlc {
    pub fn update(&mut self, p: &Patch, fs: f32) {
        let key = (p.inductance, p.cable_capacitance, fs);
        if key == self.key {
            return;
        }
        self.key = key;
        let (l, c) = (p.inductance as f64, p.cable_capacitance as f64);
        let r = COIL_R_PER_HENRY as f64 * l;
        let rl = LOAD_R as f64;
        let (a2, a1, a0) = (l * c, l / rl + r * c, 1.0 + r / rl);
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
