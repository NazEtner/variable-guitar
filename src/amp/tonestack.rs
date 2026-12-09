//! 受動の TMB トーンスタック（docs/DESIGN.md §13.2）。
//!
//! 部品の定数とつまみの位置から 3 次のアナログ伝達関数を求め（Yeh & Smith, DAFx 2006）、
//! 双一次変換する。Fender と Marshall の定数は対数で補間して連続的に変える。

#[derive(Clone, Copy)]
struct Parts {
    c1: f64,
    c2: f64,
    c3: f64,
    r1: f64,
    r2: f64,
    r3: f64,
    r4: f64,
}

const FENDER: Parts = Parts { c1: 250e-12, c2: 20e-9, c3: 20e-9, r1: 250e3, r2: 1e6, r3: 25e3, r4: 56e3 };
const MARSHALL: Parts = Parts { c1: 470e-12, c2: 22e-9, c3: 22e-9, r1: 220e3, r2: 1e6, r3: 22e3, r4: 33e3 };

fn lerp_log(a: f64, b: f64, t: f64) -> f64 {
    (a.ln() + (b.ln() - a.ln()) * t).exp()
}

impl Parts {
    fn morph(t: f64) -> Self {
        let (f, m) = (FENDER, MARSHALL);
        Self {
            c1: lerp_log(f.c1, m.c1, t),
            c2: lerp_log(f.c2, m.c2, t),
            c3: lerp_log(f.c3, m.c3, t),
            r1: lerp_log(f.r1, m.r1, t),
            r2: lerp_log(f.r2, m.r2, t),
            r3: lerp_log(f.r3, m.r3, t),
            r4: lerp_log(f.r4, m.r4, t),
        }
    }
}

/// アナログの係数 (b, a)（s の 0 … 3 乗）。t = Treble, m = Middle, l = Bass（可変抵抗の位置）
fn analog(p: Parts, t: f64, m: f64, l: f64) -> ([f64; 4], [f64; 4]) {
    let Parts { c1, c2, c3, r1, r2, r3, r4 } = p;
    let b1 = t * c1 * r1 + m * c3 * r3 + l * (c1 * r2 + c2 * r2) + (c1 * r3 + c2 * r3);
    let b2 = t * (c1 * c2 * r1 * r4 + c1 * c3 * r1 * r4)
        - m * m * (c1 * c3 * r3 * r3 + c2 * c3 * r3 * r3)
        + m * (c1 * c3 * r1 * r3 + c1 * c3 * r3 * r3 + c2 * c3 * r3 * r3)
        + l * (c1 * c2 * r1 * r2 + c1 * c2 * r2 * r4 + c1 * c3 * r2 * r4)
        + l * m * (c1 * c3 * r2 * r3 + c2 * c3 * r2 * r3)
        + (c1 * c2 * r1 * r3 + c1 * c2 * r3 * r4 + c1 * c3 * r3 * r4);
    let c123 = c1 * c2 * c3;
    let b3 = l * m * (c123 * r1 * r2 * r3 + c123 * r2 * r3 * r4)
        - m * m * (c123 * r1 * r3 * r3 + c123 * r3 * r3 * r4)
        + m * (c123 * r1 * r3 * r3 + c123 * r3 * r3 * r4)
        + t * c123 * r1 * r3 * r4
        - t * m * c123 * r1 * r3 * r4
        + t * l * c123 * r1 * r2 * r4;
    let a1 = (c1 * r1 + c1 * r3 + c2 * r3 + c2 * r4 + c3 * r4) + m * c3 * r3 + l * (c1 * r2 + c2 * r2);
    let a2 = m * (c1 * c3 * r1 * r3 - c2 * c3 * r3 * r4 + c1 * c3 * r3 * r3 + c2 * c3 * r3 * r3)
        + l * m * (c1 * c3 * r2 * r3 + c2 * c3 * r2 * r3)
        - m * m * (c1 * c3 * r3 * r3 + c2 * c3 * r3 * r3)
        + l * (c1 * c2 * r2 * r4 + c1 * c2 * r1 * r2 + c1 * c3 * r2 * r4 + c2 * c3 * r2 * r4)
        + (c1 * c2 * r1 * r4 + c1 * c3 * r1 * r4 + c1 * c2 * r3 * r4 + c1 * c2 * r1 * r3 + c1 * c3 * r3 * r4 + c2 * c3 * r3 * r4);
    let a3 = l * m * (c123 * r1 * r2 * r3 + c123 * r2 * r3 * r4)
        - m * m * (c123 * r1 * r3 * r3 + c123 * r3 * r3 * r4)
        + m * (c123 * r3 * r3 * r4 + c123 * r1 * r3 * r3 - c123 * r1 * r3 * r4)
        + l * c123 * r1 * r2 * r4
        + c123 * r1 * r3 * r4;
    ([0.0, b1, b2, b3], [1.0, a1, a2, a3])
}

/// 双一次変換（s = c (1 − z⁻¹)/(1 + z⁻¹)、c = 2 fs）
fn bilinear(b: [f64; 4], a: [f64; 4], fs: f64) -> ([f64; 4], [f64; 3]) {
    let c = 2.0 * fs;
    let (c2, c3) = (c * c, c * c * c);
    let tr = |p: [f64; 4]| {
        [
            p[0] + p[1] * c + p[2] * c2 + p[3] * c3,
            3.0 * p[0] + p[1] * c - p[2] * c2 - 3.0 * p[3] * c3,
            3.0 * p[0] - p[1] * c - p[2] * c2 + 3.0 * p[3] * c3,
            p[0] - p[1] * c + p[2] * c2 - p[3] * c3,
        ]
    };
    let (bd, ad) = (tr(b), tr(a));
    let n = ad[0];
    ([bd[0] / n, bd[1] / n, bd[2] / n, bd[3] / n], [ad[1] / n, ad[2] / n, ad[3] / n])
}

#[derive(Default)]
pub struct ToneStack {
    b: [f64; 4],
    a: [f64; 3],
    s: [f64; 3],
    key: [f32; 5],
}

impl ToneStack {
    /// つまみ 0 … 1、`kind` 0 = Fender … 1 = Marshall、`fs` はこの段を回すレート
    pub fn update(&mut self, bass: f32, middle: f32, treble: f32, kind: f32, fs: f32) {
        let key = [bass, middle, treble, kind, fs];
        if key == self.key {
            return;
        }
        self.key = key;
        // Bass は A カーブ（対数）の可変抵抗。端で式が退化しないよう少し内側に寄せる
        let l = ((10f64.powf(2.0 * bass as f64) - 1.0) / 99.0).clamp(1e-3, 1.0);
        let m = (middle as f64).clamp(1e-3, 1.0);
        let t = (treble as f64).clamp(1e-3, 1.0);
        let (b, a) = analog(Parts::morph(kind as f64), t, m, l);
        (self.b, self.a) = bilinear(b, a, fs as f64);
    }

    /// 転置直接形 II
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let x = x as f64;
        let y = self.b[0] * x + self.s[0];
        self.s[0] = self.b[1] * x - self.a[0] * y + self.s[1];
        self.s[1] = self.b[2] * x - self.a[1] * y + self.s[2];
        self.s[2] = self.b[3] * x - self.a[2] * y;
        y as f32
    }

    pub fn reset(&mut self) {
        self.s = [0.0; 3];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// アナログの伝達関数の大きさ [dB]
    fn mag_db(kind: f64, t: f64, m: f64, l: f64, f: f64) -> f64 {
        let (b, a) = analog(Parts::morph(kind), t, m, l);
        let w = 2.0 * std::f64::consts::PI * f;
        let ev = |p: [f64; 4]| {
            // s = jω
            let re = p[0] - p[2] * w * w;
            let im = p[1] * w - p[3] * w * w * w;
            (re * re + im * im).sqrt()
        };
        20.0 * (ev(b) / ev(a)).log10()
    }

    #[test]
    fn mid_scoop_at_noon() {
        for kind in [0.0, 1.0] {
            let lo = mag_db(kind, 0.5, 0.5, 0.1, 100.0);
            let mid = mag_db(kind, 0.5, 0.5, 0.1, 500.0);
            let hi = mag_db(kind, 0.5, 0.5, 0.1, 4000.0);
            assert!(mid < lo && mid < hi, "kind {kind}: {lo} {mid} {hi}");
            assert!(hi < 0.5, "passive");
        }
    }

    #[test]
    fn treble_knob_raises_highs() {
        let dark = mag_db(0.0, 0.0, 0.5, 0.1, 4000.0);
        let bright = mag_db(0.0, 1.0, 0.5, 0.1, 4000.0);
        assert!(bright > dark + 6.0, "{dark} {bright}");
    }

    #[test]
    fn digital_is_stable() {
        let mut ts = ToneStack::default();
        ts.update(0.5, 0.5, 0.5, 0.3, 192_000.0);
        let mut y = 0.0;
        for i in 0..200_000 {
            y = ts.process(if i == 0 { 1.0 } else { 0.0 });
        }
        assert!(y.abs() < 1e-6);
    }
}
