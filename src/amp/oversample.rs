//! 4 倍のオーバーサンプリング（docs/DESIGN.md §13）。
//! 窓付き sinc の FIR（高いレートで 64 タップ、Blackman 窓）で補間と間引きをする。
//! 群遅延は上げ下げ合わせて元のレートで約 16 サンプル。

pub const FACTOR: usize = 4;
/// 補間と間引きを合わせた群遅延 [元のレートのサンプル]（(TAPS − 1)/2 × 2 / FACTOR = 15.75）
pub const LATENCY: u32 = 16;
const TAPS: usize = 64;
/// 元のナイキストに対する通過域の端
const CUTOFF: f64 = 0.9;

pub struct Oversampler {
    h: [f32; TAPS],
    /// 補間用: 元のレートの入力の履歴（TAPS / FACTOR 個）
    up_hist: [f32; TAPS / FACTOR],
    up_pos: usize,
    /// 間引き用: 高いレートの入力の履歴
    down_hist: [f32; TAPS],
    down_pos: usize,
}

impl Default for Oversampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Oversampler {
    pub fn new() -> Self {
        let mut h = [0f32; TAPS];
        let fc = CUTOFF * 0.5 / FACTOR as f64; // 高いレートで正規化（1 = サンプリング周波数）
        let mid = (TAPS - 1) as f64 / 2.0;
        let mut sum = 0.0;
        for (i, v) in h.iter_mut().enumerate() {
            let t = i as f64 - mid;
            let sinc = if t == 0.0 {
                2.0 * fc
            } else {
                (2.0 * std::f64::consts::PI * fc * t).sin() / (std::f64::consts::PI * t)
            };
            let x = 2.0 * std::f64::consts::PI * i as f64 / (TAPS - 1) as f64;
            let win = 0.42 - 0.5 * x.cos() + 0.08 * (2.0 * x).cos();
            *v = (sinc * win) as f32;
            sum += sinc * win;
        }
        for v in h.iter_mut() {
            *v /= sum as f32;
        }
        Self {
            h,
            up_hist: [0.0; TAPS / FACTOR],
            up_pos: 0,
            down_hist: [0.0; TAPS],
            down_pos: 0,
        }
    }

    /// 1 サンプルを FACTOR サンプルに補間する
    #[inline]
    pub fn up(&mut self, x: f32, out: &mut [f32; FACTOR]) {
        let n = TAPS / FACTOR;
        self.up_pos = (self.up_pos + 1) % n;
        self.up_hist[self.up_pos] = x;
        for (p, o) in out.iter_mut().enumerate() {
            let mut acc = 0.0;
            for j in 0..n {
                let xi = self.up_hist[(self.up_pos + n - j) % n];
                acc += self.h[p + FACTOR * j] * xi;
            }
            // ゼロを挟んだ分の利得を戻す
            *o = acc * FACTOR as f32;
        }
    }

    /// FACTOR サンプルを 1 サンプルに間引く
    #[inline]
    pub fn down(&mut self, x: &[f32; FACTOR]) -> f32 {
        for &v in x {
            self.down_pos = (self.down_pos + 1) % TAPS;
            self.down_hist[self.down_pos] = v;
        }
        let mut acc = 0.0;
        for k in 0..TAPS {
            acc += self.h[k] * self.down_hist[(self.down_pos + TAPS - k) % TAPS];
        }
        acc
    }

    pub fn reset(&mut self) {
        self.up_hist.fill(0.0);
        self.down_hist.fill(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_low_frequency_unchanged() {
        let mut os = Oversampler::new();
        let fs = 48_000.0;
        let mut peak = 0f32;
        for i in 0..4800 {
            let x = (std::f32::consts::TAU * 1000.0 * i as f32 / fs).sin();
            let mut hi = [0.0; FACTOR];
            os.up(x, &mut hi);
            let y = os.down(&hi);
            if i > 2400 {
                peak = peak.max(y.abs());
            }
        }
        assert!((peak - 1.0).abs() < 0.02, "peak {peak}");
    }
}
