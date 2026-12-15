//! ホストに見せるパラメータ（docs/DESIGN.md §2, §4, §5, §6, §7 のノブのうち、今効くもの）。
//! 桁が変わる量は対数のノブにし、表示は物理量そのもの（§0）。

use std::sync::Arc;

use nih_plug::prelude::*;
use nih_plug_egui::EguiState;

use crate::patch::Patch;

#[derive(Params)]
pub struct VariableGuitarParams {
    /// 画面の大きさ（§15）
    #[persist = "editor-state"]
    pub editor_state: Arc<EguiState>,

    // --- 弦 ---
    #[id = "gauge"]
    pub gauge: FloatParam,
    #[id = "gtrk"]
    pub gauge_tracking: FloatParam,
    #[id = "core"]
    pub core_ratio: FloatParam,
    #[id = "scale"]
    pub scale: FloatParam,
    #[id = "tmod"]
    pub tension_mod: FloatParam,
    #[id = "dens"]
    pub density: FloatParam,
    #[id = "young"]
    pub youngs: FloatParam,
    #[id = "loss"]
    pub internal_loss: FloatParam,

    // --- 駒・ボディ・ネック ---
    #[id = "bmob"]
    pub bridge_mobility: FloatParam,
    #[id = "bdens"]
    pub body_density: FloatParam,
    #[id = "bmass"]
    pub body_mass: FloatParam,
    #[id = "nstiff"]
    pub neck_stiffness: FloatParam,
    #[id = "nmass"]
    pub neck_mass: FloatParam,
    #[id = "action"]
    pub action: FloatParam,
    #[id = "relief"]
    pub neck_relief: FloatParam,
    #[id = "srad"]
    pub saddle_radius: FloatParam,
    #[id = "shard"]
    pub saddle_hardness: FloatParam,
    #[id = "inton"]
    pub intonation: FloatParam,

    // --- ピック ---
    #[id = "pstiff"]
    pub pick_stiffness: FloatParam,
    #[id = "pedge"]
    pub pick_edge: FloatParam,
    #[id = "ppos"]
    pub pluck_pos: FloatParam,
    #[id = "pangle"]
    pub pick_angle: FloatParam,

    // --- ピックアップ ---
    #[id = "bpos"]
    pub bridge_pos: FloatParam,
    #[id = "npos"]
    pub neck_pos: FloatParam,
    #[id = "pmix"]
    pub pickup_mix: FloatParam,
    #[id = "coil"]
    pub coil_spacing: FloatParam,
    #[id = "aper"]
    pub aperture: FloatParam,
    #[id = "polar"]
    pub polar: FloatParam,
    #[id = "puh"]
    pub pickup_height: FloatParam,
    #[id = "magnet"]
    pub magnet: FloatParam,
    #[id = "age"]
    pub string_age: FloatParam,
    #[id = "hum"]
    pub hum: FloatParam,
    #[id = "mains"]
    pub mains_60: BoolParam,
    #[id = "induct"]
    pub inductance: FloatParam,
    #[id = "cable"]
    pub cable: FloatParam,

    // --- 演奏 ---
    #[id = "strum"]
    pub strum_spread: FloatParam,
    #[id = "sloppy"]
    pub strum_sloppiness: FloatParam,
    #[id = "human"]
    pub humanize: FloatParam,
    #[id = "posp"]
    pub position_preference: FloatParam,
    #[id = "letring"]
    pub let_ring: FloatParam,
    #[id = "shapefid"]
    pub shape_fidelity: FloatParam,
    #[id = "economy"]
    pub economy_picking: BoolParam,
    #[id = "chstr"]
    pub channel_strings: BoolParam,
    #[id = "palm"]
    pub palm_mute: FloatParam,
    #[id = "autopalm"]
    pub auto_palm_mute: FloatParam,
    #[id = "palmpos"]
    pub palm_position: FloatParam,
    #[id = "muteamt"]
    pub mute_amount: FloatParam,
    #[id = "ghost"]
    pub ghost_strokes: FloatParam,
    #[id = "deadthr"]
    pub dead_note_threshold: FloatParam,
    #[id = "release"]
    pub release: FloatParam,
    #[id = "reltouch"]
    pub release_touch: FloatParam,
    #[id = "legato"]
    pub legato: BoolParam,
    #[id = "slidet"]
    pub slide_time: FloatParam,
    #[id = "bend"]
    pub bend_range: FloatParam,
    #[id = "lookahead"]
    pub lookahead: FloatParam,
    #[id = "autovib"]
    pub auto_vibrato: FloatParam,
    #[id = "vibdepth"]
    pub vibrato_depth: FloatParam,
    #[id = "vibrate"]
    pub vibrato_rate: FloatParam,

    // --- 内蔵アンプ ---
    #[id = "amp"]
    pub amp_on: BoolParam,
    #[id = "drive"]
    pub drive: FloatParam,
    #[id = "stages"]
    pub preamp_stages: IntParam,
    #[id = "ckcap"]
    pub cathode_cap: FloatParam,
    #[id = "bass"]
    pub bass: FloatParam,
    #[id = "middle"]
    pub middle: FloatParam,
    #[id = "treble"]
    pub treble: FloatParam,
    #[id = "stack"]
    pub stack_type: FloatParam,
    #[id = "master"]
    pub master: FloatParam,
    #[id = "sag"]
    pub sag: FloatParam,
    #[id = "spk"]
    pub speaker_size: FloatParam,
    #[id = "micpos"]
    pub mic_position: FloatParam,
    #[id = "micdist"]
    pub mic_distance: FloatParam,

    #[id = "cabback"]
    pub cab_back: FloatParam,
    #[id = "room"]
    pub room: FloatParam,

    // --- エフェクト ---
    #[id = "compon"]
    pub comp_on: BoolParam,
    #[id = "compsus"]
    pub comp_sustain: FloatParam,
    #[id = "compatk"]
    pub comp_attack: FloatParam,
    #[id = "complvl"]
    pub comp_level: FloatParam,
    #[id = "odon"]
    pub od_on: BoolParam,
    #[id = "oddrive"]
    pub od_drive: FloatParam,
    #[id = "odtone"]
    pub od_tone: FloatParam,
    #[id = "odlvl"]
    pub od_level: FloatParam,
    #[id = "choon"]
    pub chorus_on: BoolParam,
    #[id = "chorate"]
    pub chorus_rate: FloatParam,
    #[id = "chodepth"]
    pub chorus_depth: FloatParam,
    #[id = "chomix"]
    pub chorus_mix: FloatParam,
    #[id = "dlyon"]
    pub delay_on: BoolParam,
    #[id = "dlytime"]
    pub delay_time: FloatParam,
    #[id = "dlysync"]
    pub delay_sync: IntParam,
    #[id = "dlyfb"]
    pub delay_feedback: FloatParam,
    #[id = "dlytone"]
    pub delay_tone: FloatParam,
    #[id = "dlymix"]
    pub delay_mix: FloatParam,
    #[id = "rvbtype"]
    pub reverb_type: IntParam,
    #[id = "rvbmix"]
    pub reverb_mix: FloatParam,
    #[id = "rvbtail"]
    pub reverb_tail: FloatParam,

    #[id = "gain"]
    pub gain: FloatParam,
}

fn db_param(name: &str, default_db: f32, min_db: f32, max_db: f32) -> FloatParam {
    FloatParam::new(
        name,
        util::db_to_gain(default_db),
        FloatRange::Skewed {
            min: util::db_to_gain(min_db),
            max: util::db_to_gain(max_db),
            factor: FloatRange::gain_skew_factor(min_db, max_db),
        },
    )
    .with_unit(" dB")
    .with_value_to_string(formatters::v2s_f32_gain_to_db(1))
    .with_string_to_value(formatters::s2v_f32_gain_to_db())
}

/// 対数のノブ（min … max、中央付近に既定値が来るよう skew を合わせる）
fn log_param(name: &str, default: f32, min: f32, max: f32, unit: &'static str, digits: usize) -> FloatParam {
    // FloatRange::Skewed のノブ位置は  t = ((x − min)/(max − min))^skew。
    // 既定値が対数目盛りで置かれるのと同じ位置に来るよう skew を選ぶ
    let t = ((default.ln() - min.ln()) / (max.ln() - min.ln())).clamp(0.05, 0.95);
    let skew = t.ln() / ((default - min) / (max - min)).ln();
    FloatParam::new(name, default, FloatRange::Skewed { min, max, factor: skew.max(0.01) })
        .with_unit(unit)
        .with_value_to_string(formatters::v2s_f32_rounded(digits))
}

fn lin_param(name: &str, default: f32, min: f32, max: f32, unit: &'static str, digits: usize) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min, max })
        .with_unit(unit)
        .with_value_to_string(formatters::v2s_f32_rounded(digits))
}

impl Default for VariableGuitarParams {
    fn default() -> Self {
        Self {
            editor_state: crate::editor::default_state(),

            gauge: log_param("Gauge", 0.254, 0.05, 3.0, " mm", 3),
            gauge_tracking: lin_param("Gauge Tracking", 1.0, 0.0, 1.0, "", 2),
            core_ratio: lin_param("Core Ratio", 1.0, 0.3, 1.0, "", 2),
            scale: log_param("Scale", 0.648, 0.2, 2.0, " m", 3),
            tension_mod: lin_param("Tension Mod", 0.25, 0.0, 1.0, "", 2),
            density: log_param("Density", 7850.0, 100.0, 20_000.0, " kg/m³", 0),
            youngs: log_param("Young's Modulus", 200.0, 1.0, 1000.0, " GPa", 1),
            internal_loss: log_param("Internal Loss", 0.1, 0.001, 1.0, "", 3),

            bridge_mobility: log_param("Bridge Mobility", 1e-4, 1e-6, 1e-1, " s/kg", 0)
                .with_value_to_string(Arc::new(|v| format!("{v:.1e}"))),
            body_density: log_param("Body Density", 500.0, 50.0, 7850.0, " kg/m³", 0),
            body_mass: log_param("Body Mass", 1.0, 0.3, 5.0, "×", 2),
            neck_stiffness: log_param("Neck Stiffness", 12.0, 1.0, 150.0, " GPa", 1),
            neck_mass: log_param("Neck Mass", 1.0, 0.3, 5.0, "×", 2),
            action: log_param("Action", 1.8, 0.05, 10.0, " mm", 2),
            neck_relief: lin_param("Neck Relief", 0.25, 0.0, 1.0, " mm", 2),
            saddle_radius: log_param("Saddle Radius", 2.0, 0.1, 1000.0, " mm", 1),
            saddle_hardness: log_param("Saddle Hardness", 200.0, 1.0, 1000.0, " GPa", 0),
            intonation: lin_param("Intonation", 100.0, 0.0, 100.0, " %", 0),

            pick_stiffness: log_param("Pick Stiffness", 2e4, 1e3, 1e6, " N/m", 0),
            pick_edge: log_param("Pick Edge", 2.0, 0.2, 15.0, " mm", 1),
            pluck_pos: lin_param("Pluck Pos", 0.12, 0.02, 0.5, "", 3),
            pick_angle: lin_param("Pick Angle", 20.0, 0.0, 90.0, "°", 0),

            bridge_pos: lin_param("Bridge Pickup Pos", 0.06, 0.01, 0.5, "", 3),
            neck_pos: lin_param("Neck Pickup Pos", 0.25, 0.01, 0.5, "", 3),
            pickup_mix: lin_param("Pickup Mix", 0.0, 0.0, 1.0, "", 2),
            coil_spacing: lin_param("Coil Spacing", 0.0, 0.0, 50.0, " mm", 1),
            aperture: log_param("Aperture", 8.0, 0.5, 40.0, " mm", 1),
            polar: lin_param("Polar Sensitivity", 0.1, 0.0, 1.0, "", 2),
            pickup_height: log_param("Pickup Height", 2.5, 0.3, 15.0, " mm", 2),
            magnet: lin_param("Magnet Strength", 1.0, 0.0, 4.0, "", 2),
            string_age: lin_param("String Age", 0.0, 0.0, 1.0, "", 2),
            hum: lin_param("Hum", 0.1, 0.0, 1.0, "", 2),
            mains_60: BoolParam::new("Mains 60 Hz", false),
            inductance: log_param("Inductance", 3.0, 0.05, 20.0, " H", 2),
            cable: log_param("Cable Capacitance", 500.0, 50.0, 22_000.0, " pF", 0),

            strum_spread: lin_param("Strum Spread", 1.0, 0.0, 3.0, "×", 2),
            strum_sloppiness: lin_param("Strum Sloppiness", 0.3, 0.0, 1.0, "", 2),
            humanize: lin_param("Humanize", 1.0, 0.0, 3.0, "×", 2),
            position_preference: lin_param("Position Preference", 0.0, 0.0, 1.0, "", 2),
            let_ring: lin_param("Let Ring", 0.3, 0.0, 1.0, "", 2),
            shape_fidelity: lin_param("Shape Fidelity", 0.0, 0.0, 1.0, "", 2),
            economy_picking: BoolParam::new("Economy Picking", false),
            channel_strings: BoolParam::new("Channel = String", false),
            palm_mute: lin_param("Palm Mute", 0.0, 0.0, 1.0, "", 2),
            auto_palm_mute: lin_param("Auto Palm Mute", 0.5, 0.0, 1.0, "", 2),
            palm_position: lin_param("Palm Position", 10.0, 2.0, 80.0, " mm", 1),
            mute_amount: lin_param("Mute Amount", 1.0, 0.0, 2.0, "×", 2),
            ghost_strokes: lin_param("Ghost Strokes", 0.2, 0.0, 1.0, "", 2),
            dead_note_threshold: lin_param("Dead Note Threshold", 0.08, 0.0, 0.3, "", 2),
            release: log_param("Release", 0.12, 0.02, 2.0, " s", 2),
            release_touch: lin_param("Release Touch", 1.0, 0.0, 2.0, "×", 2),
            legato: BoolParam::new("Auto Legato", true),
            slide_time: log_param("Slide Time", 0.1, 0.02, 0.5, " s", 3),
            bend_range: lin_param("Bend Range", 2.0, 0.0, 12.0, " st", 0),
            lookahead: lin_param("Humanize Lookahead", 0.0, 0.0, 30.0, " ms", 1),
            auto_vibrato: lin_param("Auto Vibrato", 0.3, 0.0, 1.0, "", 2),
            vibrato_depth: lin_param("Vibrato Depth", 0.5, 0.0, 2.0, " st", 2),
            vibrato_rate: lin_param("Vibrato Rate", 5.5, 2.0, 10.0, " Hz", 1),

            amp_on: BoolParam::new("Amp", true),
            drive: lin_param("Drive", 0.5, 0.0, 1.0, "", 2),
            preamp_stages: IntParam::new("Preamp Stages", 2, IntRange::Linear { min: 1, max: 6 }),
            cathode_cap: log_param("Cathode Cap", 1.0, 0.1, 100.0, " μF", 2),
            bass: lin_param("Bass", 0.5, 0.0, 1.0, "", 2),
            middle: lin_param("Middle", 0.5, 0.0, 1.0, "", 2),
            treble: lin_param("Treble", 0.5, 0.0, 1.0, "", 2),
            stack_type: lin_param("Stack Type", 0.3, 0.0, 1.0, "", 2),
            master: lin_param("Master", 0.4, 0.0, 1.0, "", 2),
            sag: lin_param("Sag", 0.3, 0.0, 1.0, "", 2),
            speaker_size: log_param("Speaker Size", 12.0, 2.0, 40.0, " in", 1),
            mic_position: lin_param("Mic Position", 0.3, 0.0, 1.0, "", 2),
            mic_distance: log_param("Mic Distance", 0.05, 0.01, 1.0, " m", 3),

            cab_back: lin_param("Cab Back", 0.0, 0.0, 1.0, "", 2),
            room: lin_param("Room", 0.2, 0.0, 1.0, "", 2),

            comp_on: BoolParam::new("Comp", false),
            comp_sustain: lin_param("Comp Sustain", 0.5, 0.0, 1.0, "", 2),
            comp_attack: log_param("Comp Attack", 10.0, 1.0, 100.0, " ms", 1),
            comp_level: db_param("Comp Level", 0.0, -12.0, 12.0),
            od_on: BoolParam::new("Overdrive", false),
            od_drive: lin_param("OD Drive", 0.5, 0.0, 1.0, "", 2),
            od_tone: lin_param("OD Tone", 0.5, 0.0, 1.0, "", 2),
            od_level: db_param("OD Level", 0.0, -24.0, 12.0),
            chorus_on: BoolParam::new("Chorus", false),
            chorus_rate: log_param("Chorus Rate", 0.8, 0.05, 8.0, " Hz", 2),
            chorus_depth: lin_param("Chorus Depth", 0.5, 0.0, 1.0, "", 2),
            chorus_mix: lin_param("Chorus Mix", 0.5, 0.0, 1.0, "", 2),
            delay_on: BoolParam::new("Delay", false),
            delay_time: log_param("Delay Time", 375.0, 1.0, 2000.0, " ms", 0),
            delay_sync: IntParam::new("Delay Sync", 0, IntRange::Linear { min: 0, max: 5 })
                .with_value_to_string(Arc::new(|v| crate::fx::delay::SYNC_NAMES[v as usize].to_string())),
            delay_feedback: lin_param("Delay Feedback", 0.35, 0.0, 1.2, "", 2),
            delay_tone: log_param("Delay Tone", 4000.0, 500.0, 20_000.0, " Hz", 0),
            delay_mix: lin_param("Delay Mix", 0.25, 0.0, 1.0, "", 2),
            reverb_type: IntParam::new("Reverb", 0, IntRange::Linear { min: 0, max: 6 })
                .with_value_to_string(Arc::new(|v| crate::fx::reverb::SpaceKind::ALL[v as usize].name().to_string())),
            reverb_mix: lin_param("Reverb Mix", 0.25, 0.0, 1.0, "", 2),
            reverb_tail: log_param("Reverb Tail", 1.0, 0.25, 4.0, "×", 2),

            gain: FloatParam::new(
                "Gain",
                util::db_to_gain(0.0),
                FloatRange::Skewed {
                    min: util::db_to_gain(-36.0),
                    max: util::db_to_gain(12.0),
                    factor: FloatRange::gain_skew_factor(-36.0, 12.0),
                },
            )
            .with_smoother(SmoothingStyle::Logarithmic(30.0))
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_gain_to_db(1))
            .with_string_to_value(formatters::s2v_f32_gain_to_db()),
        }
    }
}

impl VariableGuitarParams {
    /// DSP が読むスナップショット。`samples` は平滑化を進めるサンプル数
    pub fn patch(&self, samples: u32) -> Patch {
        Patch { gain: self.gain.smoothed.next_step(samples), ..self.snapshot() }
    }

    /// 平滑化を進めない写し（画面はこちらを読む。平滑化を進めるのは音声スレッドだけ）
    pub fn snapshot(&self) -> Patch {
        Patch {
            gauge: self.gauge.value() * 1e-3,
            gauge_tracking: self.gauge_tracking.value(),
            core_ratio: self.core_ratio.value(),
            scale: self.scale.value(),
            tension_mod: self.tension_mod.value(),
            density: self.density.value(),
            youngs: self.youngs.value() * 1e9,
            internal_loss: self.internal_loss.value(),

            bridge_mobility: self.bridge_mobility.value(),
            body_density: self.body_density.value(),
            body_mass: self.body_mass.value(),
            neck_stiffness: self.neck_stiffness.value() * 1e9,
            neck_mass: self.neck_mass.value(),
            action: self.action.value() * 1e-3,
            neck_relief: self.neck_relief.value() * 1e-3,
            saddle_radius: self.saddle_radius.value() * 1e-3,
            saddle_youngs: self.saddle_hardness.value() * 1e9,
            intonation: self.intonation.value() * 0.01,

            pick_stiffness: self.pick_stiffness.value(),
            pick_edge: self.pick_edge.value() * 1e-3,
            pluck_pos: self.pluck_pos.value(),
            pick_angle: self.pick_angle.value().to_radians(),

            bridge_pos: self.bridge_pos.value(),
            neck_pos: self.neck_pos.value(),
            pickup_mix: self.pickup_mix.value(),
            coil_spacing: self.coil_spacing.value() * 1e-3,
            aperture: self.aperture.value() * 1e-3,
            polar: self.polar.value(),
            pickup_height: self.pickup_height.value() * 1e-3,
            magnet: self.magnet.value(),
            string_age: self.string_age.value(),
            hum: self.hum.value(),
            mains_60: self.mains_60.value(),
            inductance: self.inductance.value(),
            cable_capacitance: self.cable.value() * 1e-12,

            strum_spread: self.strum_spread.value(),
            strum_sloppiness: self.strum_sloppiness.value(),
            humanize: self.humanize.value(),
            position_preference: self.position_preference.value(),
            let_ring: self.let_ring.value(),
            shape_fidelity: self.shape_fidelity.value(),
            economy_picking: self.economy_picking.value(),
            channel_strings: self.channel_strings.value(),
            palm_mute: self.palm_mute.value(),
            auto_palm_mute: self.auto_palm_mute.value(),
            palm_position: self.palm_position.value() * 1e-3,
            mute_amount: self.mute_amount.value(),
            ghost_strokes: self.ghost_strokes.value(),
            dead_note_threshold: self.dead_note_threshold.value(),
            release: self.release.value(),
            release_touch: self.release_touch.value(),
            legato: self.legato.value(),
            slide_time: self.slide_time.value(),
            bend_range: self.bend_range.value(),
            lookahead: self.lookahead.value() * 1e-3,
            auto_vibrato: self.auto_vibrato.value(),
            vibrato_depth: self.vibrato_depth.value(),
            vibrato_rate: self.vibrato_rate.value(),

            amp_on: self.amp_on.value(),
            drive: self.drive.value(),
            preamp_stages: self.preamp_stages.value() as usize,
            cathode_cap: self.cathode_cap.value() * 1e-6,
            bass: self.bass.value(),
            middle: self.middle.value(),
            treble: self.treble.value(),
            stack_type: self.stack_type.value(),
            master: self.master.value(),
            sag: self.sag.value(),
            speaker_size: self.speaker_size.value(),
            mic_position: self.mic_position.value(),
            mic_distance: self.mic_distance.value(),

            cab_back: self.cab_back.value(),
            room: self.room.value(),

            comp_on: self.comp_on.value(),
            comp_sustain: self.comp_sustain.value(),
            comp_attack: self.comp_attack.value() * 1e-3,
            comp_level: self.comp_level.value(),
            od_on: self.od_on.value(),
            od_drive: self.od_drive.value(),
            od_tone: self.od_tone.value(),
            od_level: self.od_level.value(),
            chorus_on: self.chorus_on.value(),
            chorus_rate: self.chorus_rate.value(),
            chorus_depth: self.chorus_depth.value(),
            chorus_mix: self.chorus_mix.value(),
            delay_on: self.delay_on.value(),
            delay_time: self.delay_time.value() * 1e-3,
            delay_sync: self.delay_sync.value() as u8,
            delay_feedback: self.delay_feedback.value(),
            delay_tone: self.delay_tone.value(),
            delay_mix: self.delay_mix.value(),
            reverb_type: self.reverb_type.value() as u8,
            reverb_mix: self.reverb_mix.value(),
            reverb_tail: self.reverb_tail.value(),

            gain: self.gain.value(),
        }
    }
}
