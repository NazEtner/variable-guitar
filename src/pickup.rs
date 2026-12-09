//! 磁気ピックアップ（docs/DESIGN.md §5）。今は線形の部分だけ:
//!
//! ```text
//! 弦の速度（モード和、開口の幅で平均）→ ピックアップの組み合わせ → コイルの RLC
//! ```
//!
//! 磁束の非線形と磁石の引力は §10 の 6 で足す。それまでは出力を磁束の時間微分 ∝ 弦の速度とする。

use std::f32::consts::PI;

use crate::patch::Patch;
use crate::util::filters::Biquad;

/// コイルの直流抵抗 [Ω/H]（巻き数が増えると L と一緒に R も増える。3 H で 6 kΩ）
const COIL_R_PER_HENRY: f32 = 2000.0;
/// ボリュームポット 250 kΩ とアンプの入力 1 MΩ の並列
const LOAD_R: f32 = 200e3;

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

/// 2 つのピックアップを混ぜた重み
pub fn mixed_weight(p: &Patch, l: f32, n: usize) -> f32 {
    let mut w = 0.0;
    if p.pickup_mix < 1.0 {
        w += (1.0 - p.pickup_mix) * mode_weight(p, p.bridge_pos * p.scale, l, n);
    }
    if p.pickup_mix > 0.0 {
        w += p.pickup_mix * mode_weight(p, p.neck_pos * p.scale, l, n);
    }
    w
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

    #[test]
    fn node_at_pickup_position() {
        // ピックアップがモードの節にあれば拾わない
        let p = Patch { aperture: 1e-6, ..Patch::default() };
        let l = 0.6;
        assert!(mode_weight(&p, 0.3, l, 2).abs() < 1e-3);
        assert!(mode_weight(&p, 0.3, l, 1).abs() > 0.99);
    }
}
