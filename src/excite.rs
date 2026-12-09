//! ピック（docs/DESIGN.md §4）。今は線形のピック:
//! ピックが弦を三角形に押し込み、滑って離れた瞬間の形をモードに分ける。
//!
//! ```text
//! a_n = 2h / (π² n² α(1−α)) · sin(nπα)     三角形の初期変位（α = 弾く位置 / 弦長）
//!     · sinc(nπw / 2l)                     接触幅 w で角が丸まる
//!     · 1 / (1 + (2 f_n τ)²)               離れるのに τ かかるぶん高域が落ちる
//! ```
//!
//! τ はピックが柔らかいほど、弱く弾くほど長い（強く弾くと音量と明るさが一緒に上がる）。
//! 「ばね + 摩擦」の接触モデル（弾き直しで今の振動をまず止める動きも含む）は §10 の 4 で入れる。

use std::f32::consts::PI;

use crate::patch::Patch;
use crate::pickup::sinc;

/// 既定のピック（0.7 mm ナイロン）の剛性 [N/m] と、そのときピックが離れるのにかかる時間 [s]
const REF_STIFFNESS: f32 = 2e4;
const REF_RELEASE_TIME: f32 = 0.12e-3;
/// いちばん強く弾いたときの押し込み [m]
const MAX_DISPLACEMENT: f32 = 2.0e-3;
/// ベロシティ 0 と 1 の音量差 [dB]
const VELOCITY_RANGE_DB: f32 = 36.0;

pub struct Pluck {
    /// 押し込み [m]
    pub height: f32,
    /// 弾く位置 / 弦長
    pub alpha: f32,
    /// 接触幅 [m]
    pub edge: f32,
    /// ピックが離れるのにかかる時間 [s]
    pub release_time: f32,
}

impl Pluck {
    pub fn new(p: &Patch, velocity: f32, length: f32) -> Self {
        let v = velocity.clamp(0.0, 1.0);
        let height = MAX_DISPLACEMENT * 10f32.powf((v - 1.0) * VELOCITY_RANGE_DB / 20.0);
        // 右手は動かないので、押弦して弦が短くなると相対的にはナット側を弾くことになる
        let alpha = (p.pluck_pos * p.scale / length).clamp(0.005, 0.5);
        let release_time =
            REF_RELEASE_TIME * (REF_STIFFNESS / p.pick_stiffness).sqrt() * (1.6 - 0.8 * v);
        Self { height, alpha, edge: p.pick_edge, release_time }
    }

    /// 第 n モード（周波数 `f` [Hz]）の初期変位 [m]
    pub fn amplitude(&self, n: usize, f: f32, length: f32) -> f32 {
        let nf = n as f32;
        let a = self.alpha;
        let tri = 2.0 * self.height / (PI * PI * nf * nf * a * (1.0 - a)) * (nf * PI * a).sin();
        let edge = sinc(0.5 * nf * PI * self.edge / length);
        let x = 2.0 * f * self.release_time;
        tri * edge / (1.0 + x * x)
    }
}
