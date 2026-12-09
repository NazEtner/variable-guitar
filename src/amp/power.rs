//! プッシュプルのパワーアンプとサグ（docs/DESIGN.md §13.3）。
//!
//! 出力段は対称な柔らかい飽和（tanh）に、管のばらつき分のわずかな非対称を足したもの。
//! 出力の大きさの包絡で電源電圧が下がり、ヘッドルームが狭まる（サグ）。

/// 管のばらつきによる非対称（偶数次）
const MISMATCH: f32 = 0.08;
/// 電源の包絡が下がる / 戻る時定数 [s]
const SAG_ATTACK: f32 = 0.015;
const SAG_RELEASE: f32 = 0.2;
/// Sag = 1 で、出力が飽和しているときにヘッドルームが何分の 1 になるか
const SAG_DEPTH: f32 = 1.5;

#[derive(Default)]
pub struct PowerAmp {
    env: f32,
    att: f32,
    rel: f32,
}

impl PowerAmp {
    pub fn set_rate(&mut self, fs: f32) {
        self.att = 1.0 - (-1.0 / (SAG_ATTACK * fs)).exp();
        self.rel = 1.0 - (-1.0 / (SAG_RELEASE * fs)).exp();
    }

    /// `x` は飽和し始める電圧を 1 とした入力
    #[inline]
    pub fn process(&mut self, x: f32, sag: f32) -> f32 {
        let headroom = 1.0 / (1.0 + SAG_DEPTH * sag * self.env);
        let u = x / headroom;
        let y = headroom * (fast_tanh(u) + MISMATCH * (fast_tanh(u + 0.5) - fast_tanh(0.5) - fast_tanh(u)));
        // 電源から引く電流 ∝ 出力の大きさ
        let level = (y.abs() / headroom).min(1.0);
        let k = if level > self.env { self.att } else { self.rel };
        self.env += k * (level - self.env);
        y
    }

    pub fn reset(&mut self) {
        self.env = 0.0;
    }
}

/// tanh の有理近似（|x| ≤ 4.97 で誤差 < 1e-4、その外は ±1）
#[inline]
pub fn fast_tanh(x: f32) -> f32 {
    let x = x.clamp(-4.97, 4.97);
    let x2 = x * x;
    let p = x * (135135.0 + x2 * (17325.0 + x2 * (378.0 + x2)));
    let q = 135135.0 + x2 * (62370.0 + x2 * (3150.0 + x2 * 28.0));
    p / q
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tanh_approx() {
        for i in -60..=60 {
            let x = i as f32 * 0.1;
            assert!((fast_tanh(x) - x.tanh()).abs() < 2e-3, "{x}");
        }
    }

    #[test]
    fn sag_compresses() {
        let mut a = PowerAmp::default();
        a.set_rate(192_000.0);
        let first = a.process(3.0, 1.0);
        let mut last = 0.0;
        for _ in 0..50_000 {
            last = a.process(3.0, 1.0);
        }
        assert!(last < first * 0.8, "{first} {last}");
    }
}
