//! リバーブ（docs/DESIGN.md §14）。variable-piano の空間系（FDN 残響）に Spring を足したもの。
//!
//! 8 本の遅延線を直交行列（アダマール）で混ぜ合わせるフィードバック遅延網（FDN）。
//! 入力は前置遅延のあと全通過フィルタで拡散してから遅延網へ入れ、遅延線ごとに
//! 1 次ローパスで高域を速く減衰させる。種類ごとに遅延の長さ・残響時間・明るさ・
//! 前置遅延・拡散の強さを変える。

use crate::util::filters::{DcBlocker, OnePoleLp};

const N_LINES: usize = 8;
/// 遅延線の長さ [ms]（大きさ 1 のとき）。互いに素に近い値にして、共振の山が重ならないようにする
const LINE_MS: [f32; N_LINES] = [29.7, 37.1, 41.1, 43.7, 47.3, 53.9, 59.3, 67.1];
/// 入力の拡散に使う全通過フィルタの長さ [ms]
const DIFFUSER_MS: [f32; N_DIFFUSERS] = [4.77, 3.59, 12.73, 9.31];
const N_DIFFUSERS: usize = 4;
/// 確保しておく最大の長さ（どの種類でもこれを超えない）
const MAX_LINE_SCALE: f32 = 1.8;
const MAX_PREDELAY_MS: f32 = 40.0;
/// 残響に入れる前に低域を削る [Hz]（低音の残響はこもって聞こえる）
const LOW_CUT: f32 = 90.0;
/// Spring: ばねの分散を作る 1 次の全通過フィルタの数と係数、ばねの高域の限界 [Hz]
const SPRING_STAGES: usize = 48;
const SPRING_COEF: f32 = 0.62;
const SPRING_LP_HZ: f32 = 4500.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceKind {
    Off,
    Spring,
    Room,
    Chamber,
    Hall,
    Plate,
    Church,
}

impl SpaceKind {
    pub const ALL: [SpaceKind; 7] =
        [SpaceKind::Off, SpaceKind::Spring, SpaceKind::Room, SpaceKind::Chamber, SpaceKind::Hall, SpaceKind::Plate, SpaceKind::Church];

    pub fn name(self) -> &'static str {
        match self {
            SpaceKind::Off => "Off",
            SpaceKind::Spring => "Spring",
            SpaceKind::Room => "Room",
            SpaceKind::Chamber => "Chamber",
            SpaceKind::Hall => "Hall",
            SpaceKind::Plate => "Plate",
            SpaceKind::Church => "Church",
        }
    }

    fn shape(self) -> Shape {
        match self {
            // ギターアンプのばね: 短い遅延で密に、暗めに。分散（ピシャン）は入力の全通過フィルタで作る
            SpaceKind::Spring => Shape {
                line_scale: 0.4,
                t60: 2.2,
                damp_hz: 4000.0,
                predelay_ms: 0.0,
                diffusion: 0.3,
                level: 0.9,
            },
            // 小さな部屋: 短く、壁が近いので初期反射が早い
            SpaceKind::Off | SpaceKind::Room => Shape {
                line_scale: 0.35,
                t60: 0.6,
                damp_hz: 7000.0,
                predelay_ms: 3.0,
                diffusion: 0.6,
                level: 0.43,
            },
            // 響きの良い小ホール・録音室
            SpaceKind::Chamber => Shape {
                line_scale: 0.6,
                t60: 1.2,
                damp_hz: 6000.0,
                predelay_ms: 8.0,
                diffusion: 0.65,
                level: 0.95,
            },
            // コンサートホール
            SpaceKind::Hall => Shape {
                line_scale: 1.0,
                t60: 2.2,
                damp_hz: 4500.0,
                predelay_ms: 20.0,
                diffusion: 0.7,
                level: 1.08,
            },
            // 鉄板残響: 前置遅延がなく、密で明るい
            SpaceKind::Plate => Shape {
                line_scale: 0.45,
                t60: 1.8,
                damp_hz: 11000.0,
                predelay_ms: 0.0,
                diffusion: 0.78,
                level: 0.8,
            },
            // 石造りの大聖堂: とても長く、暗い
            SpaceKind::Church => Shape {
                line_scale: MAX_LINE_SCALE,
                t60: 5.0,
                damp_hz: 3000.0,
                predelay_ms: 35.0,
                diffusion: 0.7,
                level: 1.33,
            },
        }
    }
}

struct Shape {
    /// 遅延線の長さの倍率（空間の大きさ）
    line_scale: f32,
    /// 残響時間 [s]（Tail = 1 のとき）
    t60: f32,
    /// 遅延線ごとのローパス [Hz]（低いほど暗く、高域が速く消える）
    damp_hz: f32,
    predelay_ms: f32,
    /// 拡散の全通過フィルタの係数
    diffusion: f32,
    /// 残響の音量（長い残響ほど溜まって大きくなるので、その分を戻す）
    level: f32,
}

/// 長さを変えられるリングバッファ
struct Delay {
    buf: Box<[f32]>,
    len: usize,
    pos: usize,
}

impl Delay {
    fn new(max: usize) -> Self {
        Self { buf: vec![0.0; max.max(1)].into_boxed_slice(), len: 1, pos: 0 }
    }

    fn set_len(&mut self, len: usize) {
        self.len = len.clamp(1, self.buf.len());
        self.pos %= self.len;
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
    }

    /// `len` サンプル前の値
    #[inline]
    fn read(&self) -> f32 {
        self.buf[self.pos]
    }

    #[inline]
    fn write(&mut self, x: f32) {
        self.buf[self.pos] = x;
        self.pos += 1;
        if self.pos >= self.len {
            self.pos = 0;
        }
    }
}

pub struct Reverb {
    fs: f32,
    kind: SpaceKind,
    tail: f32,
    predelay: Delay,
    diffusers: [Delay; N_DIFFUSERS],
    diffusion: f32,
    lines: [Delay; N_LINES],
    feedback: [f32; N_LINES],
    damp: [OnePoleLp; N_LINES],
    low_cut: DcBlocker,
    level: f32,
    /// 残響が鳴り終わったか（種類を Off にしたあと、鳴り終わるまでは計算を続ける）
    energy: f32,
    /// Spring の分散（1 次の全通過フィルタの状態）とばねの高域の限界
    spring: [f32; SPRING_STAGES],
    spring_lp_a: f32,
    spring_lp_y: f32,
}

impl Reverb {
    pub fn new(fs: f32) -> Self {
        let samples = |ms: f32| (ms * 1e-3 * fs).ceil() as usize + 1;
        let mut r = Self {
            fs,
            kind: SpaceKind::Off,
            tail: f32::NAN,
            predelay: Delay::new(samples(MAX_PREDELAY_MS)),
            diffusers: DIFFUSER_MS.map(|ms| Delay::new(samples(ms))),
            diffusion: 0.0,
            lines: LINE_MS.map(|ms| Delay::new(samples(ms * MAX_LINE_SCALE))),
            feedback: [0.0; N_LINES],
            damp: [OnePoleLp::default(); N_LINES],
            low_cut: DcBlocker::default(),
            level: 0.0,
            energy: 0.0,
            spring: [0.0; SPRING_STAGES],
            spring_lp_a: 1.0 - (-std::f32::consts::TAU * SPRING_LP_HZ / fs).exp(),
            spring_lp_y: 0.0,
        };
        r.low_cut.set_cutoff(LOW_CUT, fs);
        r.configure(SpaceKind::Hall, 1.0);
        r.kind = SpaceKind::Off;
        r
    }

    pub fn reset(&mut self) {
        self.predelay.clear();
        for d in self.diffusers.iter_mut().chain(&mut self.lines) {
            d.clear();
        }
        for lp in &mut self.damp {
            lp.reset();
        }
        self.low_cut.reset();
        self.spring = [0.0; SPRING_STAGES];
        self.spring_lp_y = 0.0;
        self.energy = 0.0;
    }

    /// 種類と Tail（残響時間の倍率）を設定する。種類が変わったら残響を消して作り直す
    pub fn configure(&mut self, kind: SpaceKind, tail: f32) {
        if kind == self.kind && tail == self.tail {
            return;
        }
        let changed = kind != self.kind;
        self.kind = kind;
        self.tail = tail;
        if kind == SpaceKind::Off {
            // 鳴っている残響はそのまま消えていかせる
            return;
        }
        let shape = kind.shape();
        let fs = self.fs;
        let samples = |ms: f32| (ms * 1e-3 * fs).round() as usize;
        if changed {
            self.reset();
            self.predelay.set_len(samples(shape.predelay_ms).max(1));
            let diffuser_scale = shape.line_scale.clamp(0.5, 1.0);
            for (d, ms) in self.diffusers.iter_mut().zip(DIFFUSER_MS) {
                d.set_len(samples(ms * diffuser_scale));
            }
            for (d, ms) in self.lines.iter_mut().zip(LINE_MS) {
                d.set_len(samples(ms * shape.line_scale));
            }
            for lp in &mut self.damp {
                lp.set_cutoff(shape.damp_hz, fs);
            }
            self.diffusion = shape.diffusion;
        }
        let t60 = shape.t60 * tail;
        for (g, d) in self.feedback.iter_mut().zip(&self.lines) {
            // 1 周で len サンプル進むので、そのぶんの減衰（T60 で −60 dB）
            *g = 10f32.powf(-3.0 * d.len as f32 / (t60 * fs));
        }
        // 長い残響ほどエネルギーが溜まるので、√T60 で割っておおよそそろえる
        self.level = shape.level * 0.35 / t60.sqrt();
    }

    /// `left` / `right` に残響を混ぜる（`mix` 0…1。0.5 で原音・残響とも最大）
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], mix: f32) {
        if self.kind == SpaceKind::Off && self.energy < 1e-12 {
            return;
        }
        // 種類が Off なら新しい音は入れず、残っている残響だけを鳴らし切る
        let off = self.kind == SpaceKind::Off;
        let input_on = if off { 0.0 } else { 1.0 };
        let dry = if off { 1.0 } else { (2.0 * (1.0 - mix)).min(1.0) };
        let wet = (2.0 * mix).min(1.0) * self.level;
        let g = self.diffusion;
        let mut energy = 0.0;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let mut x = self.low_cut.process(0.5 * (*l + *r)) * input_on;
            if self.kind == SpaceKind::Spring {
                // ばねの中は高い音ほど速く伝わる（分散）。1 次の全通過フィルタを縦に並べて群遅延を周波数で変える
                self.spring_lp_y += self.spring_lp_a * (x - self.spring_lp_y);
                x = self.spring_lp_y;
                for s in self.spring.iter_mut() {
                    let y = -SPRING_COEF * x + *s;
                    *s = x + SPRING_COEF * y;
                    x = y;
                }
            }

            // 前置遅延 → 拡散（直列の全通過フィルタ）
            let mut v = self.predelay.read();
            self.predelay.write(x);
            for d in &mut self.diffusers {
                let z = d.read();
                let w = v + g * z;
                d.write(w);
                v = z - g * w;
            }

            // 遅延線の出力を減衰・ローパスし、アダマール行列で混ぜて戻す
            let mut y = [0.0f32; N_LINES];
            for i in 0..N_LINES {
                y[i] = self.damp[i].process(self.lines[i].read() * self.feedback[i]);
            }
            let (mut out_l, mut out_r) = (0.0, 0.0);
            for i in 0..N_LINES {
                // 左右で直交する符号の組み合わせで和を取り、広がりを出す
                out_l += if i % 2 == 0 { y[i] } else { -y[i] };
                out_r += if i % 4 < 2 { y[i] } else { -y[i] };
            }
            hadamard(&mut y);
            for i in 0..N_LINES {
                // 入力は遅延線ごとに符号を変えて入れる
                let s = if (i * 3) % 5 < 2 { -1.0 } else { 1.0 };
                self.lines[i].write(y[i] + s * v);
                energy += y[i] * y[i];
            }

            *l = *l * dry + out_l * wet;
            *r = *r * dry + out_r * wet;
        }
        self.energy = energy;
    }
}

/// 正規化した 8 次のアダマール変換（直交行列なので、混ぜてもエネルギーは変わらない）
#[inline]
fn hadamard(x: &mut [f32; N_LINES]) {
    let mut h = 1;
    while h < N_LINES {
        let mut i = 0;
        while i < N_LINES {
            for j in i..i + h {
                let (a, b) = (x[j], x[j + h]);
                x[j] = a + b;
                x[j + h] = a - b;
            }
            i += 2 * h;
        }
        h *= 2;
    }
    let norm = 1.0 / (N_LINES as f32).sqrt();
    for v in x.iter_mut() {
        *v *= norm;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn impulse_response(kind: SpaceKind, seconds: f32) -> (Vec<f32>, Vec<f32>) {
        let fs = 48_000.0;
        let mut r = Reverb::new(fs);
        r.configure(kind, 1.0);
        let n = (seconds * fs) as usize;
        let mut l = vec![0.0f32; n];
        let mut rr = vec![0.0f32; n];
        l[0] = 1.0;
        rr[0] = 1.0;
        for start in (0..n).step_by(32) {
            let end = (start + 32).min(n);
            r.process(&mut l[start..end], &mut rr[start..end], 1.0);
        }
        (l, rr)
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn every_kind_decays_and_stays_finite() {
        for kind in SpaceKind::ALL.into_iter().skip(1) {
            let t60 = kind.shape().t60;
            let (l, r) = impulse_response(kind, t60 * 1.5);
            assert!(l.iter().chain(&r).all(|v| v.is_finite()), "{kind:?}");
            let fs = 48_000.0;
            let early = rms(&l[(0.05 * fs) as usize..(0.15 * fs) as usize]);
            let late = rms(&l[(t60 * 1.2 * fs) as usize..]);
            assert!(early > 0.0, "{kind:?} is silent");
            // T60 を過ぎれば −50 dB より下
            assert!(late < early * 0.003, "{kind:?}: early {early} late {late}");
        }
    }

    #[test]
    fn left_and_right_differ() {
        let (l, r) = impulse_response(SpaceKind::Hall, 0.5);
        let diff: f32 = l.iter().zip(&r).map(|(a, b)| (a - b).abs()).sum();
        assert!(diff > 0.1);
    }

    #[test]
    fn off_passes_dry_signal() {
        let mut r = Reverb::new(48_000.0);
        let mut l = [0.3f32; 32];
        let mut rr = [-0.2f32; 32];
        r.process(&mut l, &mut rr, 0.5);
        assert!(l.iter().all(|v| *v == 0.3) && rr.iter().all(|v| *v == -0.2));
    }
}
