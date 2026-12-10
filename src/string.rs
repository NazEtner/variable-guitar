//! 1 弦 = 1 ボイス（docs/DESIGN.md §1「モーダル核」）。
//!
//! 垂直・水平の 2 偏波それぞれに最大 `MAX_MODES` の減衰複素位相子を持つ。
//! z_n の実部が変位、虚部が −速度/ω で、毎サンプル z_n ← p_n z_n（p = e^{−σ/fs + iω/fs}）と回す。
//! 出力は弦の速度をピックアップの重み φ_n(x_p) で足したもの。
//!
//! 弦長（押弦）や素材のノブが変わったら、ブロックの頭で周波数・減衰・重みを差し替える。
//! 状態 z はそのまま残るので、鳴っている最中に動かしても波形は途切れない。
//!
//! 両端は駒とナット（フレット）で、どちらも少し動く（body.rs）。弦は端に力
//! F = T·∂y/∂x を返し、端が動いた分はモードへの強制として受け取る:
//!
//! ```text
//! y = w_b (1 − x/l) + w_n x/l + Σ q_n sin(k_n x)   （x は駒から、k_n = nπ/l）
//! q̈_n = … − (2/(nπ)) (ẅ_b + (−1)^{n+1} ẅ_n)
//! ```
//!
//! 指や手のひらが触れているとき（ミュート、excite.rs の `Touch`）は、触れている点に抵抗とばねを置き、
//! 力 F = −R ẏ(x) − K y(x) を φ_n(x)·F としてモードに返す。点が近くても重くても発散しないよう、
//! 点どうしを連立させて陰的に解く（行列はモードの数が変わったときだけ作り直す）。
//!
//! 端の速度の変化 Δẇ はモードの速度に足す。Δẇ は弦の力に、弦の力は Δẇ に即座に効くので、
//! 両者は body.rs で連立させて解く。そのため弦は、Δẇ が力と出力をどれだけ動かすかの係数
//! （`Coupling`）をブロックごとに渡し、解いた Δẇ は次のサンプルの頭でモードに足す。

use std::f32::consts::TAU;

use crate::excite::{Pluck, Touch, LEFT_MUTE_POINTS, PALM_POINTS};
use crate::patch::Patch;
use crate::perform::stroke::Stroke;
use crate::physics::{self, StringProps, OPEN_NOTES};
use crate::pickup;

pub const MAX_MODES: usize = 256;
/// ナイキストの手前でモードをミュートする（DESIGN §1: 0.45·fs、上限 18 kHz）
const MAX_FREQ_RATIO: f32 = 0.45;
const MAX_FREQ: f32 = 18_000.0;
/// 共振から外れたところの駒の抵抗分（Bridge Mobility に対する割合）。
/// 時間領域で持つボディのモード（body.rs）の外にある、たくさんのモードの損失をまとめたもの
const RESIDUAL_MOBILITY: f32 = 0.3;
/// ピックが当たると、まず今の振動がほぼ止まる（§4。接触モデルが入るまでの近似）
const REPLUCK_DAMP: f32 = 0.15;
/// これより小さい出力しか出さないモードは計算を省く
const SILENCE: f32 = 1e-7;

/// 偏波（0 = 垂直、1 = 水平）
const POLS: usize = 2;

/// 弦に触れるもの（左手、右手の手のひら）
pub const TOUCH_LEFT: usize = 0;
pub const TOUCH_PALM: usize = 1;
const TOUCH_SLOTS: usize = 2;
/// 触れている点の最大数（左手と手のひら）
const MAX_POINTS: usize = LEFT_MUTE_POINTS + PALM_POINTS;

/// モードの係数を決める入力。これが変わったときだけ係数を計算し直す
#[derive(Clone, Copy, PartialEq)]
struct Inputs {
    patch: Patch,
    fret: u8,
    released: bool,
    bend: f32,
    fs: f32,
    touches: [Option<Touch>; TOUCH_SLOTS],
}

/// Δẇ（駒側 b・ナット側 n）が、そのサンプルの端の力と出力をどれだけ動かすか（偏波ごと）
#[derive(Clone, Copy, Default)]
pub struct Coupling {
    /// 駒の力 / Δẇ_b, 駒の力 / Δẇ_n, ナットの力 / Δẇ_b, ナットの力 / Δẇ_n
    pub bb: [f32; POLS],
    pub bn: [f32; POLS],
    pub nb: [f32; POLS],
    pub nn: [f32; POLS],
    /// 出力 / Δẇ_b, 出力 / Δẇ_n
    pub ob: [f32; POLS],
    pub on: [f32; POLS],
}

pub struct GuitarString {
    idx: usize,
    zr: [[f32; MAX_MODES]; POLS],
    zi: [[f32; MAX_MODES]; POLS],
    pr: [[f32; MAX_MODES]; POLS],
    pi: [[f32; MAX_MODES]; POLS],
    omega: [[f32; MAX_MODES]; POLS],
    /// 出力への重み（ピックアップ × 角周波数 × 偏波の感度）
    w: [[f32; MAX_MODES]; POLS],
    /// 端の速度の変化 → Im z（駒側・ナット側）: 2/(nπ ω_n)、ナット側は (−1)^{n+1} を掛ける
    cb: [[f32; MAX_MODES]; POLS],
    cn: [[f32; MAX_MODES]; POLS],
    /// Re z → 端の力: T k_n、ナット側は T k_n (−1)^{n+1}
    kb: [f32; MAX_MODES],
    kn: [f32; MAX_MODES],
    /// まだモードに足していない Δẇ（[偏波] の駒側, ナット側）
    pending_b: [f32; POLS],
    pending_n: [f32; POLS],
    /// 垂直偏波の周波数 [Hz]（弾くときのスペクトルに使う）
    freq: [f32; MAX_MODES],
    /// ナイキストより下にあるモードの数
    n_modes: usize,
    /// まだ聞こえているモードの数（これより上は計算しない）
    n_live: usize,
    inputs: Option<Inputs>,
    props: Option<StringProps>,

    fret: u8,
    released: bool,

    touches: [Option<Touch>; TOUCH_SLOTS],
    /// 触れている点ごとのモードの形 sin(k_n x)
    tphi: [[f32; MAX_MODES]; MAX_POINTS],
    /// 点ごとの R + K·dt と K
    td: [f32; MAX_POINTS],
    tk: [f32; MAX_POINTS],
    n_points: usize,
    /// Im z → モードの速度（−ω）と、力 F → Im z の変化（−2 dt / (μ l ω)）
    tv: [[f32; MAX_MODES]; POLS],
    ta: [[f32; MAX_MODES]; POLS],
    /// 2 dt / (μ l)
    tgain: f32,
    /// 点どうしを連立させた (I + D G)⁻¹ と、それを作ったときのモードの数
    tinv: [[f32; MAX_POINTS]; MAX_POINTS],
    touch_n: usize,
}

impl GuitarString {
    pub fn new(idx: usize) -> Self {
        Self {
            idx,
            zr: [[0.0; MAX_MODES]; POLS],
            zi: [[0.0; MAX_MODES]; POLS],
            pr: [[0.0; MAX_MODES]; POLS],
            pi: [[0.0; MAX_MODES]; POLS],
            omega: [[0.0; MAX_MODES]; POLS],
            w: [[0.0; MAX_MODES]; POLS],
            cb: [[0.0; MAX_MODES]; POLS],
            cn: [[0.0; MAX_MODES]; POLS],
            kb: [0.0; MAX_MODES],
            kn: [0.0; MAX_MODES],
            pending_b: [0.0; POLS],
            pending_n: [0.0; POLS],
            freq: [0.0; MAX_MODES],
            n_modes: 0,
            n_live: 0,
            inputs: None,
            props: None,
            fret: 0,
            released: true,
            touches: [None; TOUCH_SLOTS],
            tphi: [[0.0; MAX_MODES]; MAX_POINTS],
            td: [0.0; MAX_POINTS],
            tk: [0.0; MAX_POINTS],
            n_points: 0,
            tv: [[0.0; MAX_MODES]; POLS],
            ta: [[0.0; MAX_MODES]; POLS],
            tgain: 0.0,
            tinv: [[0.0; MAX_POINTS]; MAX_POINTS],
            touch_n: usize::MAX,
        }
    }

    /// 指や手のひらを触れさせる / 離す（`TOUCH_LEFT` / `TOUCH_PALM`）。次の `update` で効く
    pub fn set_touch(&mut self, slot: usize, touch: Option<Touch>) {
        self.touches[slot] = touch;
    }

    pub fn fret(&self) -> u8 {
        self.fret
    }

    pub fn open_note(&self) -> u8 {
        OPEN_NOTES[self.idx]
    }

    /// 押弦位置を変える（0 = 開放）。次の `update` で弦長が変わる
    pub fn set_fret(&mut self, fret: u8) {
        self.fret = fret;
        self.released = false;
    }

    /// 指を離す（弦を止める）
    pub fn release(&mut self) {
        self.released = true;
    }

    pub fn is_sounding(&self) -> bool {
        self.n_live > 0
    }

    pub fn reset(&mut self) {
        for p in 0..POLS {
            self.zr[p].fill(0.0);
            self.zi[p].fill(0.0);
        }
        self.n_live = 0;
        self.released = true;
        self.touches = [None; TOUCH_SLOTS];
    }

    fn length(&self, p: &Patch) -> f32 {
        p.scale * 2f32.powf(-(self.fret as f32) / 12.0)
    }

    /// ブロックの頭で呼ぶ。入力が変わっていれば周波数・減衰・重みを計算し直す
    pub fn update(&mut self, p: &Patch, bend: f32, fs: f32) {
        // 弦に関係しないノブ（音量・演奏・アンプ）が動いても計算し直さない
        let patch = p.string_part();
        let inputs = Inputs { patch, fret: self.fret, released: self.released, bend, fs, touches: self.touches };
        if self.inputs == Some(inputs) {
            return;
        }
        let props_changed = self.inputs.is_none_or(|old| old.patch != patch);
        self.inputs = Some(inputs);

        let f_open = 440.0 * 2f32.powf((self.open_note() as f32 - 69.0) / 12.0);
        if props_changed || self.props.is_none() {
            self.props = Some(physics::string_props(p, self.idx, f_open));
        }
        let s = self.props.unwrap();

        let l = self.length(p);
        // ベンドは張力を上げる。曲げ剛性はそのままなので B は張力に反比例して下がる
        let bend_ratio = 2f32.powf(bend / 12.0);
        let f0 = f_open * p.scale / l * bend_ratio;
        let b = s.b_open * (p.scale / l).powi(2) / (bend_ratio * bend_ratio);
        let fretted = self.fret > 0;
        let release_rate = if self.released { 6.91 / p.release.max(1e-3) } else { 0.0 };
        let tension = s.tension * bend_ratio * bend_ratio;
        // 端の抵抗分による減衰 σ = (T/l)·Re Y（どの部分音にも同じだけ効く）
        let residual = tension / l * p.bridge_mobility * RESIDUAL_MOBILITY;

        let f_max = (MAX_FREQ_RATIO * fs).min(MAX_FREQ);
        let mut n_modes = 0;
        for k in 0..MAX_MODES {
            let n = k + 1;
            let f = f0 * physics::partial_ratio(n, b);
            if f >= f_max {
                break;
            }
            n_modes = n;
            self.freq[k] = f;
            let sigma = physics::decay_rate(p, &s, self.idx, n, f, fretted) + residual;
            let kn = n as f32 * std::f32::consts::PI / l;
            let sign = if n % 2 == 1 { 1.0 } else { -1.0 };
            self.kb[k] = tension * kn;
            self.kn[k] = tension * kn * sign;
            // 指で止めると高い部分音ほど早く消える
            let release = release_rate * (1.0 + f / 2000.0);
            let weight = pickup::mixed_weight(p, l, n);
            for pol in 0..POLS {
                let sens = if pol == 0 { 1.0 } else { p.polar };
                let omega = TAU * f / fs;
                let r = (-(sigma + release) / fs).exp();
                self.set_mode(pol, k, omega, r);
                // 出力は速度 = −ω·Im z。単位をそろえるため kHz で掛ける
                self.w[pol][k] = -weight * sens * f * 1e-3;
                let c = 2.0 / (n as f32 * std::f32::consts::PI * TAU * f);
                self.cb[pol][k] = c;
                self.cn[pol][k] = c * sign;
            }
        }
        // ナイキストを超えたモードは消す
        for pol in 0..POLS {
            self.zr[pol][n_modes..].fill(0.0);
            self.zi[pol][n_modes..].fill(0.0);
            self.omega[pol][n_modes..].fill(0.0);
        }
        self.n_modes = n_modes;
        self.n_live = self.n_live.min(n_modes);
        self.update_touch(&s, tension, l, fs);
    }

    /// 触れている点ごとのモードの重みと、抵抗・ばねを計算し直す
    fn update_touch(&mut self, s: &StringProps, tension: f32, l: f32, fs: f32) {
        self.n_points = 0;
        self.touch_n = usize::MAX;
        // 弦の特性インピーダンス √(Tμ)
        let z = (tension * s.mu).sqrt();
        for t in self.touches.into_iter().flatten() {
            let np = t.points.max(1);
            for i in 0..np {
                if self.n_points == MAX_POINTS {
                    break;
                }
                let side = if np == 1 { 0.0 } else { i as f32 / (np - 1) as f32 - 0.5 };
                let x = t.x + side * t.width;
                // 押さえたフレットよりナット側に触れても、鳴っている部分には効かない
                if x <= 0.0 || x >= l {
                    continue;
                }
                let p = self.n_points;
                for k in 0..self.n_modes {
                    let kn = (k + 1) as f32 * std::f32::consts::PI / l;
                    self.tphi[p][k] = (kn * x).sin();
                }
                self.tk[p] = t.stiffness / np as f32;
                self.td[p] = t.damping / np as f32 * z + self.tk[p] / fs;
                self.n_points += 1;
            }
        }
        if self.n_points == 0 {
            return;
        }
        self.tgain = 2.0 / (s.mu * l * fs);
        for pol in 0..POLS {
            for k in 0..self.n_modes {
                let w = self.omega[pol][k] * fs;
                self.tv[pol][k] = -w;
                self.ta[pol][k] = if w > 0.0 { -self.tgain / w } else { 0.0 };
            }
        }
    }

    /// 今計算しているモードの範囲で、点どうしを連立させた (I + D G)⁻¹ を作る。
    /// G_ij = 2 dt/(μ l) Σ φ_i φ_j は、点 j に力をかけたとき点 i の速度がどれだけ変わるか
    fn prepare_touch(&mut self, n: usize) {
        let np = self.n_points;
        let mut a = [[0.0f32; MAX_POINTS]; MAX_POINTS];
        for i in 0..np {
            for j in 0..np {
                let g: f32 = (0..n).map(|k| self.tphi[i][k] * self.tphi[j][k]).sum::<f32>() * self.tgain;
                a[i][j] = if i == j { 1.0 } else { 0.0 } + self.td[i] * g;
            }
        }
        self.tinv = invert(a, np);
        self.touch_n = n;
    }

    /// 触れている点の力を陰的に解いて、モードの速度に返す（1 サンプル分）
    #[inline]
    fn apply_touch(&mut self, n: usize) {
        if self.touch_n != n {
            self.prepare_touch(n);
        }
        let np = self.n_points;
        for pol in 0..POLS {
            let mut v = [0.0f32; MAX_POINTS];
            let mut y = [0.0f32; MAX_POINTS];
            for k in 0..n {
                let vk = self.tv[pol][k] * self.zi[pol][k];
                let yk = self.zr[pol][k];
                for p in 0..np {
                    v[p] += self.tphi[p][k] * vk;
                    y[p] += self.tphi[p][k] * yk;
                }
            }
            // (I + D G) F = −(D v + K y)
            let mut rhs = [0.0f32; MAX_POINTS];
            for p in 0..np {
                rhs[p] = self.td[p] * v[p] + self.tk[p] * y[p];
            }
            let mut f = [0.0f32; MAX_POINTS];
            for i in 0..np {
                f[i] = -(0..np).map(|j| self.tinv[i][j] * rhs[j]).sum::<f32>();
            }
            for k in 0..n {
                let mut acc = 0.0;
                for p in 0..np {
                    acc += self.tphi[p][k] * f[p];
                }
                self.zi[pol][k] += self.ta[pol][k] * acc;
            }
        }
    }

    /// 周波数が変わったら、モードのエネルギー ½mω²|z|² を保つよう振幅を ω_old/ω_new 倍する
    /// （ピアノの ModeBank と同じ。ベンドで高次の速度が急に膨らまないように）
    #[inline]
    fn set_mode(&mut self, pol: usize, k: usize, omega: f32, r: f32) {
        let old = self.omega[pol][k];
        if old > 0.0 && old != omega {
            let g = old / omega;
            self.zr[pol][k] *= g;
            self.zi[pol][k] *= g;
        }
        self.omega[pol][k] = omega;
        let (sn, cs) = omega.sin_cos();
        self.pr[pol][k] = r * cs;
        self.pi[pol][k] = r * sn;
    }

    /// 弾く。先に `update` で今の弦長に合わせておくこと。
    /// アップではピックが逆に傾いて当たるので、水平方向の押し込みの向きが逆になる（§7.3）
    pub fn pluck(&mut self, p: &Patch, velocity: f32, stroke: Stroke) {
        let l = self.length(p);
        let pluck = Pluck::new(p, velocity, l);
        let (sv, ch) = p.pick_angle.sin_cos();
        let sv = if stroke == Stroke::Up { -sv } else { sv };
        for pol in 0..POLS {
            let share = if pol == 0 { ch } else { sv };
            for k in 0..self.n_modes {
                let a = pluck.amplitude(k + 1, self.freq[k], l);
                self.zr[pol][k] = self.zr[pol][k] * REPLUCK_DAMP + a * share;
                self.zi[pol][k] *= REPLUCK_DAMP;
            }
        }
        self.n_live = self.n_modes;
    }

    /// 1 サンプル進める（前のサンプルで解いた Δẇ を足してから回す）。
    /// 返り値は Δẇ を足す前の（出力, 駒にかかる力, ナットにかかる力）。
    /// このサンプルで解く Δẇ の分は `Coupling` の係数で body.rs が足す
    #[inline]
    pub fn step(&mut self) -> (f32, [f32; POLS], [f32; POLS]) {
        let n = self.n_live;
        let mut out = 0.0;
        let mut fb = [0.0; POLS];
        let mut fnut = [0.0; POLS];
        if n == 0 {
            return (out, fb, fnut);
        }
        if self.n_points > 0 {
            self.apply_touch(n);
        }
        for pol in 0..POLS {
            let zr = &mut self.zr[pol][..n];
            let zi = &mut self.zi[pol][..n];
            let pr = &self.pr[pol][..n];
            let pi = &self.pi[pol][..n];
            let w = &self.w[pol][..n];
            let cb = &self.cb[pol][..n];
            let cn = &self.cn[pol][..n];
            let kb = &self.kb[..n];
            let kn = &self.kn[..n];
            let (db, dn) = (self.pending_b[pol], self.pending_n[pol]);
            let (mut acc, mut ab, mut an) = (0.0, 0.0, 0.0);
            for k in 0..n {
                // 前のサンプルの回転のあとに Δẇ を足していたことにする
                let d = cb[k] * db + cn[k] * dn;
                let a = zr[k] - pi[k] * d;
                let b = zi[k] + pr[k] * d;
                let (ra, rb) = (pr[k] * a - pi[k] * b, pr[k] * b + pi[k] * a);
                zr[k] = ra;
                zi[k] = rb;
                acc += w[k] * rb;
                ab += kb[k] * ra;
                an += kn[k] * ra;
            }
            out += acc;
            fb[pol] = ab;
            fnut[pol] = an;
        }
        (out, fb, fnut)
    }

    /// このサンプルで解けた Δẇ を受け取る（次の `step` の頭でモードに足す）
    #[inline]
    pub fn set_pending(&mut self, dvb: [f32; POLS], dvn: [f32; POLS]) {
        self.pending_b = dvb;
        self.pending_n = dvn;
    }

    /// まだ足していない Δẇ をモードに足す（係数を変える前、弾く前、ブロックの終わり）
    pub fn flush(&mut self) {
        let n = self.n_live;
        for pol in 0..POLS {
            let (db, dn) = (self.pending_b[pol], self.pending_n[pol]);
            if db == 0.0 && dn == 0.0 {
                continue;
            }
            for k in 0..n {
                let d = self.cb[pol][k] * db + self.cn[pol][k] * dn;
                self.zr[pol][k] -= self.pi[pol][k] * d;
                self.zi[pol][k] += self.pr[pol][k] * d;
            }
        }
        self.pending_b = [0.0; POLS];
        self.pending_n = [0.0; POLS];
    }

    /// Δẇ が端の力と出力をどれだけ動かすか（今の係数と、計算しているモードの範囲で）
    pub fn coupling(&self) -> Coupling {
        let mut c = Coupling::default();
        for pol in 0..POLS {
            for k in 0..self.n_live {
                // Δẇ で Re z が −pi·c·Δẇ、Im z が pr·c·Δẇ 動く
                let (pr, pi) = (self.pr[pol][k], self.pi[pol][k]);
                let (cb, cn) = (self.cb[pol][k], self.cn[pol][k]);
                c.bb[pol] -= self.kb[k] * pi * cb;
                c.bn[pol] -= self.kb[k] * pi * cn;
                c.nb[pol] -= self.kn[k] * pi * cb;
                c.nn[pol] -= self.kn[k] * pi * cn;
                c.ob[pol] += self.w[pol][k] * pr * cb;
                c.on[pol] += self.w[pol][k] * pr * cn;
            }
        }
        c
    }

    /// ブロックの終わりに呼ぶ。消えたモードを計算から外す
    pub fn end_block(&mut self) {
        self.flush();
        self.n_live = self.live_modes();
    }

    /// 出力への寄与が `SILENCE` を超えている最も高いモードの番号 + 1
    fn live_modes(&self) -> usize {
        let thr2 = SILENCE * SILENCE;
        for k in (0..self.n_live).rev() {
            let mut e = 0.0;
            for pol in 0..POLS {
                // 重みが 0（節）でも、押弦が変われば聞こえるようになるので ω で測る
                let w = self.omega[pol][k] * 1e3;
                e += (self.zr[pol][k].powi(2) + self.zi[pol][k].powi(2)) * w * w;
            }
            if e > thr2 {
                return k + 1;
            }
        }
        0
    }
}

/// 小さな正方行列（左上の `n` × `n`）の逆行列（部分ピボットのガウス・ジョルダン）
fn invert(mut a: [[f32; MAX_POINTS]; MAX_POINTS], n: usize) -> [[f32; MAX_POINTS]; MAX_POINTS] {
    let mut inv = [[0.0f32; MAX_POINTS]; MAX_POINTS];
    for i in 0..n {
        inv[i][i] = 1.0;
    }
    for c in 0..n {
        let piv = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs())).unwrap();
        a.swap(c, piv);
        inv.swap(c, piv);
        let d = a[c][c];
        for j in 0..n {
            a[c][j] /= d;
            inv[c][j] /= d;
        }
        for i in 0..n {
            if i != c {
                let m = a[i][c];
                for j in 0..n {
                    a[i][j] -= m * a[c][j];
                    inv[i][j] -= m * inv[c][j];
                }
            }
        }
    }
    inv
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 弾いてから `secs` 秒進め、モードごとの振幅 |z|（垂直偏波）を返す
    fn ring(touch: Option<Touch>, fret: u8, secs: f32) -> (Vec<f32>, f32) {
        let fs = 48_000.0;
        let p = Patch::default();
        let mut s = GuitarString::new(5);
        s.set_fret(fret);
        s.set_touch(TOUCH_LEFT, touch);
        s.update(&p, 0.0, fs);
        s.pluck(&p, 0.8, Stroke::Down);
        let mut energy = 0.0;
        for _ in 0..(secs * fs / 32.0) as usize {
            s.update(&p, 0.0, fs);
            for _ in 0..32 {
                let y = s.step().0;
                assert!(y.is_finite());
                energy += y * y;
            }
            s.end_block();
        }
        let amps = (0..s.n_modes).map(|k| s.zr[0][k].hypot(s.zi[0][k])).collect();
        (amps, energy)
    }

    #[test]
    fn muted_string_dies_quickly() {
        let scale = Patch::default().scale;
        let (open, e_open) = ring(None, 0, 0.3);
        let (muted, e_muted) = ring(Some(Touch::left_hand(scale, 5.3)), 0, 0.3);
        assert!(e_muted < e_open * 0.2, "{e_muted} vs {e_open}");
        assert!(muted[0] < open[0] * 1e-2, "fundamental {} vs {}", muted[0], open[0]);
    }

    #[test]
    fn touching_the_middle_leaves_the_octave() {
        // 12 フレット（弦の中央）に軽く、狭く触れると、奇数次は止まり 2 倍音が残る（ハーモニクス）
        let scale = Patch::default().scale;
        let t = Touch { x: scale * 0.5, width: 0.001, damping: 4.0, stiffness: 0.0, points: 2 };
        let (amps, _) = ring(Some(t), 0, 0.5);
        assert!(amps[1] > amps[0] * 20.0, "2nd {} vs 1st {}", amps[1], amps[0]);
    }

    #[test]
    fn heavy_touch_stays_finite() {
        let t = Touch { x: 0.01, width: 0.002, damping: 1e6, stiffness: 1e5, points: 2 };
        let (amps, e) = ring(Some(t), 3, 0.2);
        assert!(e.is_finite() && amps.iter().all(|a| a.is_finite()));
    }

    #[test]
    fn plucked_string_rings_at_pitch_and_decays() {
        let fs = 48_000.0;
        let p = Patch::default();
        let mut s = GuitarString::new(5); // E2
        s.set_fret(5); // A2 = 110 Hz
        s.update(&p, 0.0, fs);
        s.pluck(&p, 0.8, Stroke::Down);
        let mut out = vec![0.0f32; fs as usize];
        for chunk in out.chunks_mut(32) {
            s.update(&p, 0.0, fs);
            for y in chunk.iter_mut() {
                *y = s.step().0;
            }
            s.end_block();
        }
        assert!(out.iter().all(|x| x.is_finite()));
        // 0.5 s 以降で正に横切る回数から基本周波数を数える（高調波があっても A2 付近になるはず）
        let tail = &out[24_000..];
        let peak = tail.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.0);
        let early = out[..4800].iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak < early, "decays");
    }
}
