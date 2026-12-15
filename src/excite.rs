//! ピック（docs/DESIGN.md §4）。ピックの先が弦を押し、弦がピックの縁を滑って離れる接触:
//!
//! ```text
//! ピックの先 P = v_p (t − t₀) − gap        （押す向き u = (cos θ, ±sin θ)、弾く位置 x_p）
//! F = k (P − y_u) + R (v_p − ẏ_u),  F ≥ 0   （y_u は接触幅で平均した弦の u 方向の変位）
//! y_u ≥ h になったら、そのときの力を τ かけて余弦の形で 0 にする（弦が縁を滑って離れる）
//! ```
//!
//! h はベロシティで決まる押し込みの深さ、τ はピックが柔らかいほど・弱く弾くほど長い。
//! 鳴っている弦を弾き直すと、ピックが当たるまでの位相と接触中のばね・抵抗で今の振動が止まる。
//! 接触は string.rs が `Touch` と同じく陰的に解く。

use crate::patch::Patch;
use crate::physics;

/// 既定のピック（0.7 mm ナイロン）の剛性 [N/m] と、そのときピックが離れるのにかかる時間 [s]
const REF_STIFFNESS: f32 = 2e4;
const REF_RELEASE_TIME: f32 = 0.12e-3;
/// いちばん強く弾いたときの押し込み [m]。離れるときに弦が持っている速度の分だけ、
/// 三角形を置くだけだった線形のピックより約 3 dB 大きくなるので、その分を下げてある（以前は 2 mm）
const MAX_DISPLACEMENT: f32 = 1.4e-3;
/// ベロシティ 0 と 1 の音量差 [dB]
const VELOCITY_RANGE_DB: f32 = 36.0;
/// ピックの先が当たってから深さに届くまでのおおよその時間 [s]（ベロシティ 0 … 1 で ×0.7 … ×1.3）。
/// 速さは深さ / この時間にする。速さを深さと無関係にすると、弱い音ほど離れるときの弦の速度の分が勝って
/// ベロシティによる音量の差が縮む
const PUSH_TIME: f32 = 1.0e-3;
/// ピックの先が動き始める位置（弦の静止位置の手前、深さに対する比）
const GAP_RATIO: f32 = 0.25;
/// 接触の抵抗（ピックと指、弦の特性インピーダンス √(Tμ) の倍数）
pub const PICK_DAMPING: f32 = 1.0;
/// これだけ押しても深さに届かなければ離す [s]
const MAX_CONTACT_TIME: f32 = 0.05;

#[derive(Clone, Copy, Debug)]
pub struct Pluck {
    /// 押し込みの深さ [m]。弦がここまで押されると縁を滑って離れる
    pub height: f32,
    /// 弾く位置 / 弦長
    pub alpha: f32,
    /// 接触幅 [m]
    pub edge: f32,
    /// ピックが離れるのにかかる時間 [s]
    pub release_time: f32,
    /// ピックの先の速さ [m/s]
    pub speed: f32,
    /// ピックの先が動き始める位置（弦の静止位置の手前）[m]
    pub gap: f32,
    /// ピックの剛性 [N/m]
    pub stiffness: f32,
    /// これだけ押しても深さに届かなければ離す [s]
    pub max_time: f32,
}

/// 弾く位置（駒から、弦長に対する比）。右手は動かないので、押弦して弦が短くなると相対的にはナット側を弾くことになる
pub fn pluck_alpha(p: &Patch, length: f32) -> f32 {
    (p.pluck_pos * p.scale / length).clamp(0.005, 0.5)
}

impl Pluck {
    pub fn new(p: &Patch, velocity: f32, length: f32) -> Self {
        let v = velocity.clamp(0.0, 1.0);
        let height = MAX_DISPLACEMENT * 10f32.powf((v - 1.0) * VELOCITY_RANGE_DB / 20.0);
        let alpha = pluck_alpha(p, length);
        let release_time =
            REF_RELEASE_TIME * (REF_STIFFNESS / p.pick_stiffness).sqrt() * (1.6 - 0.8 * v);
        let speed = height / (PUSH_TIME * (0.7 + 0.6 * v));
        let gap = GAP_RATIO * height;
        Self {
            height,
            alpha,
            edge: p.pick_edge,
            release_time,
            speed,
            gap,
            stiffness: p.pick_stiffness,
            max_time: MAX_CONTACT_TIME,
        }
    }
}

/// プリング（docs/DESIGN.md §7.4）: 離す指が弦を横に引っかけて弾く。
/// いちばん強いときに引っかける深さ [m] と、ベロシティ 0 … 1 の幅 [dB]（ピックより狭い）
/// （ピックが指板と平行に押すようにしたとき、指と同じ向きになってピックとの差が縮んだので 1.0 mm から下げた）
const PULL_DISPLACEMENT: f32 = 0.55e-3;
const PULL_RANGE_DB: f32 = 18.0;
/// 指先の肉のばね [N/m]、接触幅 [m]、離れるのにかかる時間 [s]、深さに届くまでの時間 [s]
const FINGER_STIFFNESS: f32 = 4e3;
const FINGER_WIDTH: f32 = 0.008;
const FINGER_RELEASE_TIME: f32 = 1.0e-3;
const FINGER_PUSH_TIME: f32 = 3.0e-3;
/// 指を緩めたとき、押し下げられていた弦がフレットから浮き上がりきるまでの時間 [s]、
/// 指先がたわみを受け持つまでの時間 [s]（§7.7 の 3）
const LIFT_RELEASE_TIME: f32 = 3.0e-3;
const LIFT_PUSH_TIME: f32 = 1.0e-3;
/// 浮き上がるたわみのうち、弦の振動に移る割合（残りは触れたままの指先の肉が吸う）。ハンマリングの `HAMMER_COUPLING` と同じく、
/// ピックが指板と平行に押すようにしたとき（主に垂直を拾うピックアップでピックが 8 dB 下がった）、ピックとの差をそろえるために入れた
const LIFT_COUPLING: f32 = 0.4;
/// 押さえていた指の先は、フレットよりナット側のこの位置にある [m]
pub const FINGER_BEHIND_FRET: f32 = 0.008;
/// プリングで指が弦を引く向き（垂直から測った角度 [rad]。指板と平行に近い）
pub const PULL_ANGLE: f32 = 1.2;

/// ハンマリング（§7.4）: 指の速さ [m/s]（ベロシティ 0 … 1 で対数に）。遅く押すと弦の周期より長くかかるので、ほとんど鳴らない
pub const HAMMER_SPEED_MIN: f32 = 0.05;
pub const HAMMER_SPEED_MAX: f32 = 3.0;
/// 端の動きのうち、弦の振動に移る割合（残りは指先の肉が吸う）。ハンマリングはピックより 6〜10 dB 弱いことに合わせた値。
/// ピックが指板と平行に押すようにし、Polar Sensitivity を 0.1 にしたとき（主に垂直を拾うピックアップでピックが 8 dB 下がった）、
/// 0.35 から下げてピックとの差をそろえた
pub const HAMMER_COUPLING: f32 = 0.15;
/// 指先の肉がつぶれるあいだの時間 [s]（押し下げる時間にこれが足される）
pub const HAMMER_FLESH_TIME: f32 = 1.0e-3;

/// ハンマリングで弦が押し下げられる深さ [m]: `from` フレット（開放ならナット）で切られた弦の、`to` フレットの上での高さ。
/// 弦高とネックのリリーフから決まる（DESIGN §3 の指板の形）
pub fn hammer_depth(p: &Patch, from: f32, to: f32) -> f32 {
    if to <= from {
        return 0.0;
    }
    physics::fret_gap(p, from, physics::fret_x(p.scale, to)).max(0.0)
}

impl Pluck {
    /// 指を緩める: フレットまで押し下げられていた弦（たわみ `depth` [m]）が、指先（駒から `x` [m]）の下から浮き上がる
    pub fn lift(depth: f32, x: f32, length: f32) -> Self {
        let depth = depth * LIFT_COUPLING;
        Self {
            height: depth,
            alpha: (x / length).clamp(0.005, 0.98),
            edge: FINGER_WIDTH,
            release_time: LIFT_RELEASE_TIME,
            speed: depth / LIFT_PUSH_TIME,
            gap: 0.0,
            stiffness: FINGER_STIFFNESS,
            // 指は離れていくので、弦がフレットに遮られて深さに届かなくても押し続けない
            max_time: 2.0 * LIFT_PUSH_TIME,
        }
    }

    /// プリング: 指先（駒から `x` [m]、長さ `length` の弦の上）が弦を引っかけて離す
    pub fn finger(velocity: f32, x: f32, length: f32) -> Self {
        let v = velocity.clamp(0.0, 1.0);
        let height = PULL_DISPLACEMENT * 10f32.powf((v - 1.0) * PULL_RANGE_DB / 20.0);
        Self {
            height,
            alpha: (x / length).clamp(0.005, 0.98),
            edge: FINGER_WIDTH,
            release_time: FINGER_RELEASE_TIME * (1.5 - 0.5 * v),
            speed: height / FINGER_PUSH_TIME,
            gap: GAP_RATIO * height,
            stiffness: FINGER_STIFFNESS,
            max_time: MAX_CONTACT_TIME,
        }
    }
}

/// 左手が弦に軽く触れて止める（ミュート弦、デッドノート）ときの抵抗の合計（弦の特性インピーダンス √(Tμ) の倍数）
const LEFT_MUTE_DAMPING: f32 = 8.0;
/// 左手の指の腹のばね [N/m]（押さえずに触れているだけなので弱い）
const LEFT_MUTE_STIFFNESS: f32 = 300.0;
/// 左手が触れる幅 [m]（2 本の指の腹が並んでいる）
const LEFT_MUTE_WIDTH: f32 = 0.016;
/// Palm Mute = 1 のときの手のひらの抵抗（√(Tμ) の倍数）とばね [N/m]
/// （Guitar-TECHS のパームミュートの部分音の T60 に、Palm Mute = 0.8 で合わせた値。tools/compare/palm.py）
const PALM_DAMPING: f32 = 12.0;
const PALM_STIFFNESS: f32 = 3000.0;
/// 水平（指板と平行）の抵抗とばねの割合。手のひらは上から押さえるので、横には皮膚がずれるだけで弱く効く
const PALM_LATERAL: f32 = 0.3;
/// 皮膚の当たり方のむら（触れている点ごとの強さの幅）
const PALM_GRAIN: f32 = 0.5;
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
    /// 水平（指板と平行）の抵抗とばねの、垂直に対する割合
    pub lateral: f32,
    /// 当たり方のむら: 触れている点ごとの強さを 1 ± grain の範囲で変える
    pub grain: f32,
    /// むらの乱数の種（1 音ごとに変える）
    pub seed: u32,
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
            lateral: 1.0,
            grain: 0.0,
            seed: 0,
        }
    }

    /// 押さえていた指を緩めて、弦から浮かせきらずに触れたまま止める（§7.7 の 3）。
    /// `amount` は Release Touch（1 でミュート弦の左手と同じ強さ）
    pub fn lifted(scale: f32, fret: f32, amount: f32) -> Self {
        let a = amount.max(0.0);
        Self { damping: LEFT_MUTE_DAMPING * a, stiffness: LEFT_MUTE_STIFFNESS * a, ..Self::left_hand(scale, fret) }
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
            lateral: PALM_LATERAL,
            grain: PALM_GRAIN,
            seed: 0,
        })
    }
}
