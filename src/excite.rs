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

/// 左手が弦に軽く触れて止める（ミュート弦、デッドノート）ときの抵抗の合計（弦の特性インピーダンス √(Tμ) の倍数）
const LEFT_MUTE_DAMPING: f32 = 8.0;
/// 左手の指の腹のばね [N/m]（押さえずに触れているだけなので弱い）
const LEFT_MUTE_STIFFNESS: f32 = 300.0;
/// 左手が触れる幅 [m]（2 本の指の腹が並んでいる）
const LEFT_MUTE_WIDTH: f32 = 0.016;
/// Palm Mute = 1 のときの手のひらの抵抗（√(Tμ) の倍数）とばね [N/m]
const PALM_DAMPING: f32 = 20.0;
const PALM_STIFFNESS: f32 = 1000.0;
/// 手のひらが触れる幅 [m]
const PALM_WIDTH: f32 = 0.02;
/// 左手が触れる点の数（幅の両端）
pub const LEFT_MUTE_POINTS: usize = 2;
/// 手のひらが触れる点の数。手のひらは幅いっぱいに当たるので、点を並べて分布した接触に近づける
/// （2 点だけだと、点のあいだの短い弦が数 kHz で鳴り、強く当てると弦が止められて音程が上がる）
pub const PALM_POINTS: usize = 6;

/// 指や手のひらが弦に触れている（docs/DESIGN.md §7.7 のミュートの指）。
///
/// 触れている幅に `points` 点を等間隔に並べ（2 点なら両端）、抵抗（ダッシュポット）とばねを等分して置く。
/// 力 F = −R·ẏ(x) − K·y(x) を各モードへ φ_n(x)·F として返す（string.rs が陰的に解く）。
/// 触れた位置が節になるモードはあまり減衰しないので、位置次第でハーモニクスが混じる
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    /// 触れている中心の位置（駒から [m]）
    pub x: f32,
    /// 触れている幅 [m]
    pub width: f32,
    /// 抵抗の合計（弦の特性インピーダンス √(Tμ) の倍数）
    pub damping: f32,
    /// ばねの合計 [N/m]
    pub stiffness: f32,
    /// 触れている点の数（1 なら中心だけ）
    pub points: usize,
}

impl Touch {
    /// 左手で弦を押さえずに触れる。`fret` はその位置（フレット、小数でもよい）、`scale` はスケール長 [m]
    pub fn left_hand(scale: f32, fret: f32) -> Self {
        Self {
            x: scale * 2f32.powf(-fret.max(0.5) / 12.0),
            width: LEFT_MUTE_WIDTH,
            damping: LEFT_MUTE_DAMPING,
            stiffness: LEFT_MUTE_STIFFNESS,
            points: LEFT_MUTE_POINTS,
        }
    }

    /// 右手の手のひらを駒の近く（`x` [m]）に乗せる。`amount` は 0 … 1（Palm Mute）。
    /// 抵抗が弦の特性インピーダンスを超えると触れた点がほぼ節になって効きが頭打ちになるので、
    /// 押し付ける強さは amount の 2 乗にして、ノブの前半でも少しずつ効くようにする
    pub fn palm(amount: f32, x: f32) -> Option<Self> {
        let a = amount * amount;
        (amount > 1e-3).then_some(Self {
            x,
            width: PALM_WIDTH,
            damping: PALM_DAMPING * a,
            stiffness: PALM_STIFFNESS * a,
            points: PALM_POINTS,
        })
    }
}
