//! DSP が読むパラメータのスナップショット（物理量そのものの単位で持つ）。
//!
//! `params.rs` のノブから 1 ブロックごとに作る。既定値は実物の値（docs/DESIGN.md の太字）。

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Patch {
    // --- 弦（§2, §6）---
    /// 1 弦のゲージ [m]
    pub gauge: f32,
    /// 0 = 全弦 1 弦と同じ太さ、1 = 実物のセットの比
    pub gauge_tracking: f32,
    /// 巻弦のコア比に掛ける倍率（1 = セットのまま）
    pub core_ratio: f32,
    /// スケール長 [m]
    pub scale: f32,
    /// 張力変調の強さ（0.25 = 実物、0 = なし、1 = 4 倍）
    pub tension_mod: f32,
    /// 弦の密度 [kg/m³]
    pub density: f32,
    /// ヤング率 [Pa]
    pub youngs: f32,
    /// 内部損失（0.1 = 鋼）
    pub internal_loss: f32,

    // --- 駒・ボディ・ネック（§3, §6, §8.1, §8.2）---
    /// 共振から外れたところでの駒のモビリティ [s/kg]
    pub bridge_mobility: f32,
    /// ボディの密度 [kg/m³]
    pub body_density: f32,
    /// ボディの質量の倍率
    pub body_mass: f32,
    /// ネックのヤング率 [Pa]
    pub neck_stiffness: f32,
    /// ネックの質量の倍率
    pub neck_mass: f32,
    /// 開放弦の 12 フレットでの弦とフレットの隙間 [m]
    pub action: f32,
    /// ネックのリリーフ（いちばん深いところ）[m]
    pub neck_relief: f32,
    /// サドルの曲率半径 [m]（小さいとただの固定端、大きいとジャワリ）
    pub saddle_radius: f32,
    /// サドルのヤング率 [Pa]（接触のばねと損失を決める）
    pub saddle_youngs: f32,
    /// 押弦によるシャープを 12 フレットで打ち消す割合（0 … 1）
    pub intonation: f32,

    // --- ピック（§4）---
    /// ピックの剛性 [N/m]
    pub pick_stiffness: f32,
    /// 接触幅 [m]
    pub pick_edge: f32,
    /// 弾く位置（ブリッジからの距離 / スケール長）
    pub pluck_pos: f32,
    /// ピックの角度 [rad]。0 で垂直偏波だけを揺らす
    pub pick_angle: f32,

    // --- ピックアップ（§5）---
    /// ブリッジ側 / ネック側の位置（ブリッジからの距離 / スケール長）
    pub bridge_pos: f32,
    pub neck_pos: f32,
    /// 0 = ブリッジだけ、1 = ネックだけ
    pub pickup_mix: f32,
    /// 2 つのコイルの間隔 [m]（0 = シングルコイル）
    pub coil_spacing: f32,
    /// 磁気の窓の幅 [m]
    pub aperture: f32,
    /// 水平方向の感度（0 = 垂直だけ）
    pub polar: f32,
    /// ポールピースの上面から弦までの高さ [m]
    pub pickup_height: f32,
    /// 磁石が弦を引く強さ（1 = 実物）
    pub magnet: f32,
    /// 弦の古さ（0 = 新しい弦 … 1 = 死んだ弦）
    pub string_age: f32,
    /// ハムの大きさ（1 で電圧の RMS 3 mV）
    pub hum: f32,
    /// 電源の周波数が 60 Hz（false なら 50 Hz）
    pub mains_60: bool,
    /// コイルのインダクタンス [H]
    pub inductance: f32,
    /// ケーブルの容量 [F]
    pub cable_capacitance: f32,

    // --- 演奏（§7 の一部）---
    /// ストロークの広がり（1 = 実物程度）
    pub strum_spread: f32,
    /// ストロークの雑さ（0 … 1、§7.7）: 範囲の外の弦に引っかかる確率と、コードを替えるときに指が着くまでの時間
    pub strum_sloppiness: f32,
    /// 揺らぎ全体の倍率（0 = MIDI どおり、1 = 既定、3 = 3 倍。DESIGN §7.5）
    pub humanize: f32,
    /// 0 = ローポジション、1 = ハイポジション
    pub position_preference: f32,
    /// 前の音を鳴らしたままにするため、別の弦を選ぶ傾向（0 … 1）
    pub let_ring: f32,
    /// 0 = MIDI にある音だけ、1 = コードフォームを丸ごと鳴らす
    pub shape_fidelity: f32,
    /// 単音で弦を移るとき、移る向きに弾く（エコノミーピッキング）
    pub economy_picking: bool,
    /// MIDI チャンネル 1〜6 を 1〜6 弦に割り当てる
    pub channel_strings: bool,
    /// 手のひらを駒の近くに乗せる強さ（0 … 1）
    pub palm_mute: f32,
    /// 低音を短く刻んでいたら自動で手のひらを乗せる量（0 … 1、§7.4）
    pub auto_palm_mute: f32,
    /// 手のひらの位置（駒から [m]）
    pub palm_position: f32,
    /// 自動で出すミュート音（ミュート弦・デッドノート）の量（1 = 実物程度）
    pub mute_amount: f32,
    /// 和音を離したあとの抜けた拍に、ミュートした弱いストロークを入れる確率（0 … 1、§7.7 の 2）
    pub ghost_strokes: f32,
    /// これ以下のベロシティはデッドノートにする（0 で無効）
    pub dead_note_threshold: f32,
    /// ノートオフ後に弦が止まるまでの T60 [s]
    pub release: f32,
    /// ノートオフで指を緩めて弦に触れたまま止める強さ（0 = 触れずに Release の速さで減衰させるだけ、§7.7 の 3）
    pub release_touch: f32,
    /// 押さえている音に重ねて次のノートが来たら、ピッキングせずハンマリング / プリング / スライドにする（§7.4）
    pub legato: bool,
    /// 5 フレット動くスライドにかかる時間 [s]（距離の平方根に比例）
    pub slide_time: f32,
    /// ピッチベンドの幅 [半音]
    pub bend_range: f32,
    /// 先読み [s]（0 … 0.03、§7.6）。この分だけ音を遅らせてホストに報告し、先のイベントを見て弾き方を決める
    pub lookahead: f32,
    /// 長く伸ばした単音・2 音に遅れてかけるビブラートの深さ（0 … 1、§7.5）
    pub auto_vibrato: f32,
    /// ビブラートの深さ 1（Auto Vibrato 1 か Mod Wheel いっぱい）での上がり幅 [半音]
    pub vibrato_depth: f32,
    /// ビブラートの速さ [Hz]
    pub vibrato_rate: f32,

    // --- 内蔵アンプ（§13）---
    /// false で DI のまま出す
    pub amp_on: bool,
    /// 1 段目の後ろの可変抵抗の位置（0 … 1、A カーブ）
    pub drive: f32,
    pub preamp_stages: usize,
    /// 2 段目以降のカソードのパスコン [F]
    pub cathode_cap: f32,
    pub bass: f32,
    pub middle: f32,
    pub treble: f32,
    /// 0 = Fender … 1 = Marshall
    pub stack_type: f32,
    pub master: f32,
    pub sag: f32,
    /// スピーカーの口径 [inch]
    pub speaker_size: f32,
    /// 0 = センター … 1 = コーンの端
    pub mic_position: f32,
    /// [m]
    pub mic_distance: f32,
    /// 0 = 密閉 … 1 = 開放
    pub cab_back: f32,
    /// 部屋の初期反射の量
    pub room: f32,

    // --- エフェクト（§14）---
    pub comp_on: bool,
    pub comp_sustain: f32,
    /// [s]
    pub comp_attack: f32,
    /// [倍]
    pub comp_level: f32,
    pub od_on: bool,
    pub od_drive: f32,
    pub od_tone: f32,
    /// [倍]
    pub od_level: f32,
    pub chorus_on: bool,
    /// [Hz]
    pub chorus_rate: f32,
    pub chorus_depth: f32,
    pub chorus_mix: f32,
    pub delay_on: bool,
    /// [s]（delay_sync が 0 のとき）
    pub delay_time: f32,
    /// fx::delay::SYNC_BEATS の番号（0 = 時間で決める）
    pub delay_sync: u8,
    pub delay_feedback: f32,
    /// 帰還のローパス [Hz]
    pub delay_tone: f32,
    pub delay_mix: f32,
    /// fx::reverb::SpaceKind::ALL の番号（0 = Off）
    pub reverb_type: u8,
    pub reverb_mix: f32,
    pub reverb_tail: f32,

    /// 出力の音量 [倍]
    pub gain: f32,
}

impl Default for Patch {
    fn default() -> Self {
        Self {
            gauge: 0.254e-3,
            gauge_tracking: 1.0,
            core_ratio: 1.0,
            scale: 0.648,
            tension_mod: 0.25,
            density: 7850.0,
            youngs: 200e9,
            internal_loss: 0.1,

            bridge_mobility: 1e-4,
            body_density: 500.0,
            body_mass: 1.0,
            neck_stiffness: 12e9,
            neck_mass: 1.0,
            action: 1.8e-3,
            neck_relief: 0.25e-3,
            saddle_radius: 2e-3,
            saddle_youngs: 200e9,
            intonation: 1.0,

            pick_stiffness: 2e4,
            pick_edge: 2e-3,
            pluck_pos: 0.12,
            pick_angle: 20f32.to_radians(),

            bridge_pos: 0.06,
            neck_pos: 0.25,
            pickup_mix: 0.0,
            coil_spacing: 0.0,
            aperture: 8e-3,
            polar: 0.25,
            pickup_height: 2.5e-3,
            magnet: 1.0,
            string_age: 0.0,
            hum: 0.1,
            mains_60: false,
            inductance: 3.0,
            cable_capacitance: 500e-12,

            strum_spread: 1.0,
            strum_sloppiness: 0.3,
            humanize: 1.0,
            position_preference: 0.0,
            let_ring: 0.3,
            shape_fidelity: 0.0,
            economy_picking: false,
            channel_strings: false,
            palm_mute: 0.0,
            auto_palm_mute: 0.5,
            palm_position: 0.010,
            mute_amount: 1.0,
            ghost_strokes: 0.2,
            dead_note_threshold: 0.08,
            release: 0.12,
            release_touch: 1.0,
            legato: true,
            slide_time: 0.1,
            bend_range: 2.0,
            lookahead: 0.0,
            auto_vibrato: 0.3,
            vibrato_depth: 0.5,
            vibrato_rate: 5.5,

            amp_on: true,
            drive: 0.5,
            preamp_stages: 2,
            cathode_cap: 1e-6,
            bass: 0.5,
            middle: 0.5,
            treble: 0.5,
            stack_type: 0.3,
            master: 0.4,
            sag: 0.3,
            speaker_size: 12.0,
            mic_position: 0.3,
            mic_distance: 0.05,
            cab_back: 0.0,
            room: 0.2,

            comp_on: false,
            comp_sustain: 0.5,
            comp_attack: 0.01,
            comp_level: 1.0,
            od_on: false,
            od_drive: 0.5,
            od_tone: 0.5,
            od_level: 1.0,
            chorus_on: false,
            chorus_rate: 0.8,
            chorus_depth: 0.5,
            chorus_mix: 0.5,
            delay_on: false,
            delay_time: 0.375,
            delay_sync: 0,
            delay_feedback: 0.35,
            delay_tone: 4000.0,
            delay_mix: 0.25,
            reverb_type: 0,
            reverb_mix: 0.25,
            reverb_tail: 1.0,

            gain: 1.0,
        }
    }
}

impl Patch {
    /// 弦のモード（周波数・減衰・ピックアップの重み）に効く値だけを残したもの。
    /// 弦はこれが変わったときだけ係数を計算し直す
    pub fn string_part(&self) -> Self {
        Self {
            gauge: self.gauge,
            gauge_tracking: self.gauge_tracking,
            core_ratio: self.core_ratio,
            scale: self.scale,
            density: self.density,
            youngs: self.youngs,
            internal_loss: self.internal_loss,
            // 駒の抵抗分は弦の損失に効く
            bridge_mobility: self.bridge_mobility,
            // 指板とサドルの形は接触の点と押弦の音程に効く
            action: self.action,
            neck_relief: self.neck_relief,
            saddle_radius: self.saddle_radius,
            saddle_youngs: self.saddle_youngs,
            intonation: self.intonation,
            bridge_pos: self.bridge_pos,
            neck_pos: self.neck_pos,
            pickup_mix: self.pickup_mix,
            coil_spacing: self.coil_spacing,
            aperture: self.aperture,
            polar: self.polar,
            pickup_height: self.pickup_height,
            magnet: self.magnet,
            string_age: self.string_age,
            release: self.release,
            ..Self::default()
        }
    }

    /// 駒とネックのモードに効く値だけを残したもの
    pub fn body_part(&self) -> Self {
        let d = Self::default();
        Self {
            scale: self.scale,
            bridge_mobility: self.bridge_mobility,
            body_density: self.body_density,
            body_mass: self.body_mass,
            neck_stiffness: self.neck_stiffness,
            neck_mass: self.neck_mass,
            ..d
        }
    }
}
