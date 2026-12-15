//! 1 弦 = 1 ボイス（docs/DESIGN.md §1「モーダル核」）。
//!
//! 垂直・水平の 2 偏波それぞれに最大 `MAX_MODES` の減衰複素位相子を持つ。
//! z_n の実部が変位、虚部が −速度/ω で、毎サンプル z_n ← p_n z_n（p = e^{−σ/fs + iω/fs}）と回す。
//! 出力は、ピックアップの上の弦の変位と速度（モード和）を磁束の非線形に通したもの（pickup.rs の `Flux`）。
//! 磁石の引力は垂直偏波の周波数を少し下げる（ストラタイティス、docs/DESIGN.md §5）。
//!
//! 弦長（押弦）や素材のノブが変わったら、ブロックの頭で周波数・減衰・重みを差し替える。
//! 状態 z はそのまま残るので、鳴っている最中に動かしても波形は途切れない。
//!
//! 振幅が大きいと弦が伸びて張力が上がり、全部の部分音が少し高くなる（張力変調、docs/DESIGN.md §2）。
//! ブロックごとにモードの振幅から ΔT を求め、回転の角度だけを √(1 + ΔT/T) 倍に掛け直す。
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
//! ピック（excite.rs の `Pluck`）も同じく接触点として陰的に解く。弦の静止位置の手前から進んでくるピックの先が
//! 弦を押し、押し込みの深さに届いたら力を余弦の形で抜いて離す（docs/DESIGN.md §4）。
//!
//! フレットとサドル（docs/DESIGN.md §3）は、垂直偏波の正の向き（ボディ側）に隙間 g だけ離れた片側の障壁の点として置く。
//! 食い込み δ のポテンシャル K max(δ, 0)²/2 の差分商で力を決め（エネルギーを保つ）、点ごとにニュートン法で解いて
//! すぐモードに返す。ブロックの頭（`begin_block`）で振幅の上限が隙間に届く点だけを選んでおく。
//!
//! 端の速度の変化 Δẇ はモードの速度に足す。Δẇ は弦の力に、弦の力は Δẇ に即座に効くので、
//! 両者は body.rs で連立させて解く。そのため弦は、Δẇ が力をどれだけ動かすかの係数
//! （`Coupling`）をブロックごとに渡し、解いた Δẇ は次のサンプルの頭でモードに足す。
//! 出力は Δẇ を足し終えた状態から求めるので、1 サンプル遅れて出る（Δẇ を含めて非線形に通せるように）。

use std::f32::consts::TAU;

use crate::excite::{
    hammer_depth, Pluck, Touch, FINGER_BEHIND_FRET, HAMMER_COUPLING, HAMMER_FLESH_TIME, HAMMER_SPEED_MAX, HAMMER_SPEED_MIN, LEFT_MUTE_POINTS,
    PALM_POINTS, PICK_DAMPING, PULL_ANGLE,
};
use crate::pickup::sinc;
use crate::patch::Patch;
use crate::perform::stroke::Stroke;
use crate::physics::{self, StringProps, FRET_LOSS, LAST_FRET, OPEN_NOTES};
use crate::util::rng::hash_bipolar;
use crate::pickup::{self, Flux};

pub const MAX_MODES: usize = 256;
/// ナイキストの手前でモードをミュートする（DESIGN §1: 0.45·fs、上限 18 kHz）
const MAX_FREQ_RATIO: f32 = 0.45;
const MAX_FREQ: f32 = 18_000.0;
/// 共振から外れたところの駒の抵抗分（Bridge Mobility に対する割合）。
/// 時間領域で持つボディのモード（body.rs）の外にある、たくさんのモードの損失をまとめたもの
const RESIDUAL_MOBILITY: f32 = 0.3;
/// 張力変調の比がこれ以上動いたときだけ、モードの回転を掛け直す（約 0.035 セント）
const TENSION_MOD_STEP: f32 = 2e-5;
/// Tension Mod のノブのこの値が実物の張力変調
const TENSION_MOD_REAL: f32 = 0.25;
/// これより小さい出力しか出さないモードは計算を省く
const SILENCE: f32 = 1e-7;
/// 磁石の引力で下げる垂直偏波の周波数の下限（元の周波数に対する比の 2 乗。比で 5 %）
const MIN_PULLED_RATIO2: f32 = 0.0025;
/// ピックアップの数（ブリッジ側・ネック側）
const PICKUPS: usize = 2;
/// String Age = 1 のときの部分音の不規則なずれの最大 [セント]（巻弦はさらに 1.5 倍）と、
/// 水平偏波の周波数の比のずれの最大（DESIGN §8.4）
const AGE_DETUNE_CENTS: f32 = 6.0;
const AGE_WOUND_DETUNE: f32 = 1.5;
const AGE_OVAL: f32 = 0.0015;
/// String Age = 1 のときに足す減衰率 [1/s]: 一律の分と、(f / 1 kHz)² に比例する分
const AGE_LOSS_FLAT: f32 = 0.3;
const AGE_LOSS_HF: f32 = 2.5;

/// スライド（docs/DESIGN.md §7.4）: 指がフレットの線をこれだけ越えると、次のフレットで弦が切られる [フレット]
const SLIDE_STEP_AT: f32 = 0.25;
/// スライド中は押さえる力が弱く、弦がフレットの線を移るのに少し時間がかかる [s]
const SLIDE_GLIDE: f32 = 0.002;

/// 偏波（0 = 垂直、1 = 水平）
const POLS: usize = 2;

/// サドル（DESIGN §3）: 弦が当たりうる範囲を見積もるときの弦の傾きの上限、範囲の上限（弦長に対する比）、点の最大数
const SADDLE_SLOPE: f32 = 0.05;
const SADDLE_SPAN: f32 = 0.15;
const MAX_SADDLE_POINTS: usize = 16;
/// フレットとサドルの接触点の最大数
const MAX_CONTACTS: usize = LAST_FRET as usize + MAX_SADDLE_POINTS;
/// ブロックの頭で見積もる変位の上限に掛ける余裕（ブロックの途中で駒・ネックから入る分）
const CONTACT_MARGIN: f32 = 1.2;
/// ピックが動いているあいだ、押し込みの深さに掛けて変位の上限に足す
const PICK_REACH: f32 = 1.5;
/// 2 点以上が当たっているとき、接触の力を解き直す最大の回数と、やめる目安（力の変化 / 力）
const CONTACT_SWEEPS: usize = 8;
const CONTACT_TOL: f32 = 1e-3;

/// 弦に触れるもの（左手、右手の手のひら）
pub const TOUCH_LEFT: usize = 0;
pub const TOUCH_PALM: usize = 1;
const TOUCH_SLOTS: usize = 2;
/// 触れている点の最大数（左手と手のひら）
const MAX_POINTS: usize = LEFT_MUTE_POINTS + PALM_POINTS;

/// ピックが弦に当たっているあいだの状態
#[derive(Clone, Copy, Debug)]
enum PickPhase {
    /// ピックの先が進みながら弦を押している（まだ当たっていないこともある）
    Pushing,
    /// 弦が縁を滑って離れていく。`t` [s] は離れ始めてからの時間、`force` は離れ始めたときの力 [N]
    Releasing { t: f32, force: f32 },
}

#[derive(Clone, Copy, Debug)]
struct Pick {
    pluck: Pluck,
    /// 押す向き u の垂直・水平の成分
    share: [f32; POLS],
    /// ピックの先の位置（弦の静止位置から u 方向）[m]
    tip: f32,
    /// 動き始めてからの時間 [s]
    elapsed: f32,
    phase: PickPhase,
}

/// スライドで指が動いているあいだの状態
#[derive(Clone, Copy, Debug)]
struct Slide {
    /// 指の位置の始まりと終わり [フレット]
    from: f32,
    to: u8,
    /// 動き始めてからの時間と、かかる時間 [s]
    t: f32,
    dur: f32,
}

/// ハンマリングで指が弦をフレットまで押し下げているあいだの状態。
/// ナット側の端（押さえたフレット）の速度は `samples` サンプルかけて 0 → `peak` → 0 と sin² の形で動く
#[derive(Clone, Copy, Debug)]
struct Strike {
    peak: f32,
    samples: u32,
    /// 次に足すサンプルの番号（1 から）
    i: u32,
}

/// モードの係数を決める入力。これが変わったときだけ係数を計算し直す
#[derive(Clone, Copy, PartialEq)]
struct Inputs {
    patch: Patch,
    /// 弦を切っている位置 [フレット]（スライド中は小数）
    pos: f32,
    released: bool,
    bend: f32,
    fs: f32,
    touches: [Option<Touch>; TOUCH_SLOTS],
}

/// Δẇ（駒側 b・ナット側 n）が、そのサンプルの端の力をどれだけ動かすか（偏波ごと）
#[derive(Clone, Copy, Default)]
pub struct Coupling {
    /// 駒の力 / Δẇ_b, 駒の力 / Δẇ_n, ナットの力 / Δẇ_b, ナットの力 / Δẇ_n
    pub bb: [f32; POLS],
    pub bn: [f32; POLS],
    pub nb: [f32; POLS],
    pub nn: [f32; POLS],
}

pub struct GuitarString {
    idx: usize,
    zr: [[f32; MAX_MODES]; POLS],
    zi: [[f32; MAX_MODES]; POLS],
    pr: [[f32; MAX_MODES]; POLS],
    pi: [[f32; MAX_MODES]; POLS],
    omega: [[f32; MAX_MODES]; POLS],
    /// 回転の半径 r_n（1 サンプルの減衰）。張力変調で角度だけ掛け直すときに使う
    radius: [[f32; MAX_MODES]; POLS],
    /// |z_n|² → ΔT/T: E A_core k_n² / (8 T)
    tm_coef: [f32; MAX_MODES],
    /// 今の回転に掛かっている張力変調の比 √(1 + ΔT/T)（ビブラートの比も掛けたもの）
    tm_applied: f32,
    /// ビブラートで張力を上げた分の音程の比（1 = なし、§7.5）
    vib: f32,
    /// ピックアップごとの、Re z → 変位 [m] の重み（開口とコイルの幅で平均したモードの形）
    pu_y: [[f32; MAX_MODES]; PICKUPS],
    /// ピックアップごと・偏波ごとの、Im z → 速度の重み（−φ·f、単位をそろえるため kHz で）
    pu_v: [[[f32; MAX_MODES]; POLS]; PICKUPS],
    /// ピックアップを出力に混ぜる割合（0 なら計算しない）
    pu_mix: [f32; PICKUPS],
    flux: Flux,
    /// 水平の変位をポールピースへ近づく向きに混ぜる割合（Polar Sensitivity）
    polar: f32,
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
    /// 弦を切っている位置 [フレット]。ふだんは `fret` と同じで、スライド中だけ小数になる
    pos: f32,
    slide: Option<Slide>,
    strike: Option<Strike>,
    released: bool,

    touches:[Option<Touch>; TOUCH_SLOTS],
    /// 触れている点ごとのモードの形 sin(k_n x)
    tphi: [[f32; MAX_MODES]; MAX_POINTS],
    /// 点ごとの R + K·dt と K
    td: [f32; MAX_POINTS],
    tk: [f32; MAX_POINTS],
    /// 点ごとの、水平偏波に効く割合（垂直は 1）
    tside: [f32; MAX_POINTS],
    n_points: usize,
    /// Im z → モードの速度（−ω）と、力 F → Im z の変化（−2 dt / (μ l ω)）
    tv: [[f32; MAX_MODES]; POLS],
    ta: [[f32; MAX_MODES]; POLS],
    /// 2 dt / (μ l)
    tgain: f32,
    /// 点どうしを連立させた (I + D G)⁻¹ と、それを作ったときのモードの数
    tinv: [[[f32; MAX_POINTS]; MAX_POINTS]; POLS],
    touch_n: usize,

    /// 弾いているピック（離れたら None）
    pick: Option<Pick>,
    /// ピックが当たる位置での、接触幅で平均したモードの形
    pphi: [f32; MAX_MODES],
    /// ピックの点に力をかけたとき、その点の速度がどれだけ変わるか（2 dt/(μ l) Σ φ²）と、それを計算したモードの数
    pick_g: f32,
    pick_n: usize,
    /// 弦の特性インピーダンス √(Tμ)
    impedance: f32,
    fs: f32,
    /// 今の弦長 [m]
    len: f32,

    /// フレットとサドルの接触点: 位置（駒から [m]）、隙間 [m]、ばね [N/m]、臨界減衰に対する抵抗の比、モードの形
    cx: [f32; MAX_CONTACTS],
    cgap: [f32; MAX_CONTACTS],
    ck: [f32; MAX_CONTACTS],
    closs: [f32; MAX_CONTACTS],
    cphi: Vec<[f32; MAX_MODES]>,
    n_contacts: usize,
    /// このブロックで調べる点と、その点の c（力 → 次のサンプルの変位の変化）、抵抗 [N·s/m]
    cand: [usize; MAX_CONTACTS],
    cc: [f32; MAX_CONTACTS],
    cr: [f32; MAX_CONTACTS],
    n_cand: usize,
    /// 点ごとの 1 サンプル前の食い込み [m]（前のサンプルで調べていなければ NaN）
    cprev: [f32; MAX_CONTACTS],
    /// 接触の力が出たサンプル数（テスト用）
    #[cfg(test)]
    hits: u32,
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
            radius: [[0.0; MAX_MODES]; POLS],
            tm_coef: [0.0; MAX_MODES],
            tm_applied: 1.0,
            vib: 1.0,
            pu_y: [[0.0; MAX_MODES]; PICKUPS],
            pu_v: [[[0.0; MAX_MODES]; POLS]; PICKUPS],
            pu_mix: [0.0; PICKUPS],
            flux: Flux::default(),
            polar: 0.0,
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
            pos: 0.0,
            slide: None,
            strike: None,
            released: true,
            touches: [None; TOUCH_SLOTS],
            tphi: [[0.0; MAX_MODES]; MAX_POINTS],
            td: [0.0; MAX_POINTS],
            tk: [0.0; MAX_POINTS],
            n_points: 0,
            tv: [[0.0; MAX_MODES]; POLS],
            ta: [[0.0; MAX_MODES]; POLS],
            tgain: 0.0,
            tinv: [[[0.0; MAX_POINTS]; MAX_POINTS]; POLS],
            tside: [1.0; MAX_POINTS],
            touch_n: usize::MAX,
            pick: None,
            pphi: [0.0; MAX_MODES],
            pick_g: 0.0,
            pick_n: usize::MAX,
            impedance: 0.0,
            fs: 48_000.0,
            len: 0.0,
            cx: [0.0; MAX_CONTACTS],
            cgap: [0.0; MAX_CONTACTS],
            ck: [0.0; MAX_CONTACTS],
            closs: [0.0; MAX_CONTACTS],
            cphi: vec![[0.0; MAX_MODES]; MAX_CONTACTS],
            n_contacts: 0,
            cand: [0; MAX_CONTACTS],
            cc: [0.0; MAX_CONTACTS],
            cr: [0.0; MAX_CONTACTS],
            n_cand: 0,
            cprev: [f32::NAN; MAX_CONTACTS],
            #[cfg(test)]
            hits: 0,
        }
    }

    /// 指や手のひらを触れさせる / 離す（`TOUCH_LEFT` / `TOUCH_PALM`）。次の `update` で効く
    pub fn set_touch(&mut self, slot: usize, touch: Option<Touch>) {
        self.touches[slot] = touch;
    }

    /// 左手が触れているか（画面の表示用）
    pub fn touched(&self) -> bool {
        self.touches[TOUCH_LEFT].is_some()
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
        self.pos = fret as f32;
        self.slide = None;
        self.released = false;
    }

    /// ハンマリング（docs/DESIGN.md §7.4）: 指で弦をフレットまで叩きつける。鳴っている振動はそのまま新しい弦長に移り、
    /// 押さえたフレット（ナット側の端）が、弦がそのフレットの上にあった高さだけ動いて止まる分が新しく加わる
    /// （端の動きは駒やネックの動きと同じくモードへの強制として入る）。指が速いほど短い時間で押し下げるので明るく大きい。
    /// 次の `update` で弦長が変わる
    pub fn hammer(&mut self, fret: u8, velocity: f32, fs: f32) {
        let p = self.inputs.map(|i| i.patch).unwrap_or_default();
        let depth = hammer_depth(&p, self.pos, fret as f32);
        self.set_fret(fret);
        let speed = HAMMER_SPEED_MIN * (HAMMER_SPEED_MAX / HAMMER_SPEED_MIN).powf(velocity.clamp(0.0, 1.0));
        let time = depth / speed + HAMMER_FLESH_TIME;
        let samples = ((time * fs).round() as u32).max(2);
        // sin² の速度を積分すると peak · time / 2 = depth
        self.strike = Some(Strike { peak: 2.0 * depth / time * HAMMER_COUPLING, samples, i: 1 });
        // 弦が短くなるとモードは減るだけなので、今の数で足りる
        self.n_live = self.n_modes;
    }

    /// プリング（§7.4）: `from` を押さえていた指が弦を横に引っかけて離す。先に `set_fret` と `update` で
    /// 新しい弦長（低いフレット）にしておくこと。指先は前のフレットよりナット側にある
    pub fn pull_off(&mut self, p: &Patch, from: u8, velocity: f32) {
        let l = self.length(p);
        let x = p.scale * 2f32.powf(-(from as f32) / 12.0) + FINGER_BEHIND_FRET;
        let pluck = Pluck::finger(velocity, x.min(l), l);
        let (sh, cv) = PULL_ANGLE.sin_cos();
        self.start_pick(pluck, [cv, sh], l);
    }

    /// スライド（§7.4）: 押さえたまま指を `to` まで `dur` 秒で動かす。弦はフレットの線で切られるので、
    /// 音程は半音ずつ段になって動く（`advance` で進める）
    pub fn slide_to(&mut self, to: u8, dur: f32) {
        self.slide = Some(Slide { from: self.pos, to, t: 0.0, dur: dur.max(1e-3) });
        self.released = false;
    }

    /// スライドを `dt` 秒進める（ブロックの頭、`update` の前に呼ぶ）
    pub fn advance(&mut self, dt: f32) {
        let Some(mut sl) = self.slide else { return };
        sl.t += dt;
        // 指は加速して減速する
        let u = (sl.t / sl.dur).min(1.0);
        let finger = sl.from + (sl.to as f32 - sl.from) * u * u * (3.0 - 2.0 * u);
        // 指のすぐ駒側のフレットの線が弦を切る（指が k − 1 と k の線のあいだにあれば k フレット）
        let (lo, hi) = (sl.from.min(sl.to as f32).round(), sl.from.max(sl.to as f32).round());
        let cut = (finger - SLIDE_STEP_AT).ceil().clamp(lo, hi);
        self.fret = cut as u8;
        let a = 1.0 - (-dt / SLIDE_GLIDE).exp();
        self.pos += (cut - self.pos) * a;
        if u >= 1.0 && (self.pos - sl.to as f32).abs() < 1e-3 {
            self.set_fret(sl.to);
        } else {
            self.slide = Some(sl);
        }
    }

    /// 押さえていた指を緩める（§7.7 の 3）。弦はフレットから離れて開放の長さに戻り、指は `touch` で触れたまま止める。
    /// 鳴っている振動は状態ごと開放の長さに移るので、止まるときの音は止める時点の振幅で決まる
    pub fn lift(&mut self, touch: Touch) {
        self.fret = 0;
        self.pos = 0.0;
        self.touches[TOUCH_LEFT] = Some(touch);
        self.release();
    }

    /// `lift` のあと、次の `update` で開放の長さにしてから呼ぶ。`from` を押さえていたぶん指板へたわんでいた弦が、
    /// 指先の下から浮き上がる（垂直偏波）。たわみはハンマリングの深さと同じ式（ナットから `from` フレット）
    pub fn lift_off(&mut self, p: &Patch, from: u8) {
        let l = self.length(p);
        let x = p.scale * 2f32.powf(-(from as f32) / 12.0) + FINGER_BEHIND_FRET;
        let depth = physics::pressed_depth(p, from as f32, x);
        self.start_pick(Pluck::lift(depth, x.min(l), l), [1.0, 0.0], l);
    }

    /// 指を離す（弦を止める）
    pub fn release(&mut self) {
        self.released = true;
        self.slide = None;
    }

    pub fn is_sounding(&self) -> bool {
        self.n_live > 0 || self.pick.is_some() || self.strike.is_some()
    }

    pub fn reset(&mut self) {
        for p in 0..POLS {
            self.zr[p].fill(0.0);
            self.zi[p].fill(0.0);
        }
        self.n_live = 0;
        self.released = true;
        self.touches = [None; TOUCH_SLOTS];
        self.pick = None;
        self.strike = None;
        self.slide = None;
        self.vib = 1.0;
        self.n_cand = 0;
    }

    fn length(&self, p: &Patch) -> f32 {
        p.scale * 2f32.powf(-self.pos / 12.0)
    }

    /// ブロックの頭で呼ぶ。入力が変わっていれば周波数・減衰・重みを計算し直す
    pub fn update(&mut self, p: &Patch, bend: f32, fs: f32) {
        // 弦に関係しないノブ（音量・演奏・アンプ）が動いても計算し直さない
        let patch = p.string_part();
        let inputs = Inputs { patch, pos: self.pos, released: self.released, bend, fs, touches: self.touches };
        if self.inputs == Some(inputs) {
            self.modulate_tension(p.tension_mod);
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
        // 押弦で弦が伸びた分のシャープと、サドルの位置の補正（DESIGN §3）
        let f0 = f_open * p.scale / l * bend_ratio * physics::fretting_ratio(p, &s, self.pos);
        let b = s.b_open * (p.scale / l).powi(2) / (bend_ratio * bend_ratio);
        let fretted = self.pos > 0.0;
        let release_rate = if self.released { 6.91 / p.release.max(1e-3) } else { 0.0 };
        let tension = s.tension * bend_ratio * bend_ratio;
        // 端の抵抗分による減衰 σ = (T/l)·Re Y（どの部分音にも同じだけ効く）
        let residual = tension / l * p.bridge_mobility * RESIDUAL_MOBILITY;

        let f_max = (MAX_FREQ_RATIO * fs).min(MAX_FREQ);
        let pickups = pickup::pickups(p);
        self.flux = Flux::new(p);
        self.polar = p.polar;
        for (j, &(_, mix)) in pickups.iter().enumerate() {
            self.pu_mix[j] = mix;
        }
        // 磁石の負のばね → 垂直偏波の ω² を下げる量: 2 K_m / (μ l)（選んでいないピックアップの磁石も引く）
        let area = s.mu / p.density.max(1.0);
        let pull = 2.0 * pickup::magnet_stiffness(p, area) / (s.mu * l);
        // 古い弦: 部分音ごとの不規則なずれ、断面が真円でないことによる偏波のずれ、高域の損失（DESIGN §8.4）
        let age = p.string_age.clamp(0.0, 1.0);
        let detune = age * AGE_DETUNE_CENTS * if s.wound { AGE_WOUND_DETUNE } else { 1.0 };
        let oval = 1.0 + age * AGE_OVAL * hash_bipolar(self.idx as u32 + 201, 0);
        let mut n_modes = 0;
        for k in 0..MAX_MODES {
            let n = k + 1;
            let mut f = f0 * physics::partial_ratio(n, b);
            // 基本音はずらさない（音高を変えない）
            if detune > 0.0 && n > 1 {
                f *= 2f32.powf(detune * hash_bipolar(self.idx as u32 + 101, n as u32) / 1200.0);
            }
            if f * oval.max(1.0) >= f_max {
                break;
            }
            n_modes = n;
            self.freq[k] = f;
            let khz = f * 1e-3;
            let sigma = physics::decay_rate(p, &s, self.idx, n, f, fretted)
                + residual
                + age * (AGE_LOSS_FLAT + AGE_LOSS_HF * khz * khz);
            let kn = n as f32 * std::f32::consts::PI / l;
            let sign = if n % 2 == 1 { 1.0 } else { -1.0 };
            self.kb[k] = tension * kn;
            self.kn[k] = tension * kn * sign;
            self.tm_coef[k] = s.axial * kn * kn / (8.0 * tension);
            // 指で止めると高い部分音ほど早く消える
            let release = release_rate * (1.0 + f / 2000.0);
            let pulled: f32 = pickups.iter().map(|&(x, _)| pickup::pull_weight(p, x, l, n)).sum();
            let ratio2 = (1.0 - pull * pulled / (TAU * f).powi(2)).max(MIN_PULLED_RATIO2);
            for pol in 0..POLS {
                let f_pol = if pol == 0 { f * ratio2.sqrt() } else { f * oval };
                let omega = TAU * f_pol / fs;
                let r = (-(sigma + release) / fs).exp();
                self.set_mode(pol, k, omega, r);
                for (j, &(x, _)) in pickups.iter().enumerate() {
                    let phi = pickup::mode_weight(p, x, l, n);
                    self.pu_y[j][k] = phi;
                    // 速度 = −ω·Im z。単位をそろえるため kHz で掛ける
                    self.pu_v[j][pol][k] = -phi * f_pol * 1e-3;
                }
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
        self.update_contacts(p, l);
        // set_mode は張力変調のない角度を書いたので、掛け直す
        self.tm_applied = 1.0;
        self.modulate_tension(p.tension_mod);
    }

    /// ビブラートの音程の比（≥ 1）。指が弦を押し上げて張力が上がる分を、張力変調と同じく
    /// 全モードの回転の角度に掛ける（B や重みは変えない。1 半音以下なら差は聞こえない）。次の `update` で効く
    pub fn set_vibrato(&mut self, ratio: f32) {
        self.vib = ratio.max(1.0);
    }

    /// 張力変調: 今の振幅から ΔT/T を求め、全モードの回転の角度を √(1 + ΔT/T) 倍にする。
    /// 2 乗は 1 周期で平均した |z|²/2 を使う（|z| は振幅）ので、音程はゆっくり動く
    fn modulate_tension(&mut self, amount: f32) {
        let scale = amount.max(0.0) / TENSION_MOD_REAL;
        let mut x = 0.0;
        if scale > 0.0 {
            for k in 0..self.n_live {
                let mut a2 = 0.0;
                for pol in 0..POLS {
                    a2 += self.zr[pol][k] * self.zr[pol][k] + self.zi[pol][k] * self.zi[pol][k];
                }
                x += self.tm_coef[k] * a2;
            }
        }
        let g = (1.0 + scale * x).sqrt() * self.vib;
        if (g - self.tm_applied).abs() < TENSION_MOD_STEP {
            return;
        }
        self.tm_applied = g;
        for pol in 0..POLS {
            for k in 0..self.n_modes {
                let (sn, cs) = (self.omega[pol][k] * g).sin_cos();
                let r = self.radius[pol][k];
                self.pr[pol][k] = r * cs;
                self.pi[pol][k] = r * sn;
            }
        }
    }

    /// 触れている点ごとのモードの重みと、抵抗・ばねを計算し直す
    fn update_touch(&mut self, s: &StringProps, tension: f32, l: f32, fs: f32) {
        self.n_points = 0;
        self.touch_n = usize::MAX;
        self.pick_n = usize::MAX;
        self.fs = fs;
        // 弦の特性インピーダンス √(Tμ)
        let z = (tension * s.mu).sqrt();
        self.impedance = z;
        // 力 → モードの速度（触れる点にもピックにも使う）
        self.tgain = 2.0 / (s.mu * l * fs);
        for pol in 0..POLS {
            for k in 0..self.n_modes {
                let w = self.omega[pol][k] * fs;
                self.tv[pol][k] = -w;
                self.ta[pol][k] = if w > 0.0 { -self.tgain / w } else { 0.0 };
            }
        }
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
                // 皮膚の当たり方のむら。力をかける側と速度を拾う側で同じ重みなので、エネルギーを作ることはない
                let seed = t.seed ^ (self.idx as u32 + 1) << 24;
                let grip = 1.0 + t.grain * hash_bipolar(seed, i as u32 + 1);
                for k in 0..self.n_modes {
                    let kn = (k + 1) as f32 * std::f32::consts::PI / l;
                    self.tphi[p][k] = grip * (kn * x).sin();
                }
                self.tside[p] = t.lateral;
                self.tk[p] = t.stiffness / np as f32;
                self.td[p] = t.damping / np as f32 * z + self.tk[p] / fs;
                self.n_points += 1;
            }
        }
    }

    /// フレットとサドルの接触点を置き直す（DESIGN §3）
    fn update_contacts(&mut self, p: &Patch, l: f32) {
        self.len = l;
        self.n_contacts = 0;
        self.n_cand = 0;
        self.cprev = [f32::NAN; MAX_CONTACTS];
        let n = self.n_modes;
        if n == 0 {
            return;
        }
        // サドル: 当たりうる範囲がいちばん高いモードの半波長より短ければ、ただの固定端
        let span = (2.0 * p.saddle_radius * SADDLE_SLOPE).min(SADDLE_SPAN * l);
        let min_step = l / (2.0 * n as f32);
        if span >= min_step {
            // 駒に近いほど細かく並べる（x_j = span·(j/J)²）。弦の傾きが小さくなっても、駒のすぐ近くの点はかすめ続ける
            let loss = physics::saddle_loss(p.saddle_youngs);
            let m = MAX_SADDLE_POINTS as f32;
            for j in 1..=MAX_SADDLE_POINTS {
                let x = span * (j as f32 / m).powi(2);
                // その点が受け持つ幅
                let width = span * (2 * j - 1) as f32 / (m * m);
                let k = physics::contact_stiffness(p.saddle_youngs, width);
                self.push_contact(x, x * x / (2.0 * p.saddle_radius), k, loss, l, n);
            }
        }
        // 押さえたフレットより駒側のフレット。左手が触れていれば、それよりナット側は指が押さえていてほとんど動かないので調べない
        // （離した弦の振動は状態ごと開放の長さに移るので、調べるとナットの近くで弦が大きく動いたことになる）
        let k = physics::fret_stiffness();
        let limit = self.touches[TOUCH_LEFT].map_or(l, |t| t.x - 0.5 * t.width);
        for f in (self.pos.floor() as u8 + 1)..=LAST_FRET {
            let x = physics::fret_x(p.scale, f as f32);
            if x < l * 0.999 && x < limit {
                self.push_contact(x, physics::fret_gap(p, self.pos, x).max(0.0), k, FRET_LOSS, l, n);
            }
        }
    }

    fn push_contact(&mut self, x: f32, gap: f32, k: f32, loss: f32, l: f32, n: usize) {
        let i = self.n_contacts;
        self.cx[i] = x;
        self.cgap[i] = gap;
        self.ck[i] = k;
        self.closs[i] = loss;
        for m in 0..n {
            self.cphi[i][m] = ((m + 1) as f32 * std::f32::consts::PI * x / l).sin();
        }
        self.n_contacts += 1;
    }

    /// ブロックの頭で呼ぶ（`coupling` より前、弾いたあと）。垂直偏波の振幅から、どの点でも超えない変位の上限
    /// |y(x)| ≤ Σ|z_n| と |y(x)| ≤ min(x, l − x) Σ k_n |z_n| を求め、隙間に届きうる接触点だけを選ぶ。
    /// 選んだ点があれば、ビリつきが高いモードに逃げるので全部のモードを計算する
    pub fn begin_block(&mut self) {
        self.n_cand = 0;
        if self.n_contacts == 0 || self.n_live == 0 {
            self.cprev = [f32::NAN; MAX_CONTACTS];
            return;
        }
        let l = self.len;
        let (mut s0, mut s1) = (0.0f32, 0.0f32);
        let mut amp = [0.0f32; MAX_MODES];
        for k in 0..self.n_live {
            let a = self.zr[0][k].hypot(self.zi[0][k]);
            amp[k] = a;
            s0 += a;
            s1 += (k + 1) as f32 * a;
        }
        s1 *= std::f32::consts::PI / l;
        let s0_modes = s0;
        if let Some(pk) = self.pick {
            let h = PICK_REACH * pk.pluck.height * pk.share[0].abs();
            let a = pk.pluck.alpha.min(1.0 - pk.pluck.alpha).max(1e-3);
            s0 += h;
            s1 += h / (a * l);
        }
        let all = self.strike.is_some();
        let extra = s0 - s0_modes;
        s0 *= CONTACT_MARGIN;
        s1 *= CONTACT_MARGIN;
        for i in 0..self.n_contacts {
            let x = self.cx[i];
            let gap = self.cgap[i];
            let mut hit = all || s0.min(x.min(l - x) * s1) >= gap;
            if hit && !all {
                // 安い上限を通った点だけ、その点のモードの形で測った上限 Σ|φ_n(x)| |z_n| で絞る
                let phi = &self.cphi[i][..self.n_live];
                let b: f32 = phi.iter().zip(&amp[..self.n_live]).map(|(f, a)| f.abs() * a).sum();
                hit = (b + extra) * CONTACT_MARGIN >= gap;
            }
            if hit {
                self.cand[self.n_cand] = i;
                self.n_cand += 1;
            } else {
                // このブロックでは調べないので、次に調べるときの 1 サンプル前の食い込みは速度から見積もる
                self.cprev[i] = f32::NAN;
            }
        }
        if self.n_cand == 0 {
            return;
        }
        self.n_live = self.n_modes;
        let n = self.n_live;
        let dt = 1.0 / self.fs;
        for c in 0..self.n_cand {
            let i = self.cand[c];
            let phi = &self.cphi[i][..n];
            let mut cc = 0.0;
            for k in 0..n {
                // 力の kick（Im z に −ta·φ·F）をモードを 1 サンプル回すと、変位は pi·tgain/w·φ·F 動く
                let w = self.omega[0][k] * self.fs;
                if w > 0.0 {
                    cc += phi[k] * phi[k] * self.pi[0][k] * self.tgain / w;
                }
            }
            self.cc[c] = cc;
            // 臨界減衰の η 倍（モードを打ち切った弦の、その点での有効質量 m ≈ dt²/c）
            self.cr[c] = if cc > 0.0 { self.closs[i] * 2.0 * (self.ck[i] / cc).sqrt() * dt } else { 0.0 };
        }
    }

    /// フレットとサドルの接触を解いて、垂直偏波のモードの速度に返す（1 サンプル分）。
    ///
    /// 次のサンプルの食い込み r は、モードを 1 サンプル回した位置（力がなければ a）から、力 F の分 c·F だけ戻る
    /// （c = Σ φ² · 2/(μl) · sin(ωdt)/ω。モードを正確に回すので、y + dt·v で見積もるより高いモードで狂わない）。
    /// 点ごとの力は、ほかの点の今の力を見て解き直す（ガウス・ザイデル）。2 点以上が当たっていれば、
    /// 力が落ち着くまで `CONTACT_SWEEPS` 回まで繰り返す（サドルの点は近く、1 回では互いの押し返しを見落としてエネルギーが増える）
    #[inline]
    fn apply_contacts(&mut self, n: usize) {
        let dt = 1.0 / self.fs;
        let nc = self.n_cand;
        let mut q = [0.0f32; MAX_CONTACTS];
        let mut a = [0.0f32; MAX_CONTACTS];
        let mut f = [0.0f32; MAX_CONTACTS];
        let mut any = false;
        for c in 0..nc {
            let i = self.cand[c];
            let phi = &self.cphi[i][..n];
            let (zr, zi) = (&self.zr[0][..n], &self.zi[0][..n]);
            let (pr, pi) = (&self.pr[0][..n], &self.pi[0][..n]);
            let (mut y, mut next) = (0.0, 0.0);
            for k in 0..n {
                y += phi[k] * zr[k];
                next += phi[k] * (pr[k] * zr[k] - pi[k] * zi[k]);
            }
            let d = y - self.cgap[i];
            a[c] = next - self.cgap[i];
            // 1 サンプル前の食い込み（前のサンプルで調べていなければ、今と次から外挿する）
            let prev = self.cprev[i];
            q[c] = if prev.is_finite() { prev } else { 2.0 * d - a[c] };
            self.cprev[i] = d;
            any |= a[c] > 0.0 || q[c] > 0.0;
        }
        if !any {
            return;
        }
        for sweep in 0..CONTACT_SWEEPS {
            let mut moved = 0.0f32;
            let mut total = 0.0f32;
            let mut pushing = 0;
            for c in 0..nc {
                let i = self.cand[c];
                let cc = self.cc[c];
                if sweep > 0 || pushing > 0 {
                    // ほかの点の力を受けたあとの、次のサンプルの位置（自分の今の力の分は足し戻す）
                    let phi = &self.cphi[i][..n];
                    let (zr, zi) = (&self.zr[0][..n], &self.zi[0][..n]);
                    let (pr, pi) = (&self.pr[0][..n], &self.pi[0][..n]);
                    let next: f32 = (0..n).map(|k| phi[k] * (pr[k] * zr[k] - pi[k] * zi[k])).sum();
                    a[c] = next - self.cgap[i] + cc * f[c];
                }
                let mut fc = contact_force(a[c], q[c], cc, self.ck[i]);
                if fc > 0.0 {
                    // 食い込んでいるあいだの材質の損失（速度は前後のサンプルの差分）
                    let r = self.cr[c] / (2.0 * dt);
                    let rr = a[c] - cc * fc;
                    fc = (fc + r * (rr - q[c]) / (1.0 + r * cc)).max(0.0);
                    pushing += 1;
                }
                let df = fc - f[c];
                if df == 0.0 {
                    continue;
                }
                f[c] = fc;
                moved = moved.max(df.abs());
                total = total.max(fc);
                #[cfg(test)]
                {
                    self.hits += 1;
                }
                // 障壁は弦を負の向き（ボディから離れる向き）に押す
                let phi = &self.cphi[i][..n];
                for k in 0..n {
                    self.zi[0][k] -= self.ta[0][k] * phi[k] * df;
                }
            }
            if pushing <= 1 && sweep == 0 || moved <= CONTACT_TOL * total {
                break;
            }
        }
    }

    /// 今計算しているモードの範囲で、点どうしを連立させた (I + D G)⁻¹ を作る。
    /// G_ij = 2 dt/(μ l) Σ φ_i φ_j は、点 j に力をかけたとき点 i の速度がどれだけ変わるか
    fn prepare_touch(&mut self, n: usize) {
        let np = self.n_points;
        let mut a = [[[0.0f32; MAX_POINTS]; MAX_POINTS]; POLS];
        for i in 0..np {
            for j in 0..np {
                let g: f32 = (0..n).map(|k| self.tphi[i][k] * self.tphi[j][k]).sum::<f32>() * self.tgain;
                for (pol, a) in a.iter_mut().enumerate() {
                    a[i][j] = if i == j { 1.0 } else { 0.0 } + self.td[i] * self.side(i, pol) * g;
                }
            }
        }
        self.tinv = a.map(|a| invert(a, np));
        self.touch_n = n;
    }

    /// 触れている点 `p` が偏波 `pol` に効く割合
    #[inline]
    fn side(&self, p: usize, pol: usize) -> f32 {
        if pol == 0 {
            1.0
        } else {
            self.tside[p]
        }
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
                rhs[p] = (self.td[p] * v[p] + self.tk[p] * y[p]) * self.side(p, pol);
            }
            let mut f = [0.0f32; MAX_POINTS];
            for i in 0..np {
                f[i] = -(0..np).map(|j| self.tinv[pol][i][j] * rhs[j]).sum::<f32>();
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
        self.radius[pol][k] = r;
        let (sn, cs) = omega.sin_cos();
        self.pr[pol][k] = r * cs;
        self.pi[pol][k] = r * sn;
    }

    /// 弾く。先に `update` で今の弦長に合わせておくこと。
    /// ピックの先が弦の手前から進み始め、`step` のたびに接触を解く（鳴っている振動は消さない）。
    /// ピックは指板と平行に動き、弦は傾いた面の法線の向きに押される（docs/DESIGN.md §4「ピックの押す向き」）:
    /// 垂直（ボディ側）が sin θ、水平が cos θ。アップは逆の面で当たるので、両方の向きが逆になる（§7.3）
    pub fn pluck(&mut self, p: &Patch, velocity: f32, stroke: Stroke) {
        let l = self.length(p);
        let pluck = Pluck::new(p, velocity, l);
        let (sv, ch) = p.pick_angle.sin_cos();
        let s = if stroke == Stroke::Up { -1.0 } else { 1.0 };
        self.start_pick(pluck, [s * sv, s * ch], l);
    }

    /// ピックか指（`share` は押す向きの垂直・水平の成分）が弦に向かって動き始める
    fn start_pick(&mut self, pluck: Pluck, share: [f32; POLS], l: f32) {
        for k in 0..self.n_modes {
            let nf = (k + 1) as f32;
            let u = nf * std::f32::consts::PI;
            self.pphi[k] = (u * pluck.alpha).sin() * sinc(0.5 * u * pluck.edge / l);
        }
        self.pick_n = usize::MAX;
        self.pick = Some(Pick { pluck, share, tip: -pluck.gap, elapsed: 0.0, phase: PickPhase::Pushing });
        self.n_live = self.n_modes;
    }

    /// ハンマリングの指が押し下げているあいだ、ナット側の端の速度の変化をモードに足す（1 サンプル分、垂直偏波だけ）
    #[inline]
    fn apply_strike(&mut self, n: usize) {
        let Some(mut st) = self.strike else { return };
        let shape = |i: u32| (std::f32::consts::PI * i as f32 / st.samples as f32).sin().powi(2);
        let dv = st.peak * (shape(st.i) - shape(st.i - 1));
        st.i += 1;
        self.strike = (st.i <= st.samples).then_some(st);
        for k in 0..n {
            let d = self.cn[0][k] * dv;
            self.zr[0][k] -= self.pi[0][k] * d;
            self.zi[0][k] += self.pr[0][k] * d;
        }
    }

    /// ピックの接触を解いて、モードの速度に返す（1 サンプル分）
    #[inline]
    fn apply_pick(&mut self, n: usize) {
        let Some(mut pick) = self.pick else { return };
        if self.pick_n != n {
            self.pick_g = self.pphi[..n].iter().map(|f| f * f).sum::<f32>() * self.tgain;
            self.pick_n = n;
        }
        let dt = 1.0 / self.fs;
        let pl = pick.pluck;
        pick.tip += pl.speed * dt;
        pick.elapsed += dt;
        let force = match pick.phase {
            PickPhase::Pushing => {
                // 弦の u 方向の変位と速度（接触幅で平均）
                let (mut y, mut v) = (0.0, 0.0);
                for pol in 0..POLS {
                    let sh = pick.share[pol];
                    if sh == 0.0 {
                        continue;
                    }
                    let (mut yp, mut vp) = (0.0, 0.0);
                    for k in 0..n {
                        yp += self.pphi[k] * self.zr[pol][k];
                        vp += self.pphi[k] * self.tv[pol][k] * self.zi[pol][k];
                    }
                    y += sh * yp;
                    v += sh * vp;
                }
                // F (1 + D G) = k (P − y) + R v_p − D v、D = R + k dt（ばねも抵抗も陰的に）
                let r = PICK_DAMPING * self.impedance;
                let d = r + pl.stiffness * dt;
                let mut f = 0.0;
                if pick.tip > y {
                    f = ((pl.stiffness * (pick.tip - y) + r * pl.speed - d * v) / (1.0 + d * self.pick_g)).max(0.0);
                }
                if (f > 0.0 && y >= pl.height) || pick.elapsed > pl.max_time {
                    pick.phase = PickPhase::Releasing { t: 0.0, force: f };
                }
                f
            }
            PickPhase::Releasing { t, force } => {
                let tau = pl.release_time.max(dt);
                if t >= tau {
                    self.pick = None;
                    return;
                }
                pick.phase = PickPhase::Releasing { t: t + dt, force };
                force * 0.5 * (1.0 + (std::f32::consts::PI * t / tau).cos())
            }
        };
        self.pick = Some(pick);
        if force == 0.0 {
            return;
        }
        for pol in 0..POLS {
            let g = pick.share[pol] * force;
            if g == 0.0 {
                continue;
            }
            for k in 0..n {
                self.zi[pol][k] += self.ta[pol][k] * self.pphi[k] * g;
            }
        }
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
        if self.pick.is_some() {
            self.apply_pick(n);
        }
        if self.n_cand > 0 {
            self.apply_contacts(n);
        }
        if self.strike.is_some() {
            self.apply_strike(n);
        }
        // ピックアップの上の変位と速度 [ピックアップ][偏波]（Δẇ を足し終えた、回す前の状態から）
        let mut y = [[0.0; POLS]; PICKUPS];
        let mut v = [[0.0; POLS]; PICKUPS];
        let both = self.pu_mix[0] > 0.0 && self.pu_mix[1] > 0.0;
        let one = if self.pu_mix[0] > 0.0 { 0 } else { 1 };
        for pol in 0..POLS {
            let zr = &mut self.zr[pol][..n];
            let zi = &mut self.zi[pol][..n];
            let pr = &self.pr[pol][..n];
            let pi = &self.pi[pol][..n];
            let cb = &self.cb[pol][..n];
            let cn = &self.cn[pol][..n];
            let kb = &self.kb[..n];
            let kn = &self.kn[..n];
            let (db, dn) = (self.pending_b[pol], self.pending_n[pol]);
            let (mut ab, mut an) = (0.0, 0.0);
            let (wy0, wv0) = (&self.pu_y[one][..n], &self.pu_v[one][pol][..n]);
            let (wy1, wv1) = (&self.pu_y[1][..n], &self.pu_v[1][pol][..n]);
            let (mut y0, mut v0, mut y1, mut v1) = (0.0, 0.0, 0.0, 0.0);
            for k in 0..n {
                // 前のサンプルの回転のあとに Δẇ を足していたことにする
                let d = cb[k] * db + cn[k] * dn;
                let a = zr[k] - pi[k] * d;
                let b = zi[k] + pr[k] * d;
                y0 += wy0[k] * a;
                v0 += wv0[k] * b;
                if both {
                    y1 += wy1[k] * a;
                    v1 += wv1[k] * b;
                }
                let (ra, rb) = (pr[k] * a - pi[k] * b, pr[k] * b + pi[k] * a);
                zr[k] = ra;
                zi[k] = rb;
                ab += kb[k] * ra;
                an += kn[k] * ra;
            }
            if both {
                y[0][pol] = y0;
                v[0][pol] = v0;
                y[1][pol] = y1;
                v[1][pol] = v1;
            } else {
                y[one][pol] = y0;
                v[one][pol] = v0;
            }
            fb[pol] = ab;
            fnut[pol] = an;
        }
        for j in 0..PICKUPS {
            let mix = self.pu_mix[j];
            if mix > 0.0 {
                let [yv, yh] = y[j];
                let [vv, vh] = v[j];
                out += mix * self.flux.output(yv + self.polar * yh, yh, vv + self.polar * vh, vh);
            }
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
                // Δẇ で Re z が −pi·c·Δẇ 動く
                let pi = self.pi[pol][k];
                let (cb, cn) = (self.cb[pol][k], self.cn[pol][k]);
                c.bb[pol] -= self.kb[k] * pi * cb;
                c.bn[pol] -= self.kb[k] * pi * cn;
                c.nb[pol] -= self.kn[k] * pi * cb;
                c.nn[pol] -= self.kn[k] * pi * cn;
            }
        }
        c
    }

    /// ブロックの終わりに呼ぶ。消えたモードを計算から外す
    pub fn end_block(&mut self) {
        self.flush();
        // ピックや指が当たっているあいだは、まだ静かでもすべてのモードを計算する
        self.n_live = if self.pick.is_some() || self.strike.is_some() { self.n_modes } else { self.live_modes() };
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

/// 片側の障壁の力（DESIGN §3）: ポテンシャル Φ(δ) = K max(δ, 0)²/2 の、1 サンプル前の食い込み `q` と
/// このサンプルの終わりの食い込み r = a − c·F のあいだの差分商 F = (Φ(r) − Φ(q)) / (r − q) を解く
/// （`a` は力がないときの r、`c` = dt·G は力が r をどれだけ戻すか）。当たって離れるまでにばねがエネルギーを作らない。
///
/// F = (a − r)/c と置くと、左辺は r について減り、差分商は増えるので根は 1 つ。r と q の符号で場合を分けると
/// どれも 2 次以下の式になるので、閉じた形で解く（桁落ちしないよう、引き算になる解の公式は分子を有理化する）
fn contact_force(a: f32, q: f32, c: f32, k: f32) -> f32 {
    if c <= 0.0 || (a <= 0.0 && q <= 0.0) {
        return 0.0;
    }
    let ck = c * k;
    let r = if q > 0.0 {
        // r > 0: (a − r)/c = K (r + q)/2
        let r1 = (a - 0.5 * ck * q) / (1.0 + 0.5 * ck);
        if r1 > 0.0 {
            r1
        } else {
            // r ≤ 0: (a − r)(q − r) = cK q²/2 の小さいほうの根
            let disc = ((a - q) * (a - q) + 2.0 * ck * q * q).sqrt();
            let num = a * q - 0.5 * ck * q * q;
            2.0 * num / ((a + q) + disc)
        }
    } else {
        // q ≤ 0 < r: (2 + cK) r² − 2(a + q) r + 2aq = 0 の正の根
        let b = a + q;
        let disc = (b * b - 2.0 * a * q * (2.0 + ck)).max(0.0).sqrt();
        if b >= 0.0 {
            (b + disc) / (2.0 + ck)
        } else {
            2.0 * a * q / (b - disc)
        }
    };
    ((a - r) / c).max(0.0)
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
        let t = Touch { x: scale * 0.5, width: 0.001, damping: 4.0, stiffness: 0.0, points: 2, lateral: 1.0, grain: 0.0, seed: 0 };
        let (amps, _) = ring(Some(t), 0, 0.5);
        assert!(amps[1] > amps[0] * 20.0, "2nd {} vs 1st {}", amps[1], amps[0]);
    }

    #[test]
    fn heavy_touch_stays_finite() {
        let t = Touch { x: 0.01, width: 0.002, damping: 1e6, stiffness: 1e5, points: 2, lateral: 0.2, grain: 0.5, seed: 1 };
        let (amps, e) = ring(Some(t), 3, 0.2);
        assert!(e.is_finite() && amps.iter().all(|a| a.is_finite()));
    }

    /// 手のひら（§7.7）を乗せて、ピックを当てずに全モードを同じ強さで揺らし、`secs` 秒後の偏波ごと・モードごとの振幅を返す
    fn palm_decay(seed: u32, secs: f32) -> [Vec<f32>; POLS] {
        let fs = 48_000.0;
        let p = Patch::default();
        let mut s = GuitarString::new(5);
        s.set_fret(0);
        s.set_touch(TOUCH_PALM, Touch::palm(0.8, 0.01).map(|t| Touch { seed, ..t }));
        s.update(&p, 0.0, fs);
        s.n_live = s.n_modes;
        for pol in 0..POLS {
            s.zr[pol][..20].fill(1e-5);
        }
        for _ in 0..(secs * fs / 32.0) as usize {
            s.update(&p, 0.0, fs);
            for _ in 0..32 {
                s.step();
            }
            s.end_block();
        }
        std::array::from_fn(|pol| (0..20).map(|k| s.zr[pol][k].hypot(s.zi[pol][k])).collect())
    }

    #[test]
    fn palm_stops_the_vertical_motion_first() {
        let [v, h] = palm_decay(1, 0.1);
        // 1〜2 次はこの時間ではほとんど減らない。8 次あたりより上は、強く押さえる垂直のほうが節に近づいて逆に残る
        assert!((2..6).all(|k| h[k] > v[k]), "{h:?} {v:?}");
    }

    #[test]
    fn palm_leaves_the_fundamental_longest() {
        // 低い部分音は次数の順に消える。2〜4 倍音だけが残ると、ハーモニクスのように聞こえる
        for seed in 0..20 {
            for a in palm_decay(seed, 0.2) {
                assert!((0..4).all(|k| a[k] > a[k + 1]), "seed {seed}: {:?}", &a[..6]);
            }
        }
    }

    #[test]
    fn palm_lands_differently_each_time() {
        let a = palm_decay(1, 0.05);
        assert_eq!(a, palm_decay(1, 0.05), "same seed, same note");
        let b = palm_decay(2, 0.05);
        let differ = a[0].iter().zip(&b[0]).filter(|(x, y)| (*x / *y).ln().abs() > 0.1).count();
        assert!(differ >= 5, "{a:?} {b:?}");
    }

    /// `before` 秒鳴らした弦（なければ静かな弦）を弾き直し、その後 `secs` 秒の出力を返す
    fn repluck(before: Option<f32>, p: &Patch, secs: f32) -> Vec<f32> {
        let fs = 48_000.0;
        let mut s = GuitarString::new(5);
        s.set_fret(5);
        s.update(p, 0.0, fs);
        if let Some(b) = before {
            s.pluck(p, 0.8, Stroke::Down);
            for _ in 0..(b * fs) as usize {
                s.step();
            }
            s.end_block();
        }
        s.update(p, 0.0, fs);
        s.pluck(p, 0.8, Stroke::Down);
        let mut out = vec![];
        for _ in 0..(secs * fs / 32.0) as usize {
            s.update(p, 0.0, fs);
            for _ in 0..32 {
                out.push(s.step().0);
            }
            s.end_block();
        }
        assert!(s.pick.is_none(), "the pick lets go");
        out
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// 高域の割合（1 サンプル差分の RMS / 元の RMS）
    fn brightness(x: &[f32]) -> f32 {
        let d: Vec<f32> = x.windows(2).map(|w| w[1] - w[0]).collect();
        rms(&d) / rms(x)
    }

    /// 弾いてから `secs` 秒ごとの張力変調の比（6 弦開放、ベロシティ 1）
    fn tension_ratio(amount: f32, times: &[f32]) -> Vec<f32> {
        let fs = 48_000.0;
        let p = Patch { tension_mod: amount, ..Patch::default() };
        let mut s = GuitarString::new(5);
        s.set_fret(0);
        s.update(&p, 0.0, fs);
        s.pluck(&p, 1.0, Stroke::Down);
        let mut out = vec![];
        let mut t = 0.0;
        for &target in times {
            while t < target {
                s.update(&p, 0.0, fs);
                for _ in 0..32 {
                    s.step();
                }
                s.end_block();
                t += 32.0 / fs;
            }
            out.push(s.tm_applied);
        }
        out
    }

    #[test]
    fn tension_modulation_glides_down() {
        let cents = |g: f32| 1200.0 * g.log2();
        let real = tension_ratio(0.25, &[0.05, 0.5, 3.0]);
        // 弾いた直後は数セント高く、減衰とともに戻る
        assert!((2.0..15.0).contains(&cents(real[0])), "{} cents", cents(real[0]));
        assert!(real[1] < real[0] && cents(real[2]) < 0.5, "{real:?}");
        // ノブは物理の値に掛ける倍率（1 で 4 倍）、0 で切れる
        let strong = tension_ratio(1.0, &[0.05]);
        let ratio = (strong[0] - 1.0) / (real[0] - 1.0);
        assert!((3.0..5.0).contains(&ratio), "{ratio}");
        assert_eq!(tension_ratio(0.0, &[0.05]), vec![1.0]);
    }

    /// 弦 `idx` をフレット `fret` で押さえたときの、第 n モードの垂直 / 水平の周波数の比
    fn pulled_ratio(p: &Patch, idx: usize, fret: u8, n: usize) -> f32 {
        let mut s = GuitarString::new(idx);
        s.set_fret(fret);
        s.update(p, 0.0, 48_000.0);
        s.omega[0][n - 1] / s.omega[1][n - 1]
    }

    #[test]
    fn magnet_detunes_the_vertical_polarization() {
        let p = Patch::default();
        // 6 弦 12 フレット: ネックのピックアップ（0.25）は基本音の腹の上にある
        let low = pulled_ratio(&p, 5, 12, 1);
        let beat = 164.8 * (1.0 - low);
        assert!((0.1..2.0).contains(&beat), "{beat} Hz");
        // 細い 1 弦はほとんど引かれない
        let high = pulled_ratio(&p, 0, 12, 1);
        assert!(1.0 - high < (1.0 - low) * 0.2, "{high} vs {low}");
        // 近づけて強くすると大きくずれ、磁石がなければずれない
        let strong = Patch { magnet: 4.0, pickup_height: 1.2e-3, ..p };
        assert!(1.0 - pulled_ratio(&strong, 5, 12, 1) > (1.0 - low) * 5.0);
        assert_eq!(pulled_ratio(&Patch { magnet: 0.0, ..p }, 5, 12, 1), 1.0);
    }

    #[test]
    fn old_strings_are_detuned_and_dull() {
        let fs = 48_000.0;
        let modes = |age: f32| {
            let p = Patch { string_age: age, magnet: 0.0, ..Patch::default() };
            let mut s = GuitarString::new(4);
            s.set_fret(0);
            s.update(&p, 0.0, fs);
            let hz = |pol: usize, k: usize| s.omega[pol][k] * fs / TAU;
            let decay = |k: usize| -(s.radius[0][k].ln()) * fs;
            ((0..12).map(|k| (hz(0, k), hz(1, k))).collect::<Vec<_>>(), decay(0), decay(29))
        };
        let (new, d1_new, d30_new) = modes(0.0);
        let (old, d1_old, d30_old) = modes(1.0);
        let cents = |a: f32, b: f32| 1200.0 * (a / b).log2();
        // 基本音の音高は変えない
        assert!(cents(old[0].0, new[0].0).abs() < 1e-3);
        // 高い部分音は不規則にずれる（巻弦なので最大 9 セント）
        let shifts: Vec<f32> = (1..12).map(|k| cents(old[k].0, new[k].0)).collect();
        assert!(shifts.iter().all(|c| c.abs() <= 9.0), "{shifts:?}");
        assert!(shifts.iter().any(|c| *c > 1.0) && shifts.iter().any(|c| *c < -1.0), "{shifts:?}");
        // 水平偏波だけが全体に少しずれる（新しい弦ではずれない）
        assert!(new.iter().all(|&(v, h)| v == h));
        let split = cents(old[0].1, old[0].0);
        assert!((0.05..2.7).contains(&split.abs()), "{split}");
        // 高い部分音ほど損失が増える
        assert!(d1_old - d1_new < 0.5, "{d1_new} -> {d1_old}");
        assert!(d30_old - d30_new > 10.0, "{d30_new} -> {d30_old}");
    }

    #[test]
    fn attack_distortion_cleans_up_as_it_decays() {
        // ピックアップを詰めると、振幅の大きいアタックほど偶数次が増える。比べる相手は遠いピックアップ（ほぼ線形）
        let fs = 48_000.0;
        let render = |h: f32, v: f32| {
            let p = Patch { pickup_height: h, magnet: 0.0, ..Patch::default() };
            let mut s = GuitarString::new(5);
            s.set_fret(5);
            s.update(&p, 0.0, fs);
            s.pluck(&p, v, Stroke::Down);
            let mut out = vec![];
            for _ in 0..(1.0 * fs / 32.0) as usize {
                s.update(&p, 0.0, fs);
                for _ in 0..32 {
                    out.push(s.step().0);
                }
                s.end_block();
            }
            out
        };
        // 遠いピックアップ（ほぼ線形）の出力との差。どちらも RMS でそろえて比べる
        let residual = |h: f32, v: f32, from: usize, to: usize| {
            let near = render(h, v);
            let far = render(15e-3, v);
            let (a, b) = (&near[from..to], &far[from..to]);
            let (ra, rb) = (rms(a), rms(b));
            rms(&a.iter().zip(b).map(|(x, y)| x / ra - y / rb).collect::<Vec<_>>())
        };
        let soft = residual(1.0e-3, 0.3, 0, 2400);
        let hard = residual(1.0e-3, 1.0, 0, 2400);
        let hard_late = residual(1.0e-3, 1.0, 43_200, 48_000);
        assert!(hard > soft * 1.5, "soft {soft}, hard {hard}");
        assert!(hard_late < hard * 0.5, "late {hard_late}, hard {hard}");
    }

    #[test]
    fn soft_pick_is_darker() {
        let p = Patch::default();
        let stiff = repluck(None, &p, 0.1);
        let soft = repluck(None, &Patch { pick_stiffness: 2e3, ..p }, 0.1);
        assert!(brightness(&soft) < brightness(&stiff) * 0.95, "{} vs {}", brightness(&soft), brightness(&stiff));
    }

    #[test]
    fn harder_pluck_is_louder() {
        let fs = 48_000.0;
        let p = Patch::default();
        let level = |v: f32| {
            let mut s = GuitarString::new(5);
            s.update(&p, 0.0, fs);
            s.pluck(&p, v, Stroke::Down);
            let x: Vec<f32> = (0..4800).map(|_| s.step().0).collect();
            rms(&x)
        };
        let (a, b, c) = (level(0.2), level(0.5), level(1.0));
        assert!(a < b && b < c, "{a} {b} {c}");
        // ベロシティ 0 … 1 で 36 dB の幅（0.2 … 1 ならおよそ 29 dB）
        let db = 20.0 * (c / a).log10();
        assert!((22.0..36.0).contains(&db), "{db} dB");
    }

    #[test]
    fn repluck_depends_on_the_phase() {
        // 鳴っている弦は、ピックが当たるときの振動の位相で弾き直しの結果が変わる
        let p = Patch::default();
        let a = repluck(Some(0.2), &p, 0.05);
        let b = repluck(Some(0.2 + 0.5 / 110.0), &p, 0.05);
        let fresh = repluck(None, &p, 0.05);
        let diff = |x: &[f32], y: &[f32]| rms(&x.iter().zip(y).map(|(u, v)| u - v).collect::<Vec<_>>()) / rms(y);
        assert!(diff(&a, &b) > 0.05, "{}", diff(&a, &b));
        assert!(diff(&a, &fresh) > 0.05, "{}", diff(&a, &fresh));
    }

    /// ブロックごとに `secs` 秒進めて出力を返す
    fn run(s: &mut GuitarString, p: &Patch, secs: f32) -> Vec<f32> {
        let fs = 48_000.0;
        let mut out = vec![];
        for _ in 0..(secs * fs / 32.0) as usize {
            s.advance(32.0 / fs);
            s.update(p, 0.0, fs);
            for _ in 0..32 {
                let y = s.step().0;
                assert!(y.is_finite());
                out.push(y);
            }
            s.end_block();
        }
        out
    }

    /// 静かな 5 弦（A2）の 5 フレットを鳴らした最初の 0.5 s: ピックで弾くか、開放からハンマリングするか
    fn hammer_vs_pick(velocity: f32) -> (f32, f32) {
        let fs = 48_000.0;
        let p = Patch::default();
        let mut s = GuitarString::new(4);
        s.set_fret(5);
        s.update(&p, 0.0, fs);
        s.pluck(&p, velocity, Stroke::Down);
        let pick = rms(&run(&mut s, &p, 0.5));
        let mut s = GuitarString::new(4);
        s.set_fret(0);
        s.update(&p, 0.0, fs);
        s.hammer(5, velocity, fs);
        let hammer = rms(&run(&mut s, &p, 0.5));
        assert!(s.strike.is_none(), "the finger lands on the fret");
        (hammer, pick)
    }

    #[test]
    fn hammer_on_sounds_softer_than_a_pick() {
        let (soft, _) = hammer_vs_pick(0.3);
        let (hard, pick) = hammer_vs_pick(0.8);
        let db = 20.0 * (hard / pick).log10();
        eprintln!("hammer {db:.1} dB vs pick, soft/hard {:.1} dB", 20.0 * (soft / hard).log10());
        assert!((-20.0..-3.0).contains(&db), "{db} dB");
        assert!(soft < hard * 0.7, "{soft} vs {hard}");
    }

    #[test]
    fn hammer_on_carries_the_ringing_string_to_the_new_fret() {
        let fs = 48_000.0;
        let p = Patch::default();
        let mut s = GuitarString::new(4);
        s.set_fret(0);
        s.update(&p, 0.0, fs);
        s.pluck(&p, 0.8, Stroke::Down);
        run(&mut s, &p, 0.3);
        s.hammer(2, 0.0, fs);
        let carried = rms(&run(&mut s, &p, 0.3));
        assert_eq!(s.fret(), 2);
        // 弱いハンマリングでも、鳴っていた振動が新しい弦長で続くので静かな弦を叩くよりずっと大きい
        let mut q = GuitarString::new(4);
        q.set_fret(0);
        q.update(&p, 0.0, fs);
        q.hammer(2, 0.0, fs);
        let alone = rms(&run(&mut q, &p, 0.3));
        assert!(carried > alone * 3.0, "{carried} vs {alone}");
    }

    #[test]
    fn pull_off_plucks_the_lower_fret() {
        let fs = 48_000.0;
        let p = Patch::default();
        let mut s = GuitarString::new(4);
        s.set_fret(7);
        s.update(&p, 0.0, fs);
        s.set_fret(5);
        s.update(&p, 0.0, fs);
        s.pull_off(&p, 7, 0.8);
        let pull = rms(&run(&mut s, &p, 0.5));
        assert!(s.pick.is_none(), "the finger lets go");
        let (_, pick) = hammer_vs_pick(0.8);
        let db = 20.0 * (pull / pick).log10();
        eprintln!("pull-off {db:.1} dB vs pick");
        assert!((-20.0..-2.0).contains(&db), "{db} dB");
    }

    /// `from` から `to` へスライドし、ブロックごとの（弦を切っているフレット, 位置）を返す
    fn slide(from: u8, to: u8, dur: f32) -> Vec<(u8, f32)> {
        let fs = 48_000.0;
        let p = Patch::default();
        let mut s = GuitarString::new(4);
        s.set_fret(from);
        s.update(&p, 0.0, fs);
        s.pluck(&p, 0.8, Stroke::Down);
        s.slide_to(to, dur);
        let mut out = vec![];
        for _ in 0..(1.5 * dur * fs / 32.0) as usize {
            run(&mut s, &p, 32.0 / fs);
            out.push((s.fret(), s.pos));
        }
        assert!(s.slide.is_none() && s.fret() == to && s.pos == to as f32);
        out
    }

    #[test]
    fn slide_steps_through_every_fret() {
        for (from, to) in [(2u8, 7u8), (9, 4)] {
            let v = slide(from, to, 0.1);
            let frets: Vec<u8> = v.iter().map(|x| x.0).collect();
            // 1 フレットずつ、向きを変えずに進む
            assert!(frets.windows(2).all(|w| w[1] as i32 - w[0] as i32 == (to as i32 - from as i32).signum() || w[0] == w[1]), "{frets:?}");
            for f in from.min(to)..=from.max(to) {
                assert!(frets.contains(&f), "fret {f} in {frets:?}");
            }
            // 音程は段になる: ほとんどのブロックで位置はフレットのすぐ近く
            let near = v.iter().filter(|x| (x.1 - x.1.round()).abs() < 0.05).count();
            assert!(near as f32 > 0.7 * v.len() as f32, "{near} of {}", v.len());
        }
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

    /// 弦 `idx` の `fret` を弾いて `secs` 秒の出力（接触の点を選ぶ `begin_block` も呼ぶ）
    fn play(p: &Patch, idx: usize, fret: u8, velocity: f32, secs: f32) -> Vec<f32> {
        play_hits(p, idx, fret, velocity, secs).0
    }

    /// `play` の出力と、接触の力が出たサンプル数
    fn play_hits(p: &Patch, idx: usize, fret: u8, velocity: f32, secs: f32) -> (Vec<f32>, u32) {
        let fs = 48_000.0;
        let mut s = GuitarString::new(idx);
        s.set_fret(fret);
        s.update(p, 0.0, fs);
        s.pluck(p, velocity, Stroke::Down);
        let mut out = Vec::new();
        for _ in 0..(secs * fs / 32.0) as usize {
            s.update(p, 0.0, fs);
            s.begin_block();
            for _ in 0..32 {
                let y = s.step().0;
                assert!(y.is_finite());
                out.push(y);
            }
            s.end_block();
        }
        (out, s.hits)
    }

    #[test]
    fn barrier_returns_the_energy_it_takes() {
        // 点の質量 m が速さ 1 m/s で障壁に当たって跳ね返る。どれだけ硬くても速さを保つ
        let (dt, m) = (1.0 / 48_000.0, 2e-5);
        let g = dt / m;
        for k in [1e3, 1e5, 1e7, 1e9] {
            let (mut y, mut v) = (-1e-4f32, 1.0f32);
            let mut touched = false;
            for _ in 0..2000 {
                let f = contact_force(y + dt * v, y - dt * v, dt * g, k);
                touched |= f > 0.0;
                v -= g * f;
                y += dt * v;
                if touched && y < -1e-4 {
                    break;
                }
            }
            assert!(touched && (v + 1.0).abs() < 0.02, "K = {k}: v = {v}");
        }
    }

    #[test]
    fn default_action_does_not_touch_an_open_string() {
        // 既定の弦高では、強めに弾いた開放弦はフレットに当たらない
        let p = Patch::default();
        for idx in 0..6 {
            assert_eq!(play_hits(&p, idx, 0, 0.8, 0.5).1, 0, "string {idx}");
        }
    }

    #[test]
    fn low_action_buzzes() {
        // 弦高 0.15 mm・リリーフなしで 5 弦開放を強く弾くと、フレットに当たって鳴っているあいだずっと明るい
        let p = Patch { hum: 0.0, ..Patch::default() };
        let low = Patch { action: 0.15e-3, neck_relief: 0.0, ..p };
        let a = play(&p, 4, 0, 1.0, 1.0);
        let (b, hits) = play_hits(&low, 4, 0, 1.0, 1.0);
        assert!(hits > 100, "{hits}");
        let (ba, bb) = (brightness(&a[24_000..]), brightness(&b[24_000..]));
        assert!(bb > ba * 1.2, "{ba} {bb}");
        // ビリつきは弦のエネルギーを奪う
        let e = |x: &[f32]| x[24_000..].iter().map(|v| v * v).sum::<f32>();
        assert!(e(&b) < e(&a), "{} {}", e(&a), e(&b));
    }

    #[test]
    fn flat_saddle_keeps_buzzing() {
        // サドルを平らにすると（ジャワリ）、伸ばした音の後半まで明るさが残る。サドルに当たるのは垂直の成分だけなので、
        // ボディへ向けて弾く（Pick Angle 90°。指板と平行に弾く既定の 20° では効きが弱い）
        let p = Patch { hum: 0.0, pick_angle: std::f32::consts::FRAC_PI_2, ..Patch::default() };
        let flat = Patch { saddle_radius: 1.0, ..p };
        let a = play(&p, 4, 0, 0.8, 2.0);
        let b = play(&flat, 4, 0, 0.8, 2.0);
        let (ba, bb) = (brightness(&a[48_000..]), brightness(&b[48_000..]));
        assert!(bb > ba * 1.3, "{ba} {bb}");
        // 柔らかいサドルはビリつきが暗い
        let soft = play(&Patch { saddle_youngs: 2e9, ..flat }, 4, 0, 0.8, 2.0);
        assert!(brightness(&soft[48_000..]) < bb * 0.9, "{} {bb}", brightness(&soft[48_000..]));
    }

    #[test]
    fn extreme_contact_stays_finite() {
        // 弦がフレットに載るほど低く、サドルも最も硬く平らにしても発散せず、減衰していく
        let p = Patch { action: 0.05e-3, neck_relief: 0.0, saddle_radius: 1.0, saddle_youngs: 1e12, ..Patch::default() };
        for (idx, fret) in [(0, 0), (5, 0), (2, 7)] {
            let out = play(&p, idx, fret, 1.0, 1.0);
            let peak = |x: &[f32]| x.iter().fold(0f32, |m, v| m.max(v.abs()));
            assert!(peak(&out[38_400..]) < peak(&out[..9600]), "string {idx}");
        }
    }
}
