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
const TERMINATION_OPEN: f32 = 0.5;
const TERMINATION_FRETTED: f32 = 0.8;
/// 内部損失 0.1（鋼）のとき 4 kHz の部分音の T60 が 1 s 弱になる係数 [s]
const INTERNAL_LOSS_COEF: f32 = 1.3e-7;
/// 巻線どうしの摩擦の分だけ巻弦は内部損失が大きい
const WOUND_LOSS_FACTOR: f32 = 2.5;
/// 部分音ごとの損失のばらつき（±）
const LOSS_SPREAD: f32 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StringProps {
    /// 外径 [m]
    pub diameter: f32,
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
    StringProps { diameter, mu, tension, b_open, wound, axial }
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
    let w = 2.0 * PI * f;
    let internal = p.internal_loss * INTERNAL_LOSS_COEF * w * w
        * if s.wound { WOUND_LOSS_FACTOR } else { 1.0 };
    let term = if fretted { TERMINATION_FRETTED } else { TERMINATION_OPEN };
    // 弦ごと・部分音ごとに固定のばらつき（毎回同じ音になる）
    let spread = 1.0 + LOSS_SPREAD * hash_bipolar(idx as u32 + 1, n as u32);
    air + (internal + term) * spread
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn fundamental_is_kept() {
        assert!((partial_ratio(1, 50.0) - 1.0).abs() < 1e-6);
        assert!(partial_ratio(2, 1e-4) > 2.0);
    }
}
