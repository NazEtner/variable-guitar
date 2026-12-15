//! 6 本の弦、運指、ストローク、ピックアップの回路をまとめて鳴らす。
//!
//! ノートオンはすぐには弦に割り当てず、次のブロックの頭でまとめて決める。
//! 同じタイムスタンプのノートはそこで一度に見えるので、3 音以上ならコードフォームの辞書を引ける（§7.2）。
//!
//! ミュート（§7.7）は弦に触れる指（excite.rs の `Touch`）で作る:
//! - ストロークの途中にある使わない弦は、左手が触れたまま弾かれる（ミュート弦）
//! - ベロシティが Dead Note Threshold 以下のノートは、押さえずに触れたまま弾く（デッドノート）
//! - Palm Mute（ノブか CC 20）で、手のひらを駒の近くに乗せる。低音を短く刻んでいれば Auto Palm Mute が少しずつ乗せる（§7.4）
//!
//! レガート（§7.4、Auto Legato）: 単音を押さえたまま次の単音が来て、同じ弦で届くなら、ピッキングせずに
//! ±4 半音以内はハンマリング / プリング、±12 半音以内（どちらも押弦）はスライドにする。
//! 未来は見ない: 前の音を離す前に次の音が来た（重なった）ことだけで決める。DAW で音を少し重ねればレガート、
//! 重ねなければ今までどおりピッキングになる
//!
//! ゴーストストローク（§7.7 の 2）: 腕の振り子は音のない拍でも振れ続けている。3 音以上の和音を弾いて離したあと、
//! 1 拍以内の振り子の格子に次の音が来なければ、Ghost Strokes の確率で、その和音の弦を左手で触れたまま弱く弾く（チャカ）。
//! 未来は見ないので、格子を過ぎてから決める（3 ms 遅れる）。ホストが止まっているときは出さない
//!
//! 先読み（§7.6、Humanize Lookahead）: 0 より大きければ MIDI のイベントを L だけ遅らせて処理し（遅延はホストに報告する）、
//! L 先までのイベントを見て、ストロークを拍より前に突っ込ませ、ばらけて届いた和音をまとめ、ゴーストストロークを待たずに決める。
//! 0 なら届いたイベントをすぐ処理する
//!
//! ビブラート（§7.5）: 押さえた弦の張力を上げ下げして、音程を上にだけ揺らす。長く伸ばした単音とダブルストップには
//! Auto Vibrato が遅れてかかり、Mod Wheel（CC 1）なら和音も含めてすぐかかる

use crate::amp::Amp;
use crate::body::Body;
use crate::excite::Touch;
use crate::fx::{chorus::Chorus, comp::Compressor, delay, delay::Delay, overdrive::Overdrive, reverb};
use crate::patch::Patch;
use crate::perform::chords::{self, ChordBook, Voice, MAX_NOTES};
use crate::perform::humanize::{self, Feel, Moment};
use crate::perform::palm::AutoPalm;
use crate::perform::stroke::{self, Pendulum, Stroke};
use crate::perform::vibrato::{VibSettings, VibString, Vibrato};
use crate::perform::{Fingering, BLOCKED, MAX_FRET};
use crate::physics::NUM_STRINGS;
use crate::pickup::{Hum, Rlc};
use crate::string::{GuitarString, TOUCH_LEFT, TOUCH_PALM};
use crate::util::filters::DcBlocker;
use crate::util::rng::hash_bipolar;
use std::collections::VecDeque;

/// 係数を計算し直す単位 [サンプル]（DESIGN §1: 32 サンプルごと）
pub const BLOCK: usize = 32;
/// ストロークが始まってからこれ以内に来たノートは、同じストロークに加える [s]
const CHORD_WINDOW: f32 = 0.004;
/// 出力の基準の大きさ（強く弾いて −10 dBFS 前後になるように。DI の 1.0 = 1 V）。
/// ピックが指板と平行に押すようにし、Polar Sensitivity の既定を 0.25 → 0.1 にしたとき、主に垂直を拾うピックアップの出力が
/// 約 8 dB 下がったので 500 から上げた（DESIGN §4）
const OUTPUT_SCALE: f32 = 1250.0;
/// コードフォームの辞書を引く音の数（§7.2）
const CHORD_MIN_NOTES: usize = 3;
/// Let Ring = 1 のとき、押さえている弦を奪うコスト [フレット相当]
const LET_RING_HELD: f32 = 10.0;
/// Let Ring = 1 のとき、離したがまだ鳴っている弦を避けるコストと、その減り方 [s]
const LET_RING_SOUNDING: f32 = 1.5;
const LET_RING_DECAY: f32 = 1.0;
/// アップでこの数以上の弦を弾くとき、低い弦をひとつ空振りする（同じ音名がほかの弦にあれば）
const UP_SKIP_FROM: usize = 5;
/// これより強いアップは振り切るので空振りしない
const UP_SKIP_MAX_VELOCITY: f32 = 0.85;
/// ストロークの途中のミュート弦は、和音の平均のベロシティのこの倍で当たる（Mute Amount = 1）
const MUTED_STRING_VELOCITY: f32 = 0.7;
/// デッドノートのベロシティ: 閾値ちょうどでこの値、0 でその 0.7 倍（Mute Amount = 1）。
/// 打ち込みでは弱く置いてあっても、実際には普通の強さでピックが当たる
const DEAD_NOTE_VELOCITY: f32 = 0.7;
/// ゴーストストロークは直前の和音の平均のベロシティのこの倍で当たる（Mute Amount = 1）。
/// 左手で触れているので、この強さでも最初の 60 ms の RMS は和音より約 18 dB 小さい
const GHOST_VELOCITY: f32 = 0.9;
/// これ以上の弦を弾いたストロークのあとだけ、ゴーストストロークを入れる
const GHOST_MIN_STRINGS: usize = 3;
/// 和音からこの拍数までの格子にだけ入れる（パターンの途中の抜けた拍）
const GHOST_SPAN: f64 = 1.0;
/// 格子を過ぎてからこれだけ待って、音が来なければ入れる [s]
const GHOST_GRACE: f32 = 0.003;
/// 格子からこれより遅れていたら（再生位置が跳んだなど）入れない [拍]
const GHOST_LATE: f64 = 0.1;
/// アップのゴーストストロークが当たる弦の数（高い弦から）
const GHOST_UP_STRINGS: usize = 4;
/// Strum Sloppiness = 1・ベロシティ 0.6 で、範囲の外の弦に引っかかる確率（入り口の側）。確率は Sloppiness × これ × (0.4 + ベロシティ)
const CATCH_CHANCE: f32 = 0.5;
const CATCH_VELOCITY_OFFSET: f32 = 0.4;
/// ストロークの抜ける側（振り切る側）は引っかかりにくい
const CATCH_EXIT: f32 = 0.7;
/// 引っかかった弦は和音の平均のベロシティのこの倍で当たる（かするだけ。Mute Amount = 1）
const CATCH_VELOCITY: f32 = 0.5;
/// コードを替えるときに指が着くまでの時間（Strum Sloppiness = 1）: 基本 [s] + 手の移動 1 フレットあたり [s]、上限 [s]
const TRAVEL_BASE: f32 = 0.06;
const TRAVEL_PER_FRET: f32 = 0.02;
const TRAVEL_MAX: f32 = 0.2;
/// 指が着く時間の弦ごとのばらつき（Humanize = 1、±割合）
const TRAVEL_JITTER: f32 = 0.2;
/// 指が着くこの時間前から、指が弦に触れている [s]
const LAND_TOUCH: f32 = 0.015;
/// 着いた指がフレットに押し付ける速さ（ハンマリングのベロシティ）
const LAND_VELOCITY: f32 = 0.4;
/// Auto Palm Mute で刻みとみなすストローク: 最低弦がこの弦（0 = 1 弦）以下の番号で、弾く弦の範囲がこの本数以内
/// （6〜4 弦が最低弦の単音・パワーコード）
const CHUG_LOWEST_STRING: usize = 3;
const CHUG_MAX_SPAN: usize = 3;
/// 先読みの上限 [s]（§7.6）
pub const MAX_LOOKAHEAD: f32 = 0.03;
/// 先読みの待ち行列に溜められるイベントの数（これを超えたら捨てる。オーディオのスレッドで確保し直さない）
const MIDI_QUEUE: usize = 1024;
/// ストロークの最初のノートオンからこれ以内（先読みの長さまで）に続けて来るノートオンを、ひとつの和音にまとめる [s]
const GATHER_MAX: f32 = 0.03;
/// Palm Mute の CC 番号
pub const PALM_MUTE_CC: u8 = 20;
/// ビブラートの深さを送る CC（Mod Wheel）
pub const MOD_WHEEL_CC: u8 = 1;
/// これ以内の音程はハンマリング / プリング、これ以内はスライドにする [半音]
const LEGATO_SEMITONES: i32 = 4;
const SLIDE_SEMITONES: i32 = 12;
/// Let Ring がこれ以上なら、重なったノートは鳴らしたままにしたいとみなしてレガートにしない
const LEGATO_MAX_LET_RING: f32 = 0.7;
/// スライドの時間を決める基準の距離 [フレット]（Slide Time はこの距離にかかる時間）
const SLIDE_REF_FRETS: f32 = 5.0;

/// 弦の鳴らし方（§7.4）
#[derive(Clone, Copy, Debug, PartialEq)]
enum Articulation {
    /// ピックで弾く
    Pick,
    /// ハンマリング（高いフレットを叩く）
    Hammer,
    /// プリング（指を離して弦を引っかける）
    Pull,
    /// 押さえたまま指を動かす
    Slide,
}

#[derive(Clone, Copy)]
struct Pending {
    velocity: f32,
    fret: u8,
    stroke: Stroke,
    /// 弾く時刻 [サンプル]
    at: u64,
    /// 押さえずに左手を触れたまま弾く（ミュート弦・デッドノート）。値は触れる位置 [フレット]
    mute: Option<f32>,
    /// 手の具合（ピックの位置・角度・押弦の圧力。力はベロシティに掛けてある、§7.5）
    feel: Feel,
    art: Articulation,
    /// コードを替えたばかりで、弾く時刻にはまだ指が着いていない（§7.7 の 4）。値は指が着く時刻 [サンプル]
    land: Option<u64>,
}

/// 開放のまま弾かれた弦に、あとから着く指（§7.7 の 4）
#[derive(Clone, Copy, Debug)]
struct Landing {
    fret: u8,
    /// 指が着く時刻 [サンプル]
    at: u64,
    /// 着いてから上乗せする押弦の圧力 [半音]
    press: f32,
}

/// 弦を押さえている MIDI ノート
#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    /// 鳴らしている音（オクターブを動かしたときは MIDI ノートと違う）
    note: u8,
    /// この弦を止める MIDI ノート
    owner: u8,
}

/// まだ弦に割り当てていないノートオン
#[derive(Clone, Copy)]
struct Incoming {
    note: u8,
    velocity: f32,
    /// 弦の指定（0 = 1 弦）
    string: Option<usize>,
    /// MIDI チャンネル（0 = ch 1）。String Select が Channel のとき弦の指定になる
    channel: Option<u8>,
}

/// 先読み（§7.6）の待ち行列に入れる MIDI のイベント
#[derive(Clone, Copy)]
enum Midi {
    On(Incoming),
    Off(u8),
    Palm(f32),
    Wheel(f32),
    Bend(f32),
}

#[derive(Clone, Copy)]
struct Queued {
    /// 処理する時刻 [サンプル]（届いた時刻 + 先読み）
    due: u64,
    ev: Midi,
}

/// 直前の和音のストローク（ゴーストストロークの元、§7.7 の 2）
#[derive(Clone, Copy, Debug)]
struct LastChord {
    /// 弾いた拍の位置
    beat: f64,
    /// 弾いた弦の範囲（low は番号の大きい低い弦）
    low: usize,
    high: usize,
    /// 平均のベロシティ
    velocity: f32,
    /// 次に見る格子の拍の位置
    next_slot: f64,
}

/// 今のストローク
#[derive(Clone, Copy)]
struct StrokeState {
    start: u64,
    dir: Stroke,
    /// 隣の弦までの遅れ [サンプル]
    step: f32,
    /// このストロークで弾く弦
    strings: [bool; NUM_STRINGS],
    /// 揺らぎの種にする位置（§7.5）
    moment: Moment,
}

/// 画面に見せる弦の様子（§15）
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StringView {
    /// 押さえているフレット（0 = 開放）。触れているだけの弦は、触れている位置に近いフレット
    pub fret: u8,
    /// ノートが鳴らしている（ノートオフが来ていない）
    pub held: bool,
    /// 左手が触れて止めている（ミュート弦・デッドノート・離した弦）
    pub touched: bool,
    /// 出力の大きさ（DI、減衰付きのピーク）
    pub level: f32,
}

/// 画面に見せるエンジンの様子（§15）。`Engine::view` が作る写し
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EngineView {
    pub strings: [StringView; NUM_STRINGS],
    /// 乗せている手のひら（0 … 1）
    pub palm: f32,
    /// 人差し指のフレット
    pub hand: f32,
    /// 最後に音程を付けて弾いた（弦, フレット）
    pub last: (usize, u8),
}

/// 画面に見せる弦の大きさの減り方 [s]
const VIEW_DECAY: f32 = 0.05;

pub struct Engine {
    fs: f32,
    /// 1 本 40 KB を超えるのでヒープに置く（値のまま持つと、ホストのメインスレッドのスタックがあふれる）
    strings: Box<[GuitarString; NUM_STRINGS]>,
    /// 弦ごとに今押さえているノート（離したら None）
    held: [Option<Held>; NUM_STRINGS],
    /// まだ弾いていない（ストロークの途中の）ノート
    pending: [Option<Pending>; NUM_STRINGS],
    incoming: [Option<Incoming>; MAX_NOTES],
    /// 先読みの待ち行列（§7.6。先読み 0 で空なら通さない）
    midi: VecDeque<Queued>,
    /// 今溜まっているノートオンの期限（ストロークの楽譜の上の時刻。先読みがなければ None で、今の時刻）
    stroke_at: Option<u64>,
    fingering: Fingering,
    book: ChordBook,
    /// 直前の和音で使ったフォームの型
    last_template: Option<u16>,
    pendulum: Pendulum,
    stroke: Option<StrokeState>,
    last_chord: Option<LastChord>,
    /// 弦ごとに最後に弾いた時刻 [サンプル]
    last_pluck: [Option<u64>; NUM_STRINGS],
    clock: u64,
    /// ホストの拍の位置と、そのときの時刻（止まっていれば None）
    transport: Option<(f64, u64)>,
    /// ピッチベンド（−1 … 1）
    bend: f32,
    /// CC で受け取った Palm Mute（0 … 1）
    palm_cc: f32,
    /// 低音の刻みで自動で乗せる手のひら（§7.4）
    auto_palm: AutoPalm,
    /// CC 20 を受け取った（手のひらを明示しているので、自動では乗せない）
    palm_manual: bool,
    /// 弦ごとの押弦の圧力による音程の上がり [半音]（§7.5）
    press: [f32; NUM_STRINGS],
    /// 手のひらの当たり方のむらの種（§7.7）
    skin: [u32; NUM_STRINGS],
    /// 開放のまま弾かれて、これから指が着く弦（§7.7 の 4）
    landing: [Option<Landing>; NUM_STRINGS],
    /// 直前の 2 本以上のストロークで押さえたフレット（コードを替えるときに、どの指が動くかを決める）
    last_shape: Option<[Option<u8>; NUM_STRINGS]>,
    /// 押さえていた弦をすべて離した時刻（次のストロークで忘れる）
    released_at: Option<u64>,
    /// 指を緩めたばかりで、次のブロックの頭で浮き上がらせる弦（値は押さえていたフレット、§7.7 の 3）
    lifting: [Option<u8>; NUM_STRINGS],
    /// CC 1 で受け取ったビブラートの深さ（0 … 1）
    mod_wheel: f32,
    vibrato: Vibrato,
    /// 画面に見せるための記録（音には影響しない）: 弦ごとの大きさ、手のひら、最後に弾いた弦とフレット
    levels: [f32; NUM_STRINGS],
    palm_now: f32,
    last_played: (usize, u8),
    body: Body,
    rlc: Rlc,
    hum: Hum,
    dc: DcBlocker,
    amp: Amp,
    comp: Compressor,
    od: Overdrive,
    chorus: Chorus,
    delay: Delay,
    reverb: reverb::Reverb,
    /// ホストのテンポ [BPM]（ディレイの音価とストロークの速さに使う）
    tempo: f32,
    right: [f32; BLOCK],
    /// 直前の render で受け取ったパラメータ
    patch: Patch,
    buf: [f32; BLOCK],
}

/// 1 本ずつヒープに作る（配列のままスタックに積まない）
fn new_strings() -> Box<[GuitarString; NUM_STRINGS]> {
    let strings: Vec<GuitarString> = (0..NUM_STRINGS).map(GuitarString::new).collect();
    strings.into_boxed_slice().try_into().unwrap_or_else(|_| unreachable!("the length is NUM_STRINGS"))
}

impl Engine {
    pub fn new(fs: f32) -> Self {
        let mut dc = DcBlocker::default();
        dc.set_cutoff(10.0, fs);
        Self {
            fs,
            strings: new_strings(),
            held: [None; NUM_STRINGS],
            pending: [None; NUM_STRINGS],
            incoming: [None; MAX_NOTES],
            midi: VecDeque::with_capacity(MIDI_QUEUE),
            stroke_at: None,
            fingering: Fingering::default(),
            book: ChordBook::new(),
            last_template: None,
            pendulum: Pendulum::default(),
            stroke: None,
            last_chord: None,
            last_pluck: [None; NUM_STRINGS],
            clock: 0,
            transport: None,
            bend: 0.0,
            palm_cc: 0.0,
            auto_palm: AutoPalm::default(),
            palm_manual: false,
            press: [0.0; NUM_STRINGS],
            skin: [0; NUM_STRINGS],
            lifting: [None; NUM_STRINGS],
            landing: [None; NUM_STRINGS],
            last_shape: None,
            released_at: None,
            mod_wheel: 0.0,
            vibrato: Vibrato::default(),
            levels: [0.0; NUM_STRINGS],
            palm_now: 0.0,
            last_played: (NUM_STRINGS - 1, 0),
            body: Body::new(),
            rlc: Rlc::default(),
            hum: Hum::default(),
            dc,
            amp: Amp::new(fs),
            comp: Compressor::default(),
            od: Overdrive::default(),
            chorus: Chorus::new(fs),
            delay: Delay::new(fs),
            reverb: reverb::Reverb::new(fs),
            tempo: 120.0,
            right: [0.0; BLOCK],
            patch: Patch::default(),
            buf: [0.0; BLOCK],
        }
    }

    pub fn note_on(&mut self, note: u8, velocity: f32) {
        self.submit(Midi::On(Incoming { note, velocity, string: None, channel: None }));
    }

    /// 弦を指定して弾く（0 = 1 弦。None なら運指で決める）。その弦で出せない音なら鳴らさない
    pub fn note_on_string(&mut self, note: u8, velocity: f32, string: Option<usize>) {
        self.submit(Midi::On(Incoming { note, velocity, string, channel: None }));
    }

    /// MIDI チャンネル付きのノートオン（0 = ch 1）。String Select が Channel なら ch 1〜6 が 1〜6 弦
    pub fn note_on_channel(&mut self, note: u8, velocity: f32, channel: u8) {
        self.submit(Midi::On(Incoming { note, velocity, string: None, channel: Some(channel) }));
    }

    pub fn note_off(&mut self, note: u8) {
        self.submit(Midi::Off(note));
    }

    /// CC 20 の Palm Mute（0 … 1）。ノブの値と大きいほうが効く。
    /// 一度受け取ったら、リセットまで Auto Palm Mute は乗せない（手のひらを明示している）
    pub fn set_palm_mute(&mut self, value: f32) {
        self.submit(Midi::Palm(value));
    }

    /// CC 1 の Mod Wheel（0 … 1）。押さえている弦すべてにビブラートをかける
    pub fn set_mod_wheel(&mut self, value: f32) {
        self.submit(Midi::Wheel(value));
    }

    /// −1 … 1（ベンドの幅は Patch::bend_range）
    pub fn set_pitch_bend(&mut self, value: f32) {
        self.submit(Midi::Bend(value));
    }

    /// 先読みの長さ [s]（直前の render で受け取った値）
    fn lookahead(&self) -> f32 {
        self.patch.lookahead.clamp(0.0, MAX_LOOKAHEAD)
    }

    /// 先読みの長さ [サンプル]。プラグインはこれをアンプの遅延に足してホストに報告する
    pub fn lookahead_samples(lookahead: f32, fs: f32) -> u64 {
        (lookahead.clamp(0.0, MAX_LOOKAHEAD) * fs).round() as u64
    }

    /// イベントを受け取る。先読みがなく待ち行列も空ならすぐ処理し、そうでなければ届いた時刻 + 先読みを期限にして並べる
    fn submit(&mut self, ev: Midi) {
        let l = Self::lookahead_samples(self.lookahead(), self.fs);
        if l == 0 && self.midi.is_empty() {
            self.apply(ev);
        } else if self.midi.len() < MIDI_QUEUE {
            self.midi.push_back(Queued { due: self.clock + l, ev });
        }
    }

    fn apply(&mut self, ev: Midi) {
        match ev {
            Midi::On(i) => self.add_incoming(i),
            Midi::Off(note) => self.release_note(note),
            Midi::Palm(v) => {
                self.palm_cc = v.clamp(0.0, 1.0);
                self.palm_manual = true;
            }
            Midi::Wheel(v) => self.mod_wheel = v.clamp(0.0, 1.0),
            Midi::Bend(v) => self.bend = v.clamp(-1.0, 1.0),
        }
    }

    /// 期限の来たイベントを処理する（ブロックの頭で呼ぶ、§7.6）。
    /// 次のノートオンが揺らぎで拍より前に突っ込むなら、そのノートの期限までのイベントをまとめて今処理する
    fn take_due(&mut self) {
        let now = self.clock;
        self.take_until(now);
        let next_on = self.midi.iter().find_map(|q| matches!(q.ev, Midi::On(_)).then_some(q.due));
        if let Some(due) = next_on {
            let shift = (self.stroke_offset(due) * self.fs).round() as i64;
            if shift < 0 && due as i64 + shift <= now as i64 {
                self.take_until(due);
            }
        }
    }

    /// 待ち行列の先頭から、期限が `until` 以下のイベントを順に処理する
    fn take_until(&mut self, until: u64) {
        while let Some(q) = self.midi.front().copied() {
            if q.due > until {
                break;
            }
            self.midi.pop_front();
            let Midi::On(first) = q.ev else {
                self.apply(q.ev);
                continue;
            };
            if self.stroke_at.is_none() {
                self.stroke_at = Some(q.due);
            }
            self.add_incoming(first);
            // ばらけて届いた和音: 続けて来るノートオンを先読みの長さまで一緒に取り出す
            let gather = Self::lookahead_samples(self.lookahead().min(GATHER_MAX), self.fs);
            while let Some(next) = self.midi.front().copied() {
                match next.ev {
                    Midi::On(i) if next.due <= q.due + gather => {
                        self.midi.pop_front();
                        self.add_incoming(i);
                    }
                    _ => break,
                }
            }
        }
    }

    /// 楽譜の上で時刻 `at` に始まるストロークの、揺らぎによるずれ [s]（負なら前に突っ込む）
    fn stroke_offset(&self, at: u64) -> f32 {
        let moment = Moment::new(self.beat_at(at), self.tempo, at, self.fs);
        humanize::stroke_delay(self.patch.humanize, &moment, self.lookahead())
    }

    /// 時刻 `at` から `delay` [s] ずらした時刻。今より前にはしない
    fn shifted(&self, at: u64, delay: f32) -> u64 {
        ((at as i64 + (delay * self.fs) as i64).max(self.clock as i64)) as u64
    }

    /// まだ処理していないノートオンが、今から `within` [s] 以内に来るか（先読みで見える分だけ）
    fn note_coming(&self, within: f32) -> bool {
        let until = self.clock + (within * self.fs) as u64;
        self.midi.iter().any(|q| matches!(q.ev, Midi::On(_)) && q.due <= until)
    }

    fn add_incoming(&mut self, ev: Incoming) {
        if let Some(slot) = self.incoming.iter_mut().find(|i| i.is_none()) {
            *slot = Some(ev);
        }
    }

    fn release_note(&mut self, note: u8) {
        // まだ弦に割り当てていなければ、なかったことにする
        for slot in self.incoming.iter_mut() {
            if slot.is_some_and(|i| i.note == note) {
                *slot = None;
            }
        }
        for s in 0..NUM_STRINGS {
            if self.held[s].is_some_and(|h| h.owner == note) {
                self.held[s] = None;
                self.press[s] = 0.0;
                if self.pending[s].take().is_none() {
                    self.stop_string(s);
                }
            }
        }
        if self.held.iter().all(Option::is_none) {
            self.auto_palm.release(self.clock);
            self.released_at.get_or_insert(self.clock);
        }
    }

    /// 弦を止める（§7.7 の 3）。押さえていた弦は指を緩めてその位置に触れたまま、開放弦は手の位置の指を乗せる。
    /// Release Touch が 0 なら触れずに、決まった速さで減衰させるだけ
    fn stop_string(&mut self, s: usize) {
        // まだ指が着いていなければ、着かないまま止める
        self.landing[s] = None;
        let amount = self.patch.release_touch;
        let string = &mut self.strings[s];
        if amount <= 0.0 {
            string.release();
            return;
        }
        let fret = string.fret();
        let at = if fret > 0 { fret as f32 } else { self.fingering.hand() };
        string.lift(Touch::lifted(self.patch.scale, at, amount));
        self.lifting[s] = (fret > 0).then_some(fret);
    }

    pub fn set_tempo(&mut self, bpm: f32) {
        if bpm.is_finite() && bpm > 0.0 {
            self.tempo = bpm;
        }
    }

    /// ホストのテンポと、今の（次に render するブロックの頭の）拍の位置。止まっていれば `beat` は None。
    /// 先読みがあれば音はその分遅れて出るので、拍の位置も先読みの分あとの時刻に対応させる
    pub fn set_transport(&mut self, bpm: f32, beat: Option<f64>) {
        self.set_tempo(bpm);
        let l = Self::lookahead_samples(self.lookahead(), self.fs);
        self.transport = beat.filter(|b| b.is_finite()).map(|b| (b, self.clock + l));
    }

    /// 時刻 `clock` の拍の位置
    fn beat_at(&self, clock: u64) -> Option<f64> {
        self.transport.map(|(b, c)| b + (clock as f64 - c as f64) / self.fs as f64 * self.tempo as f64 / 60.0)
    }

    /// 弦ごとの今のビブラートの上がり幅 [半音]
    pub fn vibrato_offsets(&self) -> [f32; NUM_STRINGS] {
        self.vibrato.offsets()
    }

    pub fn all_notes_off(&mut self) {
        self.incoming = [None; MAX_NOTES];
        self.midi.clear();
        self.stroke_at = None;
        for s in 0..NUM_STRINGS {
            self.held[s] = None;
            self.pending[s] = None;
            self.press[s] = 0.0;
            self.strings[s].release();
        }
    }

    pub fn reset(&mut self) {
        for s in self.strings.iter_mut() {
            s.reset();
        }
        self.held = [None; NUM_STRINGS];
        self.pending = [None; NUM_STRINGS];
        self.incoming = [None; MAX_NOTES];
        self.midi.clear();
        self.stroke_at = None;
        self.fingering.reset();
        self.pendulum.reset();
        self.last_template = None;
        self.stroke = None;
        self.last_chord = None;
        self.last_pluck = [None; NUM_STRINGS];
        self.rlc.reset();
        self.hum.reset();
        self.dc.reset();
        self.amp.reset();
        self.comp.reset();
        self.od.reset();
        self.chorus.reset();
        self.delay.reset();
        self.reverb.reset();
        self.body.reset();
        self.bend = 0.0;
        self.palm_cc = 0.0;
        self.auto_palm.reset();
        self.palm_manual = false;
        self.press = [0.0; NUM_STRINGS];
        self.skin = [0; NUM_STRINGS];
        self.lifting = [None; NUM_STRINGS];
        self.landing = [None; NUM_STRINGS];
        self.last_shape = None;
        self.released_at = None;
        self.mod_wheel = 0.0;
        self.vibrato.reset();
        self.levels = [0.0; NUM_STRINGS];
        self.palm_now = 0.0;
    }

    pub fn active_strings(&self) -> usize {
        self.strings.iter().filter(|s| s.is_sounding()).count()
    }

    /// 今どの弦で何の音を押さえているか（弦 0 = 1 弦）
    pub fn held_notes(&self) -> [Option<u8>; NUM_STRINGS] {
        self.held.map(|h| h.map(|h| h.note))
    }

    /// 今どの弦のどのフレットを押さえているか（弦 0 = 1 弦）
    pub fn held_frets(&self) -> [Option<u8>; NUM_STRINGS] {
        std::array::from_fn(|s| self.held[s].map(|h| h.note - self.strings[s].open_note()))
    }

    /// 画面に見せる様子の写し（§15）
    pub fn view(&self) -> EngineView {
        EngineView {
            strings: std::array::from_fn(|s| {
                let string = &self.strings[s];
                let touched = string.touched() && string.is_sounding();
                let fret = match self.held[s] {
                    // スライドの途中は、今いるフレット
                    Some(_) if self.pending[s].is_none() && self.landing[s].is_none() && !touched => string.fret(),
                    Some(h) => h.note - string.open_note(),
                    None => 0,
                };
                StringView { fret, held: self.held[s].is_some(), touched, level: self.levels[s] }
            }),
            palm: self.palm_now,
            hand: self.fingering.hand(),
            last: self.last_played,
        }
    }

    /// 溜まったノートオンを弦に割り当て、ストロークの時刻を決める
    fn resolve(&mut self) {
        // 先読みがあれば、楽譜の上でストロークが始まる時刻（ノートオンの期限）
        let at = self.stroke_at.take();
        // 昇順に並べ、同じノートはひとつにまとめる
        let mut notes = [(0u8, 0f32); MAX_NOTES];
        let mut forced = [None; NUM_STRINGS];
        let mut n = 0;
        for slot in self.incoming.iter_mut() {
            let Some(ev) = slot.take() else { continue };
            let string = ev.string.or_else(|| {
                ev.channel.filter(|&c| self.patch.channel_strings && (c as usize) < NUM_STRINGS).map(|c| c as usize)
            });
            if let Some(s) = string {
                match ev.note.checked_sub(self.strings[s.min(NUM_STRINGS - 1)].open_note()) {
                    Some(fret) if s < NUM_STRINGS && fret <= MAX_FRET => {
                        forced[s] = Some(Voice { fret, owner: ev.note, velocity: ev.velocity });
                    }
                    _ => {}
                }
                continue;
            }
            if let Some(dup) = notes[..n].iter_mut().find(|(m, _)| *m == ev.note) {
                dup.1 = dup.1.max(ev.velocity);
            } else {
                notes[n] = (ev.note, ev.velocity);
                n += 1;
            }
        }
        let notes = &mut notes[..n];
        notes.sort_by_key(|&(m, _)| m);
        let any_forced = forced.iter().any(|f| f.is_some());
        if n == 0 && !any_forced {
            return;
        }

        let now = at.unwrap_or(self.clock);
        let window = (CHORD_WINDOW * self.fs) as u64;
        let joining = self.stroke.filter(|st| now <= st.start + window);

        // レガート（§7.4）: 単音が押さえている単音に重なって来たら、同じ弦で弾かずに鳴らす
        if joining.is_none() && self.patch.legato && self.patch.let_ring < LEGATO_MAX_LET_RING {
            let single = match (n, forced.iter().flatten().count()) {
                (1, 0) => Some((notes[0].0, notes[0].1, None)),
                (0, 1) => (0..NUM_STRINGS).find_map(|s| forced[s].map(|v| (v.owner, v.velocity, Some(s)))),
                _ => None,
            };
            if let Some((note, velocity, only)) = single {
                if let Some((s, fret, art)) = self.legato_target(note, only) {
                    self.auto_palm.lift();
                    self.start_legato(s, note, fret, velocity, art);
                    return;
                }
            }
        }

        // 運指。コードを替えるときの指の動きを見るため、動かす前の手の位置を覚えておく
        let old_hand = self.fingering.hand();
        let mut voices = forced;
        let mut used_form = false;
        if joining.is_none() && !any_forced && n >= CHORD_MIN_NOTES {
            let keys: [u8; MAX_NOTES] = std::array::from_fn(|i| if i < n { notes[i].0 } else { 0 });
            let hand = self.fingering.hand();
            if let Some(form) = self.book.best(&keys[..n], hand, self.last_template, self.patch.position_preference) {
                voices = chords::voice(form, notes, self.patch.shape_fidelity);
                self.fingering.set_hand(form.hand);
                self.last_template = Some(form.template);
                used_form = true;
            }
        }
        if !used_form {
            for &(note, velocity) in notes.iter() {
                // 同じノートをまだ押さえていれば、その弦で弾き直す
                let existing = (0..NUM_STRINGS)
                    .find(|&s| voices[s].is_none() && self.held[s] == Some(Held { note, owner: note }));
                let choice = match existing {
                    Some(s) => Some((s, note - self.strings[s].open_note())),
                    None => {
                        let penalty = self.string_penalties(&voices, joining.is_some());
                        self.fingering.choose(note, &penalty, self.patch.position_preference)
                    }
                };
                if let Some((s, fret)) = choice {
                    voices[s] = Some(Voice { fret, owner: note, velocity });
                }
            }
        }

        let count = voices.iter().flatten().count();
        if count == 0 {
            return;
        }
        let mut st = match joining {
            Some(st) => st,
            None => {
                let single = if count == 1 { (0..NUM_STRINGS).find(|&s| voices[s].is_some()) } else { None };
                let beat = self.beat_at(now);
                let dir = self.pendulum.next(beat, now, self.fs, self.patch.economy_picking, single);
                // 揺らぎ（§7.5）: 拍の位置と速さで力を変え、ストローク全体を少し遅らせる
                self.auto_palm_stroke(&voices, count);
                let amount = self.patch.humanize;
                let moment = Moment::new(beat, self.tempo, now, self.fs);
                let since = self.stroke.map(|st| now.saturating_sub(st.start) as f32 / self.fs);
                let accent = humanize::accent(amount, beat, since);
                for v in voices.iter_mut().flatten() {
                    v.velocity = (v.velocity * accent).min(1.0);
                }
                let mean = voices.iter().flatten().map(|v| v.velocity).sum::<f32>() / count as f32;
                let step = stroke::strum_step(self.patch.strum_spread, mean, self.tempo, dir) * self.fs;
                if dir == Stroke::Up && count >= UP_SKIP_FROM && mean < UP_SKIP_MAX_VELOCITY {
                    Self::skip_lowest(&mut voices);
                }
                let start = self.shifted(now, humanize::stroke_delay(amount, &moment, self.lookahead()));
                let mut st = StrokeState { start, dir, step, strings: [false; NUM_STRINGS], moment };
                self.add_muted_strings(&voices, mean, &mut st);
                if count >= 2 {
                    self.add_caught_strings(&voices, mean, &mut st);
                }
                self.remember_chord(&voices, beat, mean);
                st
            }
        };
        let hand = self.fingering.hand();
        let threshold = self.patch.dead_note_threshold;
        for s in 0..NUM_STRINGS {
            let Some(v) = voices[s] else { continue };
            // 弱すぎるノートは押さえずに触れたまま弾く（§7.7 の 6）
            let dead = threshold > 0.0 && v.velocity <= threshold;
            if dead && self.patch.mute_amount <= 0.0 {
                continue;
            }
            st.strings[s] = true;
            let (velocity, mute) = if dead {
                let vel = DEAD_NOTE_VELOCITY * (0.7 + 0.3 * v.velocity / threshold) * self.patch.mute_amount;
                (vel.min(1.0), Some(if v.fret > 0 { v.fret as f32 } else { hand }))
            } else {
                (v.velocity, None)
            };
            let velocity = if st.dir == Stroke::Up { velocity * stroke::UP_VELOCITY } else { velocity };
            let note = self.strings[s].open_note() + v.fret;
            let feel = humanize::feel(self.patch.humanize, &st.moment, note, s, mute.is_none() && v.fret > 0);
            let velocity = (velocity * feel.force).min(1.0);
            self.held[s] = Some(Held { note, owner: v.owner });
            self.pending[s] =
                Some(Pending { velocity, fret: v.fret, stroke: st.dir, at: now, mute, feel, art: Articulation::Pick, land: None });
        }
        // ダウンは低い弦（6 弦）から、アップは高い弦（1 弦）から順に遅らせる。弦の間隔も少し揺らす（§7.5）
        let (mut rank, mut offset) = (0, 0.0);
        for i in 0..NUM_STRINGS {
            let s = if st.dir == Stroke::Down { NUM_STRINGS - 1 - i } else { i };
            if !st.strings[s] {
                continue;
            }
            if rank > 0 {
                offset += st.step * humanize::step_factor(self.patch.humanize, &st.moment, rank);
            }
            if let Some(p) = &mut self.pending[s] {
                if voices[s].is_some() || p.mute.is_some() || joining.is_some() {
                    p.at = st.start + offset as u64;
                }
            }
            rank += 1;
        }
        if joining.is_none() {
            self.late_fingers(&voices, count, old_hand, now, &st);
        }
        self.stroke = Some(st);
    }

    /// コードを替えたばかりで、まだ指が着いていない弦を決める（§7.7 の 4）。
    /// 前の和音と同じ弦・同じフレットでない押弦は、前の和音を離した時刻から移動の時間かかって着く。
    /// ピックが当たるのがそれより早ければ、開放のまま弾かれ、あとから指がハンマリングで押さえる
    fn late_fingers(&mut self, voices: &[Option<Voice>; NUM_STRINGS], count: usize, old_hand: f32, now: u64, st: &StrokeState) {
        let shape: [Option<u8>; NUM_STRINGS] = std::array::from_fn(|s| voices[s].map(|v| v.fret));
        let prev = std::mem::replace(&mut self.last_shape, (count >= 2).then_some(shape));
        let leave = self.released_at.take().unwrap_or(now);
        let sloppiness = self.patch.strum_sloppiness;
        let Some(prev) = prev.filter(|_| count >= 2 && sloppiness > 0.0) else { return };
        let moved = (self.fingering.hand() - old_hand).abs();
        let travel = sloppiness * (TRAVEL_BASE + TRAVEL_PER_FRET * moved);
        let key = (st.moment.key ^ (st.moment.key >> 32)) as u32;
        for s in 0..NUM_STRINGS {
            let Some(p) = &mut self.pending[s] else { continue };
            if voices[s].is_none() || p.mute.is_some() || p.fret == 0 || prev[s] == Some(p.fret) {
                continue;
            }
            let jitter = 1.0 + self.patch.humanize * TRAVEL_JITTER * hash_bipolar(0x1a4d ^ s as u32, key);
            let t = (travel * jitter.max(0.0)).min(TRAVEL_MAX);
            let land = leave + (t * self.fs) as u64;
            if land > p.at {
                p.land = Some(land);
            }
        }
    }

    /// ストロークの雑さで、和音の範囲のすぐ外の弦にピックが引っかかる（§7.7 の 1、Strum Sloppiness）。
    /// 引っかかった弦は左手が触れていて、ミュート弦になる
    fn add_caught_strings(&mut self, voices: &[Option<Voice>; NUM_STRINGS], mean: f32, st: &mut StrokeState) {
        let sloppiness = self.patch.strum_sloppiness;
        let amount = self.patch.mute_amount;
        if sloppiness <= 0.0 || amount <= 0.0 {
            return;
        }
        let (Some(low), Some(high)) =
            ((0..NUM_STRINGS).rev().find(|&s| voices[s].is_some()), (0..NUM_STRINGS).find(|&s| voices[s].is_some()))
        else {
            return;
        };
        let key = (st.moment.key ^ (st.moment.key >> 32)) as u32;
        let chance = sloppiness * CATCH_CHANCE * (CATCH_VELOCITY_OFFSET + mean);
        let hand = self.fingering.hand();
        // 低い側（番号の大きい弦）と高い側。ダウンは低い側から入り、アップは高い側から入る
        let sides = [(low + 1, st.dir == Stroke::Down, 0x5107u32), (high.wrapping_sub(1), st.dir == Stroke::Up, 0x5108)];
        for (s, entry, seed) in sides {
            if s >= NUM_STRINGS || self.held[s].is_some() || self.pending[s].is_some() {
                continue;
            }
            let p = chance * if entry { 1.0 } else { CATCH_EXIT };
            if 0.5 * (1.0 + hash_bipolar(seed, key)) >= p {
                continue;
            }
            let mut velocity = mean * CATCH_VELOCITY * amount;
            if st.dir == Stroke::Up {
                velocity *= stroke::UP_VELOCITY;
            }
            let feel = humanize::feel(self.patch.humanize, &st.moment, self.strings[s].open_note(), s, false);
            st.strings[s] = true;
            self.pending[s] = Some(Pending {
                velocity: (velocity * feel.force).min(1.0),
                fret: 0,
                stroke: st.dir,
                at: st.start,
                mute: Some(hand),
                feel,
                art: Articulation::Pick,
                land: None,
            });
        }
    }

    /// レガートにできるなら（弦, フレット, 鳴らし方）。押さえている音がひとつだけで、その弦でまだ鳴っていて、
    /// 同じ弦で新しい音が出せるとき。`only` は弦の指定（MIDI チャンネル）
    fn legato_target(&self, note: u8, only: Option<usize>) -> Option<(usize, u8, Articulation)> {
        let mut held = (0..NUM_STRINGS).filter(|&s| self.held[s].is_some());
        let s = held.next()?;
        if held.next().is_some() || only.is_some_and(|o| o != s) {
            return None;
        }
        if self.pending[s].is_some() || !self.strings[s].is_sounding() {
            return None;
        }
        let open = self.strings[s].open_note();
        let old = self.held[s]?.note;
        let fret = note.checked_sub(open).filter(|&f| f <= MAX_FRET)?;
        let d = note as i32 - old as i32;
        let art = match d.abs() {
            0 => return None,
            1..=LEGATO_SEMITONES if d > 0 => Articulation::Hammer,
            1..=LEGATO_SEMITONES => Articulation::Pull,
            _ if d.abs() <= SLIDE_SEMITONES && old > open && fret > 0 => Articulation::Slide,
            _ => return None,
        };
        Some((s, fret, art))
    }

    /// 新しいストロークで、低音の刻みなら手のひらを乗せる量を決める（§7.4）。デッドノートも刻みに数える
    fn auto_palm_stroke(&mut self, voices: &[Option<Voice>; NUM_STRINGS], count: usize) {
        let low = (0..NUM_STRINGS).rev().find(|&s| voices[s].is_some());
        let high = (0..NUM_STRINGS).find(|&s| voices[s].is_some());
        let chug = matches!((low, high), (Some(l), Some(h)) if l >= CHUG_LOWEST_STRING && l - h < CHUG_MAX_SPAN);
        let mean = voices.iter().flatten().map(|v| v.velocity).sum::<f32>() / count.max(1) as f32;
        self.auto_palm.stroke(self.clock, chug, mean, self.fs, self.patch.auto_palm_mute);
    }

    /// ハンマリング / プリング / スライドを予約する。ストロークの振り子は進めない（右手は弾かない）
    fn start_legato(&mut self, s: usize, note: u8, fret: u8, velocity: f32, art: Articulation) {
        let now = self.clock;
        self.fingering.reach(fret);
        let moment = Moment::new(self.beat_at(now), self.tempo, now, self.fs);
        let feel = humanize::feel(self.patch.humanize, &moment, note, s, fret > 0);
        let velocity = (velocity * feel.force).min(1.0);
        self.held[s] = Some(Held { note, owner: note });
        self.pending[s] = Some(Pending { velocity, fret, stroke: Stroke::Down, at: now, mute: None, feel, art, land: None });
    }

    /// ストロークが通る弦のうち、鳴らさない弦を左手で触れたまま弾く（§7.7 の 1）。
    /// 一番低い弦と一番高い弦のあいだだけ。ほかのノートが押さえている弦には当てない
    fn add_muted_strings(&mut self, voices: &[Option<Voice>; NUM_STRINGS], mean: f32, st: &mut StrokeState) {
        let amount = self.patch.mute_amount;
        let Some(low) = (0..NUM_STRINGS).rev().find(|&s| voices[s].is_some()) else { return };
        let Some(high) = (0..NUM_STRINGS).find(|&s| voices[s].is_some()) else { return };
        if amount <= 0.0 || low <= high + 1 {
            return;
        }
        let hand = self.fingering.hand();
        for s in high + 1..low {
            if voices[s].is_some() || self.held[s].is_some() {
                continue;
            }
            let mut velocity = (mean * MUTED_STRING_VELOCITY * amount).min(1.0);
            if st.dir == Stroke::Up {
                velocity *= stroke::UP_VELOCITY;
            }
            let feel = humanize::feel(self.patch.humanize, &st.moment, self.strings[s].open_note(), s, false);
            let velocity = (velocity * feel.force).min(1.0);
            st.strings[s] = true;
            self.pending[s] =
                Some(Pending { velocity, fret: 0, stroke: st.dir, at: st.start, mute: Some(hand), feel, art: Articulation::Pick, land: None });
        }
    }

    /// 1 音ずつの探索で、弦ごとに足すコスト（§7.1 の Let Ring）
    fn string_penalties(&self, voices: &[Option<Voice>; NUM_STRINGS], joining: bool) -> [f32; NUM_STRINGS] {
        let let_ring = self.patch.let_ring;
        std::array::from_fn(|s| {
            if voices[s].is_some() || (joining && self.pending[s].is_some()) {
                BLOCKED
            } else if self.held[s].is_some() {
                // Let Ring = 0 なら、楽なら押さえている弦を奪って前の音を切る
                0.5 + LET_RING_HELD * let_ring
            } else if self.strings[s].is_sounding() {
                let age = self.last_pluck[s].map_or(f32::INFINITY, |t| self.clock.saturating_sub(t) as f32 / self.fs);
                let_ring * LET_RING_SOUNDING * (-age / LET_RING_DECAY).exp()
            } else {
                0.0
            }
        })
    }

    /// アップで低い弦をひとつ空振りする。その弦の音名がほかの弦にもあるときだけ（MIDI の音を消さない）
    fn skip_lowest(voices: &mut [Option<Voice>; NUM_STRINGS]) {
        let Some(low) = (0..NUM_STRINGS).rev().find(|&s| voices[s].is_some()) else { return };
        let open = crate::physics::OPEN_NOTES;
        let pc = (open[low] + voices[low].unwrap().fret) % 12;
        let doubled = (0..low).any(|s| voices[s].is_some_and(|v| (open[s] + v.fret) % 12 == pc));
        if doubled {
            voices[low] = None;
        }
    }

    /// ゴーストストロークの元にする和音を覚える。単音やホストが止まっているときは忘れる
    fn remember_chord(&mut self, voices: &[Option<Voice>; NUM_STRINGS], beat: Option<f64>, velocity: f32) {
        self.last_chord = None;
        let Some(b) = beat else { return };
        if voices.iter().flatten().count() < GHOST_MIN_STRINGS {
            return;
        }
        let (Some(low), Some(high)) =
            ((0..NUM_STRINGS).rev().find(|&s| voices[s].is_some()), (0..NUM_STRINGS).find(|&s| voices[s].is_some()))
        else {
            return;
        };
        let grid = self.pendulum.grid(b);
        let next_slot = ((b / grid).round() + 1.0) * grid;
        self.last_chord = Some(LastChord { beat: b, low, high, velocity, next_slot });
    }

    /// 過ぎた格子を見て、和音を離したあとの抜けた拍にゴーストストロークを入れる（§7.7 の 2）
    fn ghost_strokes(&mut self) {
        let Some(mut lc) = self.last_chord else { return };
        let beat = match self.beat_at(self.clock) {
            Some(b) if b >= lc.beat => b,
            // 止まった・ループで戻った
            _ => {
                self.last_chord = None;
                return;
            }
        };
        // 先読みで格子のすぐあとまで見えていれば、待たずに決める（§7.6）
        let wait = if self.lookahead() >= GHOST_GRACE { 0.0 } else { GHOST_GRACE };
        let grace = wait as f64 * self.tempo as f64 / 60.0;
        while lc.next_slot + grace <= beat {
            let slot = lc.next_slot;
            if slot > lc.beat + GHOST_SPAN + 1e-9 {
                self.last_chord = None;
                return;
            }
            lc.next_slot += self.pendulum.grid(slot);
            // 和音を押さえたままなら空振り（腕だけ振れる）。押さえる音があるときも入れない
            let free = self.held.iter().all(Option::is_none)
                && self.pending.iter().all(Option::is_none)
                && !self.note_coming(GHOST_GRACE);
            let chance = 0.5 * (1.0 + hash_bipolar(0x6057, (slot * 960.0).round() as i64 as u32));
            if free && beat - slot < GHOST_LATE && chance < self.patch.ghost_strokes {
                self.ghost_stroke(slot, &lc);
            }
        }
        self.last_chord = Some(lc);
    }

    /// 和音の弦を左手で触れたまま、弱く弾く。アップは高い弦のほうだけに当たる
    fn ghost_stroke(&mut self, slot: f64, lc: &LastChord) {
        let amount = self.patch.mute_amount;
        if amount <= 0.0 {
            return;
        }
        let now = self.clock;
        let dir = self.pendulum.direction_at(slot);
        let moment = Moment::new(Some(slot), self.tempo, now, self.fs);
        let mut velocity = (lc.velocity * GHOST_VELOCITY * amount).min(1.0);
        let mut low = lc.low;
        if dir == Stroke::Up {
            velocity *= stroke::UP_VELOCITY;
            low = low.min(lc.high + GHOST_UP_STRINGS - 1);
        }
        // 腕はパターンと同じ速さで振れている（弱く当たるのは、ピックを浅く当てるから）
        let step = stroke::strum_step(self.patch.strum_spread, lc.velocity, self.tempo, dir) * self.fs;
        let start = self.shifted(now, humanize::stroke_delay(self.patch.humanize, &moment, self.lookahead()));
        let hand = self.fingering.hand();
        let (mut rank, mut offset) = (0, 0.0);
        for i in 0..NUM_STRINGS {
            let s = if dir == Stroke::Down { NUM_STRINGS - 1 - i } else { i };
            if s < lc.high || s > low {
                continue;
            }
            if rank > 0 {
                offset += step * humanize::step_factor(self.patch.humanize, &moment, rank);
            }
            rank += 1;
            let feel = humanize::feel(self.patch.humanize, &moment, self.strings[s].open_note(), s, false);
            self.pending[s] = Some(Pending {
                velocity: (velocity * feel.force).min(1.0),
                fret: 0,
                stroke: dir,
                at: start + offset as u64,
                mute: Some(hand),
                feel,
                art: Articulation::Pick,
                land: None,
            });
        }
    }

    /// 手のビブラートを `dt` 秒進め、弦ごとの上がり幅 [半音] を返す
    fn advance_vibrato(&mut self, patch: &Patch, dt: f32) -> [f32; NUM_STRINGS] {
        let strings = std::array::from_fn(|s| {
            let start = self.last_pluck[s].unwrap_or(self.clock);
            VibString {
                // 押さえていて、まだ弾き直しを待っていない弦（ミュート弦とデッドノートは開放の位置で触れているだけ）
                fretted: self.held[s].is_some() && self.pending[s].is_none() && self.strings[s].fret() > 0,
                age: self.clock.saturating_sub(start) as f32 / self.fs,
                key: start as u32,
            }
        });
        let set = VibSettings {
            auto: patch.auto_vibrato,
            wheel: self.mod_wheel,
            depth: patch.vibrato_depth,
            rate: patch.vibrato_rate,
            humanize: patch.humanize,
        };
        self.vibrato.advance(&strings, &set, self.clock as f64 / self.fs as f64, dt)
    }

    /// 弦と駒・ネックを 1 サンプルずつ結合して進め、`buf[..len]` に弦の出力を書く
    fn render_strings(&mut self, len: usize) {
        // フレットとサドルに当たりうる点を選ぶ（弾いたあと、結合の係数を作る前に）
        for s in self.strings.iter_mut() {
            s.begin_block();
        }
        self.body.prepare(std::array::from_fn(|s| self.strings[s].coupling()));
        // 弦と駒・ネックを 1 サンプルずつ結合して進める
        let mut fb = [[0.0; 2]; NUM_STRINGS];
        let mut fnut = [[0.0; 2]; NUM_STRINGS];
        let mut dvb = [[0.0; 2]; NUM_STRINGS];
        let mut dvn = [[0.0; 2]; NUM_STRINGS];
        let mut peak = [0f32; NUM_STRINGS];
        for y in self.buf[..len].iter_mut() {
            let mut acc = 0.0;
            for s in 0..NUM_STRINGS {
                let (out, b, n) = self.strings[s].step();
                acc += out;
                peak[s] = peak[s].max(out.abs());
                fb[s] = b;
                fnut[s] = n;
            }
            self.body.step(&fb, &fnut, &mut dvb, &mut dvn);
            for s in 0..NUM_STRINGS {
                self.strings[s].set_pending(dvb[s], dvn[s]);
            }
            *y = acc;
        }
        for s in 0..NUM_STRINGS {
            self.levels[s] = self.levels[s].max(peak[s] * OUTPUT_SCALE);
        }
        for s in self.strings.iter_mut() {
            s.end_block();
        }
    }

    /// ステレオの出力を書く（アンプもエフェクトも切っていれば、両チャンネルとも DI）
    pub fn render(&mut self, patch: &Patch, left: &mut [f32], right: &mut [f32]) {
        self.patch = *patch;
        self.rlc.update(patch, self.fs);
        // ハムはコイルの中で生じるので、弦の信号と一緒に RLC を通す（1 V = 1 / OUTPUT_SCALE）
        self.hum.update(patch, self.fs, 1.0 / OUTPUT_SCALE);
        let bend = self.bend * patch.bend_range;
        let mut start = 0;
        while start < left.len() {
            let len = BLOCK.min(left.len() - start);

            self.take_due();
            self.resolve();
            self.ghost_strokes();
            self.auto_palm.hold(self.clock, self.fs, len as f32 / self.fs);
            let auto = if self.palm_manual { 0.0 } else { self.auto_palm.amount() };
            self.palm_now = patch.palm_mute.max(self.palm_cc).max(auto);
            let palm = Touch::palm(self.palm_now, patch.palm_position);
            let dt = len as f32 / self.fs;
            let fade = (-dt / VIEW_DECAY).exp();
            for level in self.levels.iter_mut() {
                *level *= fade;
            }
            let vib = self.advance_vibrato(patch, dt);
            for s in 0..NUM_STRINGS {
                // 手のひらの当たり方のむらは、弾くたびに変わる
                if let Some(p) = self.pending[s].filter(|p| p.at <= self.clock) {
                    self.skin[s] = p.feel.skin;
                }
                let palm = palm.map(|t| Touch { seed: self.skin[s], ..t });
                let string = &mut self.strings[s];
                string.set_vibrato(2f32.powf(vib[s] / 12.0));
                string.advance(dt);
                match self.pending[s] {
                    Some(p) if p.at <= self.clock && p.art != Articulation::Pick => {
                        self.pending[s] = None;
                        self.lifting[s] = None;
                        self.landing[s] = None;
                        self.last_pluck[s] = Some(self.clock);
                        self.last_played = (s, p.fret);
                        let from = string.fret();
                        string.set_touch(TOUCH_LEFT, None);
                        match p.art {
                            Articulation::Hammer => string.hammer(p.fret, p.velocity, self.fs),
                            Articulation::Pull => string.set_fret(p.fret),
                            _ => {
                                let frets = (p.fret as f32 - from as f32).abs();
                                string.slide_to(p.fret, patch.slide_time * (frets / SLIDE_REF_FRETS).sqrt());
                            }
                        }
                        self.press[s] = p.feel.press / 100.0;
                        string.set_touch(TOUCH_PALM, palm);
                        string.update(patch, bend + self.press[s], self.fs);
                        if p.art == Articulation::Pull {
                            string.pull_off(patch, from, p.velocity);
                        }
                    }
                    Some(p) if p.at <= self.clock => {
                        self.pending[s] = None;
                        self.lifting[s] = None;
                        self.last_pluck[s] = Some(self.clock);
                        if p.mute.is_none() {
                            self.last_played = (s, p.fret);
                        }
                        self.landing[s] = None;
                        // 押弦の圧力は、押さえているあいだ張力を上げたまま（§7.5）
                        self.press[s] = p.feel.press / 100.0;
                        match (p.mute, p.land) {
                            (Some(at), _) => {
                                string.set_fret(0);
                                string.set_touch(TOUCH_LEFT, Some(Touch::left_hand(patch.scale, at)));
                            }
                            // 指がまだ着いていない: 開放のまま弾き、着いたら押さえる（§7.7 の 4）
                            (None, Some(land)) if land > self.clock => {
                                string.set_fret(0);
                                let near = self.clock + (LAND_TOUCH * self.fs) as u64 >= land;
                                let touch = near.then(|| Touch::left_hand(patch.scale, p.fret as f32));
                                string.set_touch(TOUCH_LEFT, touch);
                                self.landing[s] = Some(Landing { fret: p.fret, at: land, press: self.press[s] });
                                self.press[s] = 0.0;
                            }
                            (None, _) => {
                                string.set_fret(p.fret);
                                string.set_touch(TOUCH_LEFT, None);
                            }
                        }
                        string.set_touch(TOUCH_PALM, palm);
                        string.update(patch, bend + self.press[s], self.fs);
                        // ピックの位置と角度の揺らぎ
                        let mut hand = *patch;
                        hand.pluck_pos = (patch.pluck_pos + p.feel.pos / patch.scale).clamp(0.01, 0.5);
                        hand.pick_angle = (patch.pick_angle + p.feel.angle).clamp(0.0, std::f32::consts::FRAC_PI_2);
                        string.pluck(&hand, p.velocity, p.stroke);
                    }
                    _ => {
                        // 開放のまま弾かれた弦に指が近づき、触れて、着いたらハンマリングで押さえる（§7.7 の 4）
                        if let Some(l) = self.landing[s] {
                            if self.clock >= l.at {
                                self.landing[s] = None;
                                string.set_touch(TOUCH_LEFT, None);
                                string.hammer(l.fret, LAND_VELOCITY, self.fs);
                                self.press[s] = l.press;
                            } else if self.clock + (LAND_TOUCH * self.fs) as u64 >= l.at {
                                string.set_touch(TOUCH_LEFT, Some(Touch::left_hand(patch.scale, l.fret as f32)));
                            }
                        }
                        string.set_touch(TOUCH_PALM, palm);
                        string.update(patch, bend + self.press[s], self.fs);
                        if let Some(from) = self.lifting[s].take() {
                            string.lift_off(patch, from);
                        }
                    }
                }
            }
            let frets = std::array::from_fn(|s| self.strings[s].fret());
            self.body.update(patch, frets, self.fs);

            // 何も鳴っていなければ（DAW で止まっているあいだ）弦とボディの計算を省く
            let idle = self.strings.iter().all(|s| !s.is_sounding()) && self.body.is_quiet();
            if !idle {
                self.render_strings(len);
            } else {
                self.buf[..len].fill(0.0);
            }
            let fs = self.fs;
            let buf = &mut self.buf[..len];
            let rbuf = &mut self.right[..len];
            for x in buf.iter_mut() {
                let v = *x + self.hum.process();
                *x = self.dc.process(self.rlc.process(v)) * OUTPUT_SCALE;
            }
            // ペダル（モノラル）→ アンプとキャビネット（ここからステレオ）→ 空間系
            if patch.comp_on {
                self.comp.process(buf, patch.comp_sustain, patch.comp_attack, patch.comp_level, fs);
            }
            if patch.od_on {
                self.od.process(buf, patch.od_drive, patch.od_tone, patch.od_level, fs);
            }
            if patch.amp_on {
                self.amp.process(patch, buf, rbuf);
            } else {
                rbuf.copy_from_slice(buf);
            }
            if patch.chorus_on {
                self.chorus.process(buf, rbuf, patch.chorus_rate, patch.chorus_depth, patch.chorus_mix, fs);
            }
            if patch.delay_on {
                let beats = delay::SYNC_BEATS[(patch.delay_sync as usize).min(delay::SYNC_BEATS.len() - 1)];
                let time = if beats > 0.0 { beats * 60.0 / self.tempo } else { patch.delay_time };
                self.delay.process(buf, rbuf, time, patch.delay_feedback, patch.delay_tone, patch.delay_mix, fs);
            }
            let kind = reverb::SpaceKind::ALL[(patch.reverb_type as usize).min(reverb::SpaceKind::ALL.len() - 1)];
            self.reverb.configure(kind, patch.reverb_tail);
            self.reverb.process(buf, rbuf, patch.reverb_mix);
            for i in 0..len {
                left[start + i] = buf[i] * patch.gain;
                right[start + i] = rbuf[i] * patch.gain;
            }
            self.clock += len as u64;
            start += len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ホストのメインスレッドは 1 MB しかないことがある。プラグインを値で受け渡しても余裕があるように
    #[test]
    fn engine_fits_on_a_small_stack() {
        let size = std::mem::size_of::<Engine>();
        assert!(size < 32 * 1024, "{size}");
    }

    /// 画面に見せる様子（§15）: 指定した弦とフレット、離したあと、ミュート弦
    #[test]
    fn view_follows_the_strings() {
        let p = Patch { humanize: 0.0, strum_sloppiness: 0.0, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        energy(&mut e, &p, 0.01);
        e.note_on_string(57, 0.8, Some(3));
        energy(&mut e, &p, 0.05);
        let v = e.view();
        assert_eq!(v.last, (3, 7));
        assert_eq!((v.strings[3].fret, v.strings[3].held, v.strings[3].touched), (7, true, false));
        assert!(v.strings[3].level > 0.01, "{}", v.strings[3].level);
        assert!(v.strings[0].level < v.strings[3].level * 0.1);
        e.note_off(57);
        energy(&mut e, &p, 0.005);
        let v = e.view();
        assert!(!v.strings[3].held && v.strings[3].touched);
        energy(&mut e, &p, 3.0);
        assert!(e.view().strings[3].level < 1e-3);
        // 6・4 弦だけのストロークでは、5 弦がミュート弦になる
        e.note_on_string(43, 0.8, Some(5));
        e.note_on_string(55, 0.8, Some(3));
        energy(&mut e, &p, 0.05);
        let v = e.view();
        assert!(v.strings[4].touched && !v.strings[4].held && v.strings[4].level > 0.0);
        assert_eq!(v.strings.map(|s| s.held), [false, false, false, true, false, true]);
    }

    fn energy(e: &mut Engine, p: &Patch, secs: f32) -> f32 {
        let n = (secs * 48_000.0) as usize;
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        e.render(p, &mut l, &mut r);
        l.iter().map(|x| x * x).sum::<f32>() / n as f32
    }

    #[test]
    fn heavy_coupling_stays_finite_and_drains_faster() {
        let mut tail = [0.0; 2];
        for (i, mobility) in [1e-4, 1e-1].into_iter().enumerate() {
            let p = Patch { bridge_mobility: mobility, amp_on: false, ..Patch::default() };
            let mut e = Engine::new(48_000.0);
            energy(&mut e, &p, 0.01);
            for note in [40, 45, 50, 55, 59, 64] {
                e.note_on(note, 1.0);
            }
            let head = energy(&mut e, &p, 0.5);
            energy(&mut e, &p, 2.0);
            tail[i] = energy(&mut e, &p, 0.5) / head;
            assert!(tail[i].is_finite() && tail[i] < 1.0, "mobility {mobility}: {}", tail[i]);
        }
        // 駒が動きやすいほど弦のエネルギーが早く抜ける
        assert!(tail[1] < tail[0] * 0.5, "{tail:?}");
    }

    /// ノートを渡して 1 ブロック進め、弦ごとの（フレット, 弾く順の遅れ [サンプル]）を返す。
    /// 遅れはストロークの最初の弦から数える（揺らぎでストローク全体が遅れる分は含めない）
    fn strike(e: &mut Engine, p: &Patch, notes: &[u8], velocity: f32) -> [Option<(u8, u64)>; NUM_STRINGS] {
        for &n in notes {
            e.note_on(n, velocity);
        }
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        e.patch = *p;
        e.resolve();
        let first = e.pending.iter().flatten().map(|q| q.at).min().unwrap_or(e.clock);
        let out = std::array::from_fn(|s| e.pending[s].map(|q| (q.fret, q.at - first)));
        e.render(p, &mut l, &mut r);
        out
    }

    #[test]
    fn barre_chord_from_dictionary() {
        let p = Patch { amp_on: false, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        // F メジャー: 1 音ずつの探索では開放弦が混ざるが、辞書では E 型のセーハになる
        let v = strike(&mut e, &p, &[41, 48, 53, 57, 60, 65], 0.8);
        let frets: Vec<u8> = v.iter().map(|x| x.unwrap().0).collect();
        assert_eq!(frets, vec![1, 1, 2, 3, 3, 1]);
        assert_eq!(e.held_frets(), [Some(1), Some(1), Some(2), Some(3), Some(3), Some(1)]);
    }

    #[test]
    fn up_stroke_starts_from_high_string() {
        let p = Patch { amp_on: false, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        // 裏拍（0.5 拍）はアップ
        e.set_transport(120.0, Some(0.5));
        let v = strike(&mut e, &p, &[45, 52, 57, 61, 64], 0.6);
        assert_eq!(e.stroke.unwrap().dir, Stroke::Up);
        assert_eq!(v[0].unwrap().1, 0, "1 弦が最初");
        assert!(v[1].unwrap().1 > 0);
        // 表拍はダウンで、低い弦から
        let mut e = Engine::new(48_000.0);
        e.set_transport(120.0, Some(1.0));
        let v = strike(&mut e, &p, &[45, 52, 57, 61, 64], 0.6);
        assert_eq!(e.stroke.unwrap().dir, Stroke::Down);
        assert_eq!(v[4].unwrap().1, 0, "5 弦が最初");
        assert!(v[0].unwrap().1 > v[1].unwrap().1);
    }

    #[test]
    fn weak_up_stroke_skips_doubled_low_string() {
        let p = Patch { amp_on: false, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        e.set_transport(120.0, Some(0.5));
        // E メジャー 6 音: 6 弦の E2 は 4 弦・1 弦にもある
        let v = strike(&mut e, &p, &[40, 47, 52, 56, 59, 64], 0.5);
        assert!(v[5].is_none());
        assert_eq!(v.iter().flatten().count(), 5);
    }

    #[test]
    fn fidelity_strings_are_released_with_their_owner() {
        let p = Patch { amp_on: false, shape_fidelity: 1.0, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        // C3 E3 G3 だけ送っても、フォーム（x32010）を丸ごと鳴らす
        let v = strike(&mut e, &p, &[48, 52, 55], 0.8);
        assert_eq!(v.iter().flatten().count(), 5);
        e.note_off(52);
        e.note_off(55);
        assert!(e.held_notes().iter().flatten().count() > 0);
        e.note_off(48);
        assert_eq!(e.held_notes(), [None; NUM_STRINGS]);
    }

    #[test]
    fn channel_selects_string() {
        let p = Patch { amp_on: false, channel_strings: true, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        e.patch = p;
        // E4 を 2 弦（ch 2）の 5 フレットで
        e.note_on_channel(64, 0.8, 1);
        e.resolve();
        assert_eq!(e.held_frets()[1], Some(5));
    }

    #[test]
    fn let_ring_avoids_ringing_string() {
        // A3 を押さえたまま B3 を弾く。Let Ring 1 なら A3 の弦を奪わない
        let p = Patch { amp_on: false, let_ring: 1.0, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        strike(&mut e, &p, &[57], 0.8);
        strike(&mut e, &p, &[59], 0.8);
        assert_eq!(e.held_notes().iter().flatten().count(), 2);
    }

    #[test]
    fn unused_strings_inside_a_strum_are_muted() {
        let p = Patch { amp_on: false, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        // G2 B2 G4 → G のフォーム（320003）の 6・5・1 弦。あいだの 4・3・2 弦はミュート弦として弾かれる
        for n in [43, 47, 67] {
            e.note_on(n, 0.8);
        }
        e.patch = p;
        e.resolve();
        let muted: Vec<bool> = (0..NUM_STRINGS).map(|s| e.pending[s].is_some_and(|q| q.mute.is_some())).collect();
        assert_eq!(muted, vec![false, true, true, true, false, false]);
        assert!(e.pending[0].is_some() && e.pending[5].is_some());
        // ミュート弦は押さえていない（ノートオフの対象にならない）
        assert_eq!(e.held_notes().iter().flatten().count(), 3);
        // Mute Amount 0 なら当てない
        let mut e = Engine::new(48_000.0);
        for n in [43, 47, 67] {
            e.note_on(n, 0.8);
        }
        e.patch = Patch { mute_amount: 0.0, ..p };
        e.resolve();
        assert_eq!(e.pending.iter().flatten().count(), 3);
    }

    /// ノートを 1 つ弾いて、0.1〜0.6 s のエネルギー
    fn tail_energy(p: &Patch, note: u8, velocity: f32) -> f32 {
        let mut e = Engine::new(48_000.0);
        energy(&mut e, p, 0.01);
        e.note_on(note, velocity);
        energy(&mut e, p, 0.1);
        energy(&mut e, p, 0.5)
    }

    #[test]
    fn weak_note_becomes_dead_note() {
        let p = Patch { amp_on: false, ..Patch::default() };
        // 閾値以下（0.05）はデッドノート。実際に当たる強さ（約 0.6）の普通の音よりずっと早く消える
        let dead = tail_energy(&p, 52, 0.05);
        let normal = tail_energy(&p, 52, 0.6);
        assert!(dead > 0.0 && dead < normal * 0.05, "{dead} vs {normal}");
        // 閾値 0 なら普通に（ただし弱く）鳴る
        let off = Patch { dead_note_threshold: 0.0, ..p };
        let quiet = tail_energy(&off, 52, 0.05);
        assert!(quiet > dead, "{quiet} vs {dead}");
    }

    #[test]
    fn palm_mute_shortens_the_tail() {
        let p = Patch { amp_on: false, ..Patch::default() };
        let open = tail_energy(&p, 40, 0.8);
        let palm = tail_energy(&Patch { palm_mute: 1.0, ..p }, 40, 0.8);
        let half = tail_energy(&Patch { palm_mute: 0.5, ..p }, 40, 0.8);
        assert!(palm < half && half < open, "{palm} {half} {open}");
        assert!(palm < open * 0.2, "{palm} vs {open}");
        // CC 20 でも同じように効く
        let mut e = Engine::new(48_000.0);
        e.set_palm_mute(1.0);
        energy(&mut e, &p, 0.01);
        e.note_on(40, 0.8);
        energy(&mut e, &p, 0.1);
        let cc = energy(&mut e, &p, 0.5);
        assert!((cc / palm - 1.0).abs() < 0.01, "{cc} vs {palm}");
    }

    /// `notes` を 0.15 s ごとに 8 回、0.06 s ずつ短く刻む。最後のストロークの 0.06 s のエネルギーと、乗せた手のひらの量
    fn chugged(p: &Patch, notes: &[u8]) -> (f32, f32) {
        let mut e = Engine::new(48_000.0);
        energy(&mut e, p, 0.01);
        let mut last = 0.0;
        for _ in 0..8 {
            for &n in notes {
                e.note_on(n, 0.8);
            }
            last = energy(&mut e, p, 0.06);
            for &n in notes {
                e.note_off(n);
            }
            energy(&mut e, p, 0.09);
        }
        (last, e.auto_palm.amount())
    }

    #[test]
    fn short_low_chugs_get_the_palm() {
        let p = Patch { amp_on: false, humanize: 0.0, ..Patch::default() };
        let off = Patch { auto_palm_mute: 0.0, ..p };
        // E5 のパワーコードを短く刻むと手のひらが乗り、高域が落ちて小さくなる
        let (muted, amount) = chugged(&p, &[40, 47, 52]);
        let (open, none) = chugged(&off, &[40, 47, 52]);
        assert!(amount > 0.4 && none == 0.0, "{amount} {none}");
        assert!(muted < open * 0.8, "{muted} vs {open}");
        // オープンコードのストロークは刻みにしない（ビット単位で同じ）
        let e = [40, 47, 52, 56, 59, 64];
        let (a, amount) = chugged(&p, &e);
        let (b, _) = chugged(&off, &e);
        assert!(amount == 0.0 && a == b, "{amount} {a} {b}");
    }

    /// 同じ音を 8 分で `n` 回弾き、弾くたびの（遅れ [サンプル], ベロシティ, ピックの位置のずれ）を返す
    fn repeated(p: &Patch, n: usize) -> Vec<(u64, f32, f32)> {
        let mut e = Engine::new(48_000.0);
        let mut out = vec![];
        for i in 0..n {
            e.set_transport(120.0, Some(i as f64 * 0.5));
            let now = e.clock;
            e.note_on(45, 0.7);
            e.patch = *p;
            e.resolve();
            let q = e.pending.iter().flatten().next().copied().unwrap();
            out.push((q.at - now, q.velocity, q.feel.pos));
            let (mut l, mut r) = (vec![0.0; 12_000], vec![0.0; 12_000]);
            e.render(p, &mut l, &mut r);
            e.note_off(45);
        }
        out
    }

    #[test]
    fn humanize_varies_each_note_and_repeats_exactly() {
        let p = Patch { amp_on: false, ..Patch::default() };
        let a = repeated(&p, 8);
        // 毎回違う（遅れ・力・位置）が、同じ位置で弾き直せば同じになる
        assert!(a.windows(2).all(|w| w[0] != w[1]), "{a:?}");
        assert_eq!(a, repeated(&p, 8));
        // 遅らせる向きだけ、4 ms 以内
        assert!(a.iter().all(|&(d, _, _)| d <= 192), "{a:?}");
        // 拍頭（偶数番目）は裏より強い
        let down: f32 = a.iter().step_by(2).map(|x| x.1).sum();
        let up: f32 = a.iter().skip(1).step_by(2).map(|x| x.1).sum();
        assert!(down > up, "{down} vs {up}");
        // Humanize 0 なら MIDI どおり
        let plain = repeated(&Patch { humanize: 0.0, ..p }, 4);
        assert!(plain.iter().all(|&(d, _, pos)| d == 0 && pos == 0.0), "{plain:?}");
    }

    /// `first` を弾いて 0.2 s 鳴らし、`overlap` なら押さえたまま、そうでなければ離してから `second` を送る。
    /// 返り値は 2 つ目の鳴らし方と、その弦
    fn second_note(p: &Patch, first: &[u8], second: u8, overlap: bool) -> Option<(Articulation, usize)> {
        let mut e = Engine::new(48_000.0);
        strike(&mut e, p, first, 0.8);
        energy(&mut e, p, 0.2);
        if !overlap {
            for &n in first {
                e.note_off(n);
            }
        }
        e.note_on(second, 0.8);
        e.patch = *p;
        e.resolve();
        (0..NUM_STRINGS).find_map(|s| e.pending[s].map(|q| (q.art, s)))
    }

    #[test]
    fn overlapping_notes_become_legato() {
        let p = Patch { amp_on: false, ..Patch::default() };
        // A2（5 弦開放）→ B2: 重ねればハンマリング、離してからならピッキング
        let (art, s) = second_note(&p, &[45], 47, true).unwrap();
        assert_eq!((art, s), (Articulation::Hammer, 4));
        assert_eq!(second_note(&p, &[45], 47, false).unwrap().0, Articulation::Pick);
        // C3（5 弦 3 フレット）→ A2 はプリング、→ G3（7 半音）はスライド
        assert_eq!(second_note(&p, &[48], 45, true).unwrap(), (Articulation::Pull, 4));
        assert_eq!(second_note(&p, &[48], 55, true).unwrap(), (Articulation::Slide, 4));
        // 開放弦からはスライドできない。和音に重ねても、遠すぎても、切っていてもピッキング
        assert_eq!(second_note(&p, &[45], 52, true).unwrap().0, Articulation::Pick);
        assert_eq!(second_note(&p, &[48], 64, true).unwrap().0, Articulation::Pick);
        assert_eq!(second_note(&p, &[45, 52, 57], 59, true).unwrap().0, Articulation::Pick);
        assert_eq!(second_note(&Patch { legato: false, ..p }, &[45], 47, true).unwrap().0, Articulation::Pick);
        // Let Ring が大きければ、重ねたのは鳴らしたままにしたいから
        assert_eq!(second_note(&Patch { let_ring: 0.8, ..p }, &[45], 47, true).unwrap().0, Articulation::Pick);
    }

    #[test]
    fn legato_hands_the_string_to_the_new_note() {
        let p = Patch { amp_on: false, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        strike(&mut e, &p, &[48], 0.8);
        energy(&mut e, &p, 0.2);
        e.note_on(50, 0.8);
        energy(&mut e, &p, 0.05);
        assert_eq!(e.held_frets()[4], Some(5));
        // 前のノートを離しても弦は止まらず、新しいノートを離すと止まる
        e.note_off(48);
        assert_eq!(e.held_notes()[4], Some(50));
        let ringing = energy(&mut e, &p, 0.2);
        e.note_off(50);
        energy(&mut e, &p, 0.3);
        let stopped = energy(&mut e, &p, 0.2);
        assert!(stopped < ringing * 0.01, "{stopped} vs {ringing}");
    }

    #[test]
    fn slide_glides_to_the_new_fret() {
        let p = Patch { amp_on: false, slide_time: 0.1, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        strike(&mut e, &p, &[48], 0.8);
        energy(&mut e, &p, 0.2);
        e.note_on(55, 0.8);
        // 途中では間のフレット、終われば 10 フレット（スライドの時間は距離の平方根に比例）
        energy(&mut e, &p, 0.05);
        let mid = e.strings[4].fret();
        assert!((4..10).contains(&mid), "{mid}");
        energy(&mut e, &p, 0.15);
        assert_eq!(e.strings[4].fret(), 10);
        assert!(e.strings[4].is_sounding());
    }

    /// `secs` 秒進めるあいだの、弦ごとのビブラートの上がり幅の最大 [半音]
    fn max_vibrato(e: &mut Engine, p: &Patch, secs: f32) -> [f32; NUM_STRINGS] {
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        let mut hi = [0.0f32; NUM_STRINGS];
        for _ in 0..(secs * 48_000.0 / BLOCK as f32) as usize {
            e.render(p, &mut l, &mut r);
            for (h, o) in hi.iter_mut().zip(e.vibrato_offsets()) {
                *h = h.max(o);
            }
        }
        hi
    }

    #[test]
    fn long_fretted_note_gets_auto_vibrato() {
        let p = Patch { auto_vibrato: 1.0, humanize: 0.0, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        let frets = strike(&mut e, &p, &[59], 0.8);
        let s = frets.iter().position(|f| f.is_some_and(|(fret, _)| fret > 0)).expect("fretted");
        // 弾いた直後は揺れない
        assert_eq!(max_vibrato(&mut e, &p, 0.3)[s], 0.0);
        // 伸ばすと Vibrato Depth まで上にだけ揺れる
        let hi = max_vibrato(&mut e, &p, 1.5)[s];
        assert!((hi - p.vibrato_depth).abs() < 0.03, "{hi}");
        // 離せば戻る
        e.note_off(59);
        energy(&mut e, &p, 0.2);
        assert!(e.vibrato_offsets()[s] < 1e-3);
    }

    #[test]
    fn open_strings_and_chords_need_the_wheel() {
        let p = Patch { auto_vibrato: 1.0, humanize: 0.0, ..Patch::default() };
        // 開放弦は揺れない（Mod Wheel でも）
        let mut e = Engine::new(48_000.0);
        e.set_mod_wheel(1.0);
        strike(&mut e, &p, &[40], 0.8);
        assert_eq!(max_vibrato(&mut e, &p, 1.5), [0.0; NUM_STRINGS]);
        // 和音（G のバレー）は Auto ではかからず、Mod Wheel で押さえた弦すべてが揺れる
        let mut e = Engine::new(48_000.0);
        let frets = strike(&mut e, &p, &[43, 50, 55, 59, 62, 67], 0.8);
        assert_eq!(max_vibrato(&mut e, &p, 1.5), [0.0; NUM_STRINGS]);
        e.set_mod_wheel(1.0);
        let hi = max_vibrato(&mut e, &p, 1.0);
        for s in 0..NUM_STRINGS {
            if frets[s].is_some_and(|(f, _)| f > 0) {
                assert!(hi[s] > 0.4, "string {s}: {hi:?}");
            }
        }
    }

    #[test]
    fn vibrato_changes_the_sound_only_after_the_delay() {
        let render = |auto: f32| {
            let p = Patch { auto_vibrato: auto, amp_on: false, hum: 0.0, ..Patch::default() };
            let mut e = Engine::new(48_000.0);
            strike(&mut e, &p, &[59], 0.8);
            let n = 48_000 * 2;
            let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
            e.render(&p, &mut l, &mut r);
            l
        };
        let (a, b) = (render(0.0), render(1.0));
        let diff = |from: usize, to: usize| {
            let d: f32 = a[from..to].iter().zip(&b[from..to]).map(|(x, y)| (x - y) * (x - y)).sum();
            let e: f32 = a[from..to].iter().map(|x| x * x).sum();
            d / e
        };
        assert!(diff(0, 14_000) < 1e-9, "{}", diff(0, 14_000));
        assert!(diff(72_000, 96_000) > 0.1, "{}", diff(72_000, 96_000));
    }

    /// 120 BPM で再生しながら G の和音を拍 0 で弾き、`release` 拍で離して `until` 拍まで進める。
    /// 和音の弦を最後に弾いた拍の位置を返す
    fn ghost_run(p: &Patch, transport: bool, release: f64, until: f64) -> Vec<f64> {
        let mut e = Engine::new(48_000.0);
        e.set_transport(120.0, transport.then_some(0.0));
        let spb = 0.5 * 48_000.0;
        let chord = [43, 47, 50, 55, 59, 67];
        let frets = strike(&mut e, p, &chord, 0.8);
        energy(&mut e, p, (release * 0.5) as f32);
        for n in chord {
            e.note_off(n);
        }
        let n = ((until - release) * spb) as usize;
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        e.render(p, &mut l, &mut r);
        (0..NUM_STRINGS)
            .filter(|&s| frets[s].is_some())
            .map(|s| e.last_pluck[s].map_or(-1.0, |c| c as f64 / spb))
            .collect()
    }

    /// A5（5・4・3 弦）を拍の位置を変えて `n` 回弾き、範囲の外の 6 弦と 2 弦に引っかかった回数
    fn caught(p: &Patch, n: usize) -> (usize, usize) {
        let mut e = Engine::new(48_000.0);
        let (mut low, mut high) = (0, 0);
        for i in 0..n {
            e.set_transport(120.0, Some(i as f64 * 0.5));
            let out = strike(&mut e, p, &[45, 52, 57], 0.8);
            low += out[5].is_some() as usize;
            high += out[1].is_some() as usize;
            energy(&mut e, p, 0.2);
            for n in [45, 52, 57] {
                e.note_off(n);
            }
            energy(&mut e, p, 0.05);
        }
        (low, high)
    }

    #[test]
    fn sloppy_strums_catch_neighbouring_strings() {
        let p = Patch { amp_on: false, humanize: 0.0, strum_sloppiness: 1.0, ..Patch::default() };
        let (low, high) = caught(&p, 32);
        // 1 で入り口の側（ダウンの低い側）は約 6 割、抜ける側は約 4 割
        assert!(low > 4 && high > 4 && low < 32 && high < 32, "{low} {high}");
        assert_eq!(caught(&Patch { strum_sloppiness: 0.0, ..p }, 32), (0, 0));
        // 同じ位置で弾けば同じ
        assert_eq!(caught(&p, 32), (low, high));
    }

    /// G を弾いて離し、`gap` 秒後に C を弾く。C の弦ごとに（指が着くまでの時間 [サンプル]、押さえるフレット）と、
    /// 0.3 s 後の弦ごとのフレット
    fn chord_change(p: &Patch, gap: f32) -> ([Option<(u64, u8)>; NUM_STRINGS], [u8; NUM_STRINGS]) {
        let mut e = Engine::new(48_000.0);
        let g = [43, 47, 50, 55, 59, 67];
        strike(&mut e, p, &g, 0.8);
        energy(&mut e, p, 0.3);
        for n in g {
            e.note_off(n);
        }
        if gap > 0.0 {
            energy(&mut e, p, gap);
        }
        for n in [48, 52, 55, 60, 64] {
            e.note_on(n, 0.8);
        }
        e.patch = *p;
        e.resolve();
        let late = std::array::from_fn(|s| e.pending[s].and_then(|q| q.land.map(|l| (l - q.at, q.fret))));
        energy(&mut e, p, 0.3);
        (late, std::array::from_fn(|s| e.strings[s].fret()))
    }

    #[test]
    fn changing_chords_quickly_leaves_fingers_late() {
        let p = Patch { amp_on: false, humanize: 0.0, strum_sloppiness: 1.0, ..Patch::default() };
        let (late, frets) = chord_change(&p, 0.0);
        // G → C で動く指（5 弦 3 フレット、4 弦 2 フレット、2 弦 1 フレット）のうち、低い弦ほど遅れる
        assert!(late[4].is_some() && late[3].is_some(), "{late:?}");
        assert!(late[4].unwrap().0 > late[3].unwrap().0, "{late:?}");
        // 同じ弦・同じフレットのまま（3 弦開放、1 弦は弾かない）の弦は遅れない
        assert!(late[2].is_none() && late[0].is_none(), "{late:?}");
        // 指はあとから着いて、押さえた音になる
        for s in 0..NUM_STRINGS {
            if let Some((_, fret)) = late[s] {
                assert_eq!(frets[s], fret, "string {s}");
            }
        }
        // 離してから間が空けば、指はもう着いている
        assert!(chord_change(&p, 0.3).0.iter().all(Option::is_none));
        // Sloppiness 0 なら起こらない
        assert!(chord_change(&Patch { strum_sloppiness: 0.0, ..p }, 0.0).0.iter().all(Option::is_none));
    }

    #[test]
    fn late_finger_rings_open_before_it_lands() {
        // 開放のまま弾かれた弦は、指が着くまで開放の音程で鳴る（遅れた指のある C と、Sloppiness 0 の C の出だしは違う）
        let run = |sloppiness: f32| {
            let p = Patch { amp_on: false, hum: 0.0, humanize: 0.0, strum_sloppiness: sloppiness, ..Patch::default() };
            let mut e = Engine::new(48_000.0);
            strike(&mut e, &p, &[43, 47, 50, 55, 59, 67], 0.8);
            energy(&mut e, &p, 0.3);
            for n in [43, 47, 50, 55, 59, 67] {
                e.note_off(n);
            }
            for n in [48, 52, 55, 60, 64] {
                e.note_on(n, 0.8);
            }
            let (mut l, mut r) = (vec![0.0; 9_600], vec![0.0; 9_600]);
            e.render(&p, &mut l, &mut r);
            l
        };
        let (a, b) = (run(1.0), run(0.0));
        let diff: f32 = a.iter().zip(&b).map(|(x, y)| (x - y) * (x - y)).sum();
        let total: f32 = b.iter().map(|x| x * x).sum();
        assert!(diff / total > 0.05, "{}", diff / total);
        assert!(a.iter().all(|x| x.is_finite()));
    }

    /// 先読みのある Patch を渡してから（イベントの期限は直前の render の値で決まる）、120 BPM で拍 0 から再生する
    fn lookahead_engine(p: &Patch) -> Engine {
        let mut e = Engine::new(48_000.0);
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        e.render(p, &mut l, &mut r);
        e.set_transport(120.0, Some(0.0));
        e
    }

    #[test]
    fn lookahead_only_delays_the_sound() {
        // Humanize 0 なら、先読み 10 ms の出力は 0 ms の出力をちょうど 480 サンプル遅らせたもの
        let run = |lookahead: f32| {
            let p = Patch { amp_on: false, hum: 0.0, humanize: 0.0, lookahead, ..Patch::default() };
            let mut e = lookahead_engine(&p);
            let mut out = vec![];
            for notes in [&[45u8][..], &[40, 47, 52], &[43, 47, 50, 55, 59, 67]] {
                for &n in notes {
                    e.note_on(n, 0.8);
                }
                let (mut l, mut r) = (vec![0.0; 9_600], vec![0.0; 9_600]);
                e.render(&p, &mut l, &mut r);
                out.extend(l);
                for &n in notes {
                    e.note_off(n);
                }
            }
            out
        };
        let (a, b) = (run(0.0), run(0.01));
        let err: f32 = a[..a.len() - 480].iter().zip(&b[480..]).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
        let peak = a.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(err <= peak * 1e-6, "{err} vs {peak}");
        assert!(b[..480].iter().all(|&x| x == b[0]), "音は先読みの分だけ遅れて出る");
    }

    /// 6 音を `gap` [s] ずつずらして送り、押さえたフレットを返す
    fn rolled(lookahead: f32, gap: f32) -> [Option<u8>; NUM_STRINGS] {
        let p = Patch { amp_on: false, humanize: 0.0, lookahead, ..Patch::default() };
        let mut e = lookahead_engine(&p);
        for n in [48, 52, 55, 60, 64] {
            e.note_on(n, 0.8);
            energy(&mut e, &p, gap);
        }
        energy(&mut e, &p, 0.1);
        e.held_frets()
    }

    #[test]
    fn rolled_chord_is_gathered_with_lookahead() {
        // キーボードで 8 ms ずつばらけた C は、先読み 30 ms ならそろえて弾いたときと同じフォームになる
        let together = rolled(0.03, 0.0);
        assert_eq!(rolled(0.03, 0.008), together);
        assert_eq!(together, rolled(0.0, 0.0));
        // 先読みがなければ 1 音ずつの探索になって、フォームとは違う弦になる
        assert_ne!(rolled(0.0, 0.008), together);
    }

    /// 8 分で `n` 回弾き、弾いた時刻の拍からのずれ [サンプル] を返す
    fn onsets(p: &Patch, n: usize) -> Vec<i64> {
        let mut e = lookahead_engine(p);
        let l = Engine::lookahead_samples(p.lookahead, 48_000.0) as i64;
        let step = 12_000;
        (0..n)
            .map(|_| {
                let due = e.clock as i64 + l;
                e.note_on(45, 0.7);
                energy(&mut e, p, step as f32 / 48_000.0 - 0.01);
                e.note_off(45);
                energy(&mut e, p, 0.01);
                e.last_pluck[4].unwrap() as i64 - due
            })
            .collect()
    }

    #[test]
    fn lookahead_lets_strokes_rush() {
        let p = Patch { amp_on: false, lookahead: 0.01, ..Patch::default() };
        let d = onsets(&p, 16);
        // 拍をはさんで ±2 ms（ブロックの 32 サンプルの丸めを足す）、平均はほぼ拍の上
        assert!(d.iter().any(|&x| x < 0) && d.iter().any(|&x| x > 0), "{d:?}");
        assert!(d.iter().all(|&x| (-96..=96 + 32).contains(&x)), "{d:?}");
        let mean = d.iter().sum::<i64>() as f32 / d.len() as f32;
        assert!(mean.abs() < 48.0, "{mean} {d:?}");
        // 先読みがなければ遅らせる向きだけ
        let late = onsets(&Patch { lookahead: 0.0, ..p }, 16);
        assert!(late.iter().all(|&x| x >= 0), "{late:?}");
    }

    #[test]
    fn ghost_strokes_do_not_wait_with_lookahead() {
        // 拍 0.5 の格子に入るゴーストストロークは、先読みがなければ 3 ms 待ってから、あれば格子の時刻に弾く
        let ghost_at = |lookahead: f32| {
            let p = Patch { ghost_strokes: 1.0, humanize: 0.0, amp_on: false, lookahead, ..Patch::default() };
            let mut e = lookahead_engine(&p);
            let l = Engine::lookahead_samples(lookahead, 48_000.0) as f64;
            for n in [43, 47, 50, 55, 59, 67] {
                e.note_on(n, 0.8);
            }
            energy(&mut e, &p, 0.15);
            for n in [43, 47, 50, 55, 59, 67] {
                e.note_off(n);
            }
            energy(&mut e, &p, 0.15);
            // 1 弦の最後に弾いた時刻を拍に直す
            (e.last_pluck[0].unwrap() as f64 - l - BLOCK as f64) / 24_000.0
        };
        let (late, early) = (ghost_at(0.0), ghost_at(0.01));
        assert!((0.505..0.51).contains(&late), "{late}");
        assert!((0.499..0.503).contains(&early), "{early}");
    }

    #[test]
    fn released_chord_gets_ghost_strokes_in_the_gaps() {
        let p = Patch { ghost_strokes: 1.0, humanize: 0.0, ..Patch::default() };
        // 離したあとの 8 分の裏（0.5 拍、アップ）で高い弦に当たる
        let last = ghost_run(&p, true, 0.3, 0.7);
        assert!(last.iter().any(|&b| (0.5..0.6).contains(&b)), "{last:?}");
        // 1 拍目（ダウン）では全部の弦に当たる
        let last = ghost_run(&p, true, 0.3, 1.2);
        assert!(last.iter().all(|&b| (1.0..1.1).contains(&b)), "{last:?}");
        // 1 拍より先には入れない
        let late = ghost_run(&p, true, 0.3, 2.5);
        assert_eq!(late, last);
    }

    #[test]
    fn no_ghost_strokes_when_held_stopped_or_off() {
        let p = Patch { ghost_strokes: 1.0, humanize: 0.0, ..Patch::default() };
        let quiet = |last: Vec<f64>| last.iter().all(|&b| b < 0.1);
        // 押さえたまま（腕は空振り）
        let h = ghost_run(&p, true, 1.2, 1.2); assert!(quiet(h.clone()), "{h:?}");
        // ホストが止まっている
        assert!(quiet(ghost_run(&p, false, 0.3, 1.2)));
        // Ghost Strokes 0
        assert!(quiet(ghost_run(&Patch { ghost_strokes: 0.0, ..p }, true, 0.3, 1.2)));
    }

    /// `note` を `string` で弾いて `hold` 秒待ち、離したあとの区間 [ms] ごとの RMS を、離す直前に対する dB で返す
    fn stop_profile(release_touch: f32, note: u8, string: usize, hold: f32, windows: &[(usize, usize)]) -> Vec<f32> {
        let p = Patch { release_touch, amp_on: false, hum: 0.0, humanize: 0.0, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        energy(&mut e, &p, 0.001);
        e.note_on_string(note, 0.8, Some(string));
        let n = (hold * 48_000.0) as usize;
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        e.render(&p, &mut l, &mut r);
        let pre = l[n - 1440..].iter().map(|x| x * x).sum::<f32>() / 1440.0;
        e.note_off(note);
        let m = 9600;
        let (mut l, mut r) = (vec![0.0; m], vec![0.0; m]);
        e.render(&p, &mut l, &mut r);
        windows
            .iter()
            .map(|&(a, b)| {
                let (a, b) = (a * 48, b * 48);
                10.0 * (l[a..b].iter().map(|x| x * x).sum::<f32>() / (b - a) as f32 / pre).log10()
            })
            .collect()
    }

    #[test]
    fn release_touch_stops_the_string_sooner() {
        // G2（6 弦 3 フレット）を弾いてすぐ離す: 触れたまま止めると、30〜60 ms には 10 dB 以上静か（11.5 dB）
        let plain = stop_profile(0.0, 43, 5, 0.15, &[(30, 60)])[0];
        let touch = stop_profile(1.0, 43, 5, 0.15, &[(30, 60)])[0];
        assert!(touch < plain - 10.0, "{plain} {touch}");
    }

    #[test]
    fn lifting_a_fretted_finger_makes_a_small_noise() {
        // 減衰した G2 を離すと、たわんでいた弦が浮き上がって一瞬大きくなる
        let lifted = stop_profile(1.0, 43, 5, 2.0, &[(3, 10)])[0];
        assert!(lifted > 6.0, "{lifted}");
        // 開放弦（たわみがない）と Release Touch 0 では大きくならない
        let open = stop_profile(1.0, 40, 5, 2.0, &[(3, 10)])[0];
        let plain = stop_profile(0.0, 43, 5, 2.0, &[(3, 10)])[0];
        assert!(open < 1.0 && plain < 1.0, "{open} {plain}");
    }

    #[test]
    fn idle_engine_outputs_silence() {
        let p = Patch { hum: 0.0, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        assert_eq!(energy(&mut e, &p, 0.1), 0.0);
    }

    #[test]
    fn idle_engine_hums_when_hum_is_on() {
        // 弦が鳴っていなくても、アンプにつないだギターはハムを拾う（既定の Hum 0.1 で 0.3 mV）
        let p = Patch { amp_on: false, gain: 1.0, ..Patch::default() };
        let mut e = Engine::new(48_000.0);
        energy(&mut e, &p, 0.2);
        let rms = energy(&mut e, &p, 0.2).sqrt();
        assert!((1e-4..1e-3).contains(&rms), "{rms}");
    }
}
