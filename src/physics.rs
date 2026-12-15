//! ゲージと素材から張力・線密度・剛性、部分音ごとの損失を求める（docs/DESIGN.md §2, §6, §8.2）。

use std::f32::consts::PI;

use crate::patch::Patch;
use crate::util::rng::hash_bipolar;

pub const NUM_STRINGS: usize = 6;

/// 標準チューニングの開放弦（1 弦 = E4 … 6 弦 = E2）
pub const OPEN_NOTES: [u8; NUM_STRINGS] = [64, 59, 55, 50, 45, 40];

/// 実物の弦セット（.010–.046）のゲージ [inch]
const SET_GAUGE: [f32; NUM_STRINGS] = [0.010, 0.013, 0.017, 0.026, 0.036, 0.046];
const SET_WOUND: [bool; NUM_STRINGS] = [false, false, false, true, true, true];
/// 巻弦のコア径 / 外径
const SET_CORE: [f32; NUM_STRINGS] = [1.0, 1.0, 1.0, 0.46, 0.40, 0.36];
/// 巻弦の線密度 / 同じ外径の鋼の棒の線密度（メーカーの単位重量から）
const WOUND_FILL: f32 = 0.82;

/// 空気の粘性 [Pa·s] と密度 [kg/m³]
const AIR_VISCOSITY: f32 = 1.8e-5;
const AIR_DENSITY: f32 = 1.2;

/// ナットの溝・フレットと指の肉で失う減衰率 [1/s]（押弦すると指の分だけ増える）。
/// 駒とネックが動いて失う分は、部分音ごとに body.rs のモードとの結合から出る
const TERMINATION_OPEN: f32 = 0.1;
const TERMINATION_FRETTED: f32 = 0.2;
/// 内部損失 0.1（鋼）のとき、周波数に比例する損失 [1/s / kHz]（コア径 `LOSS_CORE` で）。
/// DI 録音の部分音の減衰に合わせた値（DESIGN §8.2, §8.8）
const INTERNAL_LOSS: f32 = 0.46;
const LOSS_CORE: f32 = 0.254e-3;
/// コア径の 2 乗で増える分の上限 [倍]（実物のセットの外の太さで、鳴らなくなるのを防ぐ）
const LOSS_CORE_MAX: f32 = 8.0;
/// 巻線どうしの摩擦による、周波数の 2 乗に比例する損失 [1/s / kHz²]（外径 `WINDING_DIAMETER` で、巻弦だけ）
const WINDING_LOSS: f32 = 0.77;
const WINDING_DIAMETER: f32 = 0.660e-3;
/// 部分音ごとの損失のばらつき（±）
const LOSS_SPREAD: f32 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StringProps {
    /// 外径 [m]
    pub diameter: f32,
    /// コアの径 [m]（プレーン弦は外径と同じ）
    pub core: f32,
    /// 線密度 [kg/m]
    pub mu: f32,
    /// 開放弦の張力 [N]（音高から逆算）
    pub tension: f32,
    /// 開放弦の非調和係数 B = π³ E d_core⁴ / (64 T L²)
    pub b_open: f32,
    pub wound: bool,
    /// 伸びに対する剛性 E·A_core [N]（巻弦はコアだけが受け持つ。張力変調に使う）
    pub axial: f32,
}

/// 弦 `idx`（0 = 1 弦）の物理量。張力は開放弦の音高 `f_open` [Hz] を保つように決める
pub fn string_props(p: &Patch, idx: usize, f_open: f32) -> StringProps {
    let ratio = SET_GAUGE[idx] / SET_GAUGE[0];
    let diameter = p.gauge * ratio.powf(p.gauge_tracking);
    let wound = SET_WOUND[idx];
    let (core, fill) = if wound {
        ((SET_CORE[idx] * p.core_ratio).clamp(0.05, 1.0), WOUND_FILL)
    } else {
        (1.0, 1.0)
    };
    let mu = p.density * PI * diameter * diameter * 0.25 * fill;
    let tension = mu * (2.0 * p.scale * f_open).powi(2);
    let d_core = diameter * core;
    let b_open = PI.powi(3) * p.youngs * d_core.powi(4) / (64.0 * tension * p.scale * p.scale);
    let axial = p.youngs * PI * d_core * d_core * 0.25;
    StringProps { diameter, core: d_core, mu, tension, b_open, wound, axial }
}

/// 第 n 部分音の周波数 / 基本周波数。剛性があっても基本周波数は動かさない（§0「音高は変えない」）
#[inline]
pub fn partial_ratio(n: usize, b: f32) -> f32 {
    let n = n as f32;
    n * ((1.0 + b * n * n) / (1.0 + b)).sqrt()
}

/// 第 n 部分音（周波数 `f` [Hz]）の振幅の減衰率 σ [1/s]
pub fn decay_rate(p: &Patch, s: &StringProps, idx: usize, n: usize, f: f32, fretted: bool) -> f32 {
    // 空気の粘性（Valette のモデル）。鋼の弦ではごく小さいが、軽くて太い弦では効いてくる
    let air = (2.0 * PI * AIR_VISCOSITY
        + 2.0 * PI * s.diameter * (PI * AIR_VISCOSITY * AIR_DENSITY * f).sqrt())
        / (2.0 * s.mu);
    let khz = f * 1e-3;
    let friction = INTERNAL_LOSS * (s.core / LOSS_CORE).powi(2).min(LOSS_CORE_MAX) * khz;
    let winding = if s.wound { WINDING_LOSS * s.diameter / WINDING_DIAMETER * khz * khz } else { 0.0 };
    let internal = p.internal_loss / 0.1 * (friction + winding);
    let term = if fretted { TERMINATION_FRETTED } else { TERMINATION_OPEN };
    // 弦ごと・部分音ごとに固定のばらつき（毎回同じ音になる）
    let spread = 1.0 + LOSS_SPREAD * hash_bipolar(idx as u32 + 1, n as u32);
    air + (internal + term) * spread
}

/// 指板の上のいちばん高いフレット（リリーフの凹みの端）
pub const LAST_FRET: u8 = 22;
/// ナットの溝の高さ（フレットの頂点の面から）[m]
pub const NUT_HEIGHT: f32 = 0.25e-3;

/// `fret` フレット（小数でもよい）の駒からの位置 [m]
#[inline]
pub fn fret_x(scale: f32, fret: f32) -> f32 {
    scale * 2f32.powf(-fret / 12.0)
}

/// ネックのリリーフで、駒から `x` [m] のフレットの頂点がどれだけ下がっているか [m]（DESIGN §3）
fn relief_depth(p: &Patch, x: f32) -> f32 {
    let last = fret_x(p.scale, LAST_FRET as f32);
    let s = ((p.scale - x) / (p.scale - last)).clamp(0.0, 1.0);
    p.neck_relief * 4.0 * s * (1.0 - s)
}

/// 駒の上の弦の高さ [m]: 開放弦の 12 フレットでの隙間がちょうど Action になるように決める
fn saddle_height(p: &Patch) -> f32 {
    2.0 * (p.action - relief_depth(p, 0.5 * p.scale)) - NUT_HEIGHT
}

/// `cut` フレット（0 = 開放、小数でもよい）で切られた弦と、駒から `x` [m] にあるフレットの頂点との隙間 [m]。
/// 弦は `cut` フレットの頂点（開放ならナットの溝）から駒まで直線に張られている
pub fn fret_gap(p: &Patch, cut: f32, x: f32) -> f32 {
    let h = saddle_height(p);
    let (xe, he) = if cut <= 0.0 {
        (p.scale, NUT_HEIGHT)
    } else {
        let xe = fret_x(p.scale, cut);
        (xe, -relief_depth(p, xe))
    };
    he + (h - he) * (1.0 - x / xe) + relief_depth(p, x)
}

/// `fret` を押さえた弦が、そのフレットよりナット側（駒から `x` [m]）で開放のときより押し下げられている深さ [m]。
/// 押さえた弦はナットの溝からそのフレットの頂点まで直線に張られている（指を緩めて浮き上がる量、DESIGN §7.7 の 3）
pub fn pressed_depth(p: &Patch, fret: f32, x: f32) -> f32 {
    let xf = fret_x(p.scale, fret);
    let open = fret_gap(p, 0.0, x) - relief_depth(p, x);
    let hf = -relief_depth(p, xf);
    let pressed = hf + (NUT_HEIGHT - hf) * (x - xf) / (p.scale - xf).max(1e-6);
    (open - pressed).max(0.0)
}

/// 押弦によるシャープとサドルの補正（Intonation）を合わせた周波数の比（DESIGN §3）。`pos` は押さえたフレット（0 なら 1）
pub fn fretting_ratio(p: &Patch, s: &StringProps, pos: f32) -> f32 {
    if pos <= 0.0 {
        return 1.0;
    }
    let sharp = |f: f32| {
        let xf = fret_x(p.scale, f);
        let d = fret_gap(p, 0.0, xf).max(0.0);
        let dl = 0.5 * d * d * (1.0 / (p.scale - xf).max(1e-4) + 1.0 / xf);
        (1.0 + s.axial * dl / (p.scale * s.tension)).sqrt()
    };
    // 12 フレットのシャープを Intonation の割合だけ打ち消すように、駒を δ 下げる
    let c = sharp(12.0).ln() * p.intonation.clamp(0.0, 1.0);
    let e = (-c).exp();
    let delta = p.scale * (e - 1.0) / (1.0 - 2.0 * e);
    let xf = fret_x(p.scale, pos);
    sharp(pos) * xf * (p.scale + delta) / ((xf + delta) * p.scale)
}

/// 弾性床の考え方での接触のばね [N/m] の係数（ヤング率 × これ × 接している幅）
const CONTACT_FOUNDATION: f32 = 1e-3;
/// フレット（洋白）のヤング率 [Pa]、頂の幅 [m]、臨界減衰に対する抵抗の比
const FRET_YOUNGS: f32 = 130e9;
pub const FRET_CROWN: f32 = 2e-3;
pub const FRET_LOSS: f32 = 0.05;

/// 幅 `width` [m] で接するときの接触のばね [N/m]
pub fn contact_stiffness(youngs: f32, width: f32) -> f32 {
    youngs * CONTACT_FOUNDATION * width
}

/// フレットの接触のばね [N/m]
pub fn fret_stiffness() -> f32 {
    contact_stiffness(FRET_YOUNGS, FRET_CROWN)
}

/// サドルの材質の損失（臨界減衰に対する抵抗の比）。柔らかいほど大きい（プラスチック 0.27、骨 0.1、鋼 0.02）
pub fn saddle_loss(youngs: f32) -> f32 {
    (0.1 * (youngs / 15e9).powf(-0.6)).clamp(0.005, 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_is_the_gap_at_the_12th_fret() {
        let p = Patch::default();
        let g = fret_gap(&p, 0.0, fret_x(p.scale, 12.0));
        assert!((g - p.action).abs() < 1e-6, "{g}");
        // 押さえるほど次のフレットとの隙間は小さい（駒に近い側の直線が寝る）
        let near = fret_gap(&p, 5.0, fret_x(p.scale, 6.0));
        assert!(near > 0.0 && near < 0.5e-3, "{near}");
    }

    #[test]
    fn fretting_sharp_and_intonation() {
        let cents = |r: f32| 1200.0 * r.log2();
        let raw = Patch { intonation: 0.0, ..Patch::default() };
        let e4 = string_props(&raw, 0, hz(64));
        let e2 = string_props(&raw, 5, hz(40));
        // 12 フレットで 1 弦約 2 セント、6 弦約 5 セント（DESIGN §3 の見込み）
        let c1 = cents(fretting_ratio(&raw, &e4, 12.0));
        let c6 = cents(fretting_ratio(&raw, &e2, 12.0));
        assert!((1.0..3.0).contains(&c1), "{c1}");
        assert!((3.0..7.0).contains(&c6), "{c6}");
        // Intonation 100 % では 12 フレットが合い、ほかのフレットも 4 セント以内
        let p = Patch::default();
        assert!(cents(fretting_ratio(&p, &e2, 12.0)).abs() < 0.01);
        for f in [1.0, 3.0, 5.0, 7.0, 17.0, 22.0] {
            let c = cents(fretting_ratio(&p, &e2, f));
            // 12 フレットで合わせた補正は、ローフレットではナットの溝の高さの分だけ足りず、ハイフレットでは効きすぎる（実物も同じ）
            assert!(c.abs() < 4.0, "fret {f}: {c}");
        }
        // 弦高 10 mm ではずっと大きくずれる
        let high = Patch { action: 10e-3, intonation: 0.0, ..Patch::default() };
        assert!(cents(fretting_ratio(&high, &e2, 12.0)) > 50.0);
    }

    fn hz(note: u8) -> f32 {
        440.0 * 2f32.powf((note as f32 - 69.0) / 12.0)
    }

    #[test]
    fn real_values() {
        let p = Patch::default();
        // .010 の E4（DESIGN §2: T ≈ 73 N, B ≈ 1.3e-5）
        let e4 = string_props(&p, 0, hz(64));
        assert!((e4.tension - 73.0).abs() < 3.0, "T = {}", e4.tension);
        assert!((e4.b_open / 1.3e-5 - 1.0).abs() < 0.15, "B = {}", e4.b_open);
        // .046 の E2 は実物で約 78 N
        let e2 = string_props(&p, 5, hz(40));
        assert!((e2.tension - 78.0).abs() < 4.0, "T = {}", e2.tension);
    }

    /// DI 録音（EGFxSet、0〜12 フレットの中央値）の T60 に近い（DESIGN §8.2, §8.8）。
    /// 駒とネックの結合の分は入っていないので、結合の効きにくい 600 Hz より上で比べる
    #[test]
    fn decay_matches_di_recordings() {
        let p = Patch::default();
        // (弦, 部分音の周波数 [Hz], 録音の T60 [s])
        for (idx, f, t60) in [(0, 900.0, 4.2), (0, 1800.0, 3.25), (0, 3500.0, 2.0), (1, 1800.0, 2.95), (2, 1800.0, 2.4), (3, 1800.0, 1.66), (4, 1800.0, 1.35), (5, 1800.0, 1.0)] {
            let s = string_props(&p, idx, hz(OPEN_NOTES[idx]));
            // 部分音ごとのばらつきは平均する
            let sigma = (1..=64).map(|n| decay_rate(&p, &s, idx, n, f, true)).sum::<f32>() / 64.0;
            let r = 6.908 / sigma / t60;
            assert!((0.7..1.45).contains(&r), "string {} at {f} Hz: {:.2} s, recorded {t60} s", idx + 1, 6.908 / sigma);
        }
    }

    #[test]
    fn fundamental_is_kept() {
        assert!((partial_ratio(1, 50.0) - 1.0).abs() < 1e-6);
        assert!(partial_ratio(2, 1e-4) > 2.0);
    }
}
