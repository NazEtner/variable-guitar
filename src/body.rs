//! 全弦が共有する駒とナットのアドミタンス（docs/DESIGN.md §3, §6, §8.1, §8.2）。
//!
//! 駒の側はボディのモード、ナット（押弦ならフレット）の側はネックのモードを、
//! 減衰する振動子（複素位相子）の束として時間領域で持つ。
//!
//! ```text
//! 弦の端の力        F_j = T·Σ k_n q_n               （ナット側は T·Σ k_n (−1)^{n+1} q_n）
//! モードへの一般化力  G_m = Σ_{j,p} ψ_{m,j,p} F_{j,p}   （p = 垂直 / 水平）
//! 端の速度          V_{j,p} = Σ_m ψ_{m,j,p} ẋ_m       → 弦のモードへ返す（string.rs）
//! ```
//!
//! 弦の端の力は端の速度の変化 Δẇ に即座に応じる（モードを有限個で打ち切った弦の端は硬いばねに見える）。
//! 駒が軽いと陽に進めるだけでは発散するので、毎サンプル Δẇ と力を連立させて解く（陰的な結合）。
//! 連立の行列（24 × 24: 端 2 × 弦 6 × 偏波 2）はブロックごとに逆行列にしておく。
//!
//! モードの向き ψ に垂直と水平の両方の成分があるので、偏波のあいだでエネルギーが行き来する。
//! ボディのモードは弦の並びに沿ってねじれ（高音側と低音側で逆位相）を持ち、
//! ネックのモードの振幅は押さえたフレットの位置で変わる → デッドスポットがフレットごとに出る。

use std::f32::consts::{PI, TAU};

use crate::patch::Patch;
use crate::physics::NUM_STRINGS;
use crate::string::Coupling;
use crate::util::rng::hash_bipolar;

pub const BODY_MODES: usize = 16;
pub const NECK_MODES: usize = 8;
const POLS: usize = 2;
/// 連立させる未知数の数（端 2 × 弦 × 偏波）
const DIM: usize = 2 * NUM_STRINGS * POLS;

/// 端・弦・偏波 → 未知数の番号
#[inline]
fn idx(end: usize, j: usize, p: usize) -> usize {
    end * NUM_STRINGS * POLS + j * POLS + p
}

pub type EndVec = [[f32; POLS]; NUM_STRINGS];

/// ボディ（アルダー 500 kg/m³、Body Mass 1）のモードの周波数 [Hz]。
/// 楽器全体の曲げ・ねじれ（100〜300 Hz）から、板としてのモード（〜3.5 kHz）まで
const BODY_FREQS: [f32; BODY_MODES] = [
    110.0, 165.0, 240.0, 330.0, 420.0, 540.0, 680.0, 820.0, 1000.0, 1220.0, 1480.0, 1780.0, 2150.0,
    2550.0, 3000.0, 3500.0,
];
const BODY_DAMPING: f32 = 0.02;
const BODY_DENSITY_REF: f32 = 500.0;

/// ネック（12 GPa、Neck Mass 1）のモードの周波数 [Hz]。曲げ（垂直・水平）とねじれ
const NECK_FREQS: [f32; NECK_MODES] = [175.0, 305.0, 420.0, 690.0, 980.0, 1340.0, 1790.0, 2350.0];
const NECK_DAMPING: f32 = 0.015;
const NECK_STIFFNESS_REF: f32 = 12e9;
/// ネックの共振の山でのモビリティ [s/kg]（実測で数十 ms/kg 程度）
const NECK_PEAK_MOBILITY: f32 = 0.03;
/// ナットからネックの付け根まで [m]（これより先のフレットはボディの上で、ネックはほとんど動かない）
const NECK_LENGTH: f32 = 0.45;
/// 隣り合う弦の間隔のぶん、ねじれのモードで位相が変わる量（弦 1 と 6 で ±1）
const STRING_SPREAD: f32 = 2.5;
/// 水平方向の動きやすさ（垂直に対して）
const HORIZONTAL_SCALE: f32 = 0.7;
/// モードの向きのばらつき [rad]（0 = すべて垂直）
const DIRECTION_SPREAD: f32 = 0.8;

#[derive(Clone, Copy)]
struct Modes<const N: usize> {
    zr: [f32; N],
    zi: [f32; N],
    pr: [f32; N],
    pi: [f32; N],
    /// 角周波数 [rad/s]
    omega: [f32; N],
    /// 力積から Im z への係数 dt/(M Ω)
    gain: [f32; N],
    /// 弦 j・方向 p でのモードの形
    psi: [[[f32; POLS]; NUM_STRINGS]; N],
    n: usize,
}

impl<const N: usize> Modes<N> {
    fn new() -> Self {
        Self {
            zr: [0.0; N],
            zi: [0.0; N],
            pr: [0.0; N],
            pi: [0.0; N],
            omega: [0.0; N],
            gain: [0.0; N],
            psi: [[[0.0; POLS]; NUM_STRINGS]; N],
            n: 0,
        }
    }

    /// モード m の周波数 [Hz]・減衰比・モード質量 [kg] を設定する
    fn set(&mut self, m: usize, f: f32, zeta: f32, mass: f32, fs: f32) {
        let w = TAU * f;
        let old = self.omega[m];
        if old > 0.0 && old != w {
            // 周波数が変わってもエネルギーを保つ（弦の set_mode と同じ）
            self.zr[m] *= old / w;
            self.zi[m] *= old / w;
        }
        self.omega[m] = w;
        let r = (-zeta * w / fs).exp();
        let (s, c) = (w / fs).sin_cos();
        self.pr[m] = r * c;
        self.pi[m] = r * s;
        self.gain[m] = 1.0 / (fs * mass * w);
    }

    /// 力を受けずに 1 サンプル回し、そのときの端の速度を返す
    #[inline]
    fn rotate(&mut self, vel: &mut EndVec) {
        *vel = [[0.0; POLS]; NUM_STRINGS];
        for m in 0..self.n {
            let (a, b) = (self.zr[m], self.zi[m]);
            self.zr[m] = self.pr[m] * a - self.pi[m] * b;
            self.zi[m] = self.pr[m] * b + self.pi[m] * a;
            // 速度 = −Ω Im z
            let v = -self.omega[m] * self.zi[m];
            let psi = &self.psi[m];
            for j in 0..NUM_STRINGS {
                vel[j][0] += psi[j][0] * v;
                vel[j][1] += psi[j][1] * v;
            }
        }
    }

    /// 端の力の力積をモードに加える（力積 G dt で速度が G dt / M 変わる）
    #[inline]
    fn apply(&mut self, force: &EndVec) {
        for m in 0..self.n {
            let psi = &self.psi[m];
            let mut g = 0.0;
            for j in 0..NUM_STRINGS {
                g += psi[j][0] * force[j][0] + psi[j][1] * force[j][1];
            }
            self.zi[m] -= g * self.gain[m];
        }
    }

    /// 端の力 → 端の速度の変化 の行列 H = Ψᵀ diag(1/(M fs)) Ψ の (j,p), (j',p') 成分
    fn h(&self, j: usize, p: usize, j2: usize, p2: usize) -> f32 {
        let mut h = 0.0;
        for m in 0..self.n {
            h += self.psi[m][j][p] * self.psi[m][j2][p2] * self.gain[m] * self.omega[m];
        }
        h
    }

    fn is_quiet(&self) -> bool {
        (0..self.n).all(|m| self.zr[m].abs() < 1e-12 && self.zi[m].abs() < 1e-12)
    }

    fn reset(&mut self) {
        self.zr.fill(0.0);
        self.zi.fill(0.0);
    }
}

/// モード m の向き（垂直・水平の成分）と、弦の並びに沿ったねじれ
fn direction(seed: u32, m: usize) -> ([f32; POLS], f32) {
    let theta = DIRECTION_SPREAD * hash_bipolar(seed, m as u32);
    let twist = hash_bipolar(seed + 7, m as u32);
    ([theta.cos(), theta.sin() * HORIZONTAL_SCALE], twist)
}

pub struct Body {
    body: Modes<BODY_MODES>,
    neck: Modes<NECK_MODES>,
    /// 駒側・ナット側の、弦ごとの端の速度（前のサンプルの終わり）
    bridge_vel: EndVec,
    nut_vel: EndVec,
    /// 弦の係数（Δẇ → 力）と、連立の逆行列 (I − H K)⁻¹
    coupling: [Coupling; NUM_STRINGS],
    h: [[[f32; POLS * NUM_STRINGS]; POLS * NUM_STRINGS]; 2],
    inv: [[f32; DIM]; DIM],
    key: Option<(Patch, [u8; NUM_STRINGS], f32)>,
}

impl Default for Body {
    fn default() -> Self {
        Self::new()
    }
}

impl Body {
    pub fn new() -> Self {
        Self {
            body: Modes::new(),
            neck: Modes::new(),
            bridge_vel: [[0.0; POLS]; NUM_STRINGS],
            nut_vel: [[0.0; POLS]; NUM_STRINGS],
            coupling: [Coupling::default(); NUM_STRINGS],
            h: [[[0.0; POLS * NUM_STRINGS]; POLS * NUM_STRINGS]; 2],
            inv: [[0.0; DIM]; DIM],
            key: None,
        }
    }

    pub fn reset(&mut self) {
        self.body.reset();
        self.neck.reset();
        self.bridge_vel = [[0.0; POLS]; NUM_STRINGS];
        self.nut_vel = [[0.0; POLS]; NUM_STRINGS];
    }

    /// ブロックの頭で呼ぶ。`frets` は弦ごとに押さえているフレット（ネック側の接点の位置）
    pub fn update(&mut self, p: &Patch, frets: [u8; NUM_STRINGS], fs: f32) {
        let patch = p.body_part();
        let key = (patch, frets, fs);
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        let f_max = 0.45 * fs;

        // ボディ: 剛性は木のまま、質量が密度と Body Mass に比例する → f ∝ 1/√(密度·質量)
        let mass_ratio = p.body_density / BODY_DENSITY_REF * p.body_mass;
        let mut n = 0;
        for m in 0..BODY_MODES {
            let f0 = BODY_FREQS[m] * (1.0 + 0.06 * hash_bipolar(11, m as u32));
            let f = f0 / mass_ratio.sqrt();
            if f >= f_max {
                break;
            }
            n = m + 1;
            // 共振から外れたところでのモビリティ 1/(MΩ) が Bridge Mobility になるようにモード質量を決める
            let mass = mass_ratio / (p.bridge_mobility * TAU * f0);
            let zeta = BODY_DAMPING * (1.0 + 0.3 * hash_bipolar(13, m as u32));
            self.body.set(m, f, zeta, mass, fs);
            let (dir, twist) = direction(17, m);
            for j in 0..NUM_STRINGS {
                let a = 1.0 + twist * (j as f32 - STRING_SPREAD) / STRING_SPREAD;
                self.body.psi[m][j] = [a * dir[0], a * dir[1]];
            }
        }
        self.body.n = n;

        // ネック: 曲げの周波数 ∝ √(E/質量)。モード質量は共振の山が NECK_PEAK_MOBILITY になるよう決める
        let stiff = (p.neck_stiffness / NECK_STIFFNESS_REF).sqrt();
        let mut n = 0;
        for m in 0..NECK_MODES {
            let f0 = NECK_FREQS[m] * (1.0 + 0.06 * hash_bipolar(19, m as u32));
            let f = f0 * stiff / p.neck_mass.sqrt();
            if f >= f_max {
                break;
            }
            n = m + 1;
            let zeta = NECK_DAMPING * (1.0 + 0.3 * hash_bipolar(23, m as u32));
            let mass = p.neck_mass / (NECK_PEAK_MOBILITY * 2.0 * NECK_DAMPING * TAU * f0);
            self.neck.set(m, f, zeta, mass, fs);
            let (dir, twist) = direction(29, m);
            for j in 0..NUM_STRINGS {
                // 付け根で固定・ヘッド側が自由な片持ち梁の形 cos((m + ½)π s)
                let from_nut = p.scale * (1.0 - 2f32.powf(-(frets[j] as f32) / 12.0));
                let s = from_nut / NECK_LENGTH;
                let shape = if s < 1.0 { ((m as f32 + 0.5) * PI * s).cos() } else { 0.0 };
                let a = shape * (1.0 + 0.5 * twist * (j as f32 - STRING_SPREAD) / STRING_SPREAD);
                self.neck.psi[m][j] = [a * dir[0], a * dir[1]];
            }
        }
        self.neck.n = n;

        for a in 0..NUM_STRINGS * POLS {
            for b in 0..NUM_STRINGS * POLS {
                let (j, p, j2, p2) = (a / POLS, a % POLS, b / POLS, b % POLS);
                self.h[0][a][b] = self.body.h(j, p, j2, p2);
                self.h[1][a][b] = self.neck.h(j, p, j2, p2);
            }
        }
    }

    /// ボディもネックももう動いていない（弦がすべて止まっていれば計算を省ける）
    pub fn is_quiet(&self) -> bool {
        self.body.is_quiet() && self.neck.is_quiet()
    }

    /// ブロックの頭（弦の `update` と弾いたあと）で、弦の係数から連立の逆行列を作る
    pub fn prepare(&mut self, coupling: [Coupling; NUM_STRINGS]) {
        self.coupling = coupling;
        // A = I − H K。K は同じ弦・同じ偏波の中で、駒側とナット側の Δẇ を力に結ぶ
        let mut a = [[0f64; DIM]; DIM];
        for e in 0..2 {
            for jp in 0..NUM_STRINGS * POLS {
                let row = e * NUM_STRINGS * POLS + jp;
                a[row][row] += 1.0;
                for jp2 in 0..NUM_STRINGS * POLS {
                    let h = self.h[e][jp][jp2] as f64;
                    if h == 0.0 {
                        continue;
                    }
                    let (j2, p2) = (jp2 / POLS, jp2 % POLS);
                    let c = &coupling[j2];
                    // 端 e の力 / 端 e2 の Δẇ
                    let k = if e == 0 { [c.bb[p2], c.bn[p2]] } else { [c.nb[p2], c.nn[p2]] };
                    for e2 in 0..2 {
                        a[row][idx(e2, j2, p2)] -= h * k[e2] as f64;
                    }
                }
            }
        }
        // ガウス・ジョルダン（部分ピボット）で逆行列
        let mut inv = [[0f64; DIM]; DIM];
        for i in 0..DIM {
            inv[i][i] = 1.0;
        }
        for col in 0..DIM {
            let piv = (col..DIM).max_by(|&x, &y| a[x][col].abs().total_cmp(&a[y][col].abs())).unwrap();
            a.swap(col, piv);
            inv.swap(col, piv);
            let d = a[col][col];
            for k in 0..DIM {
                a[col][k] /= d;
                inv[col][k] /= d;
            }
            for r in 0..DIM {
                if r != col {
                    let f = a[r][col];
                    if f != 0.0 {
                        for k in 0..DIM {
                            a[r][k] -= f * a[col][k];
                            inv[r][k] -= f * inv[col][k];
                        }
                    }
                }
            }
        }
        for r in 0..DIM {
            for c in 0..DIM {
                self.inv[r][c] = inv[r][c] as f32;
            }
        }
    }

    /// 1 サンプル進める。`fb` / `fnut` は Δẇ を足す前の弦の端の力。
    /// 端の速度の変化 Δẇ（駒側, ナット側）を連立で解いて返し、Δẇ を含めた力でモードを押す
    #[inline]
    pub fn step(&mut self, fb: &EndVec, fnut: &EndVec, dvb: &mut EndVec, dvn: &mut EndVec) {
        let mut vb = [[0.0; POLS]; NUM_STRINGS];
        let mut vn = [[0.0; POLS]; NUM_STRINGS];
        self.body.rotate(&mut vb);
        self.neck.rotate(&mut vn);

        // 右辺: 力を受けなかったときの速度の変化 + 今の力による変化（H F⁰）
        let mut rhs = [0f32; DIM];
        for (e, (v, v_old, f)) in [(&vb, &self.bridge_vel, fb), (&vn, &self.nut_vel, fnut)].into_iter().enumerate() {
            for a in 0..NUM_STRINGS * POLS {
                let (j, p) = (a / POLS, a % POLS);
                let mut x = v[j][p] - v_old[j][p];
                let h = &self.h[e][a];
                for b in 0..NUM_STRINGS * POLS {
                    x += h[b] * f[b / POLS][b % POLS];
                }
                rhs[e * NUM_STRINGS * POLS + a] = x;
            }
        }
        let mut dv = [0f32; DIM];
        for r in 0..DIM {
            let row = &self.inv[r];
            let mut x = 0.0;
            for c in 0..DIM {
                x += row[c] * rhs[c];
            }
            dv[r] = x;
        }

        // Δẇ を含めた力でモードを押す
        let mut fb2 = *fb;
        let mut fn2 = *fnut;
        for j in 0..NUM_STRINGS {
            let c = &self.coupling[j];
            for p in 0..POLS {
                let (b, n) = (dv[idx(0, j, p)], dv[idx(1, j, p)]);
                dvb[j][p] = b;
                dvn[j][p] = n;
                fb2[j][p] += c.bb[p] * b + c.bn[p] * n;
                fn2[j][p] += c.nb[p] * b + c.nn[p] * n;
                self.bridge_vel[j][p] += b;
                self.nut_vel[j][p] += n;
            }
        }
        self.body.apply(&fb2);
        self.neck.apply(&fn2);
    }

    /// 弦の出力のうち、このサンプルの Δẇ による分
    #[inline]
    pub fn output_correction(&self, dvb: &EndVec, dvn: &EndVec) -> f32 {
        let mut y = 0.0;
        for j in 0..NUM_STRINGS {
            let c = &self.coupling[j];
            for p in 0..POLS {
                y += c.ob[p] * dvb[j][p] + c.on[p] * dvn[j][p];
            }
        }
        y
    }
}
