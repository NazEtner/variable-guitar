//! ホストに見せるパラメータ（docs/DESIGN.md §2, §4, §5, §6, §7 のノブのうち、今効くもの）。
//! 桁が変わる量は対数のノブにし、表示は物理量そのもの（§0）。

use std::sync::Arc;

use nih_plug::prelude::*;

use crate::patch::Patch;

#[derive(Params)]
pub struct VariableGuitarParams {
    // --- 弦 ---
    #[id = "gauge"]
    pub gauge: FloatParam,
    #[id = "gtrk"]
    pub gauge_tracking: FloatParam,
    #[id = "core"]
    pub core_ratio: FloatParam,
    #[id = "scale"]
    pub scale: FloatParam,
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
    #[id = "induct"]
    pub inductance: FloatParam,
    #[id = "cable"]
    pub cable: FloatParam,

    // --- 演奏 ---
    #[id = "strum"]
    pub strum_spread: FloatParam,
    #[id = "posp"]
    pub position_preference: FloatParam,
    #[id = "release"]
    pub release: FloatParam,
    #[id = "bend"]
    pub bend_range: FloatParam,

    // --- 内蔵アンプ ---
    #[id = "amp"]
    pub amp_on: BoolParam,
    #[id = "drive"]
    pub drive: FloatParam,
    #[id = "stages"]
    pub preamp_stages: IntParam,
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

    #[id = "gain"]
    pub gain: FloatParam,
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
            gauge: log_param("Gauge", 0.254, 0.05, 3.0, " mm", 3),
            gauge_tracking: lin_param("Gauge Tracking", 1.0, 0.0, 1.0, "", 2),
            core_ratio: lin_param("Core Ratio", 1.0, 0.3, 1.0, "", 2),
            scale: log_param("Scale", 0.648, 0.2, 2.0, " m", 3),
            density: log_param("Density", 7850.0, 100.0, 20_000.0, " kg/m³", 0),
            youngs: log_param("Young's Modulus", 200.0, 1.0, 1000.0, " GPa", 1),
            internal_loss: log_param("Internal Loss", 0.1, 0.001, 1.0, "", 3),

            bridge_mobility: log_param("Bridge Mobility", 1e-4, 1e-6, 1e-1, " s/kg", 0)
                .with_value_to_string(Arc::new(|v| format!("{v:.1e}"))),
            body_density: log_param("Body Density", 500.0, 50.0, 7850.0, " kg/m³", 0),
            body_mass: log_param("Body Mass", 1.0, 0.3, 5.0, "×", 2),
            neck_stiffness: log_param("Neck Stiffness", 12.0, 1.0, 150.0, " GPa", 1),
            neck_mass: log_param("Neck Mass", 1.0, 0.3, 5.0, "×", 2),

            pick_stiffness: log_param("Pick Stiffness", 2e4, 1e3, 1e6, " N/m", 0),
            pick_edge: log_param("Pick Edge", 2.0, 0.2, 15.0, " mm", 1),
            pluck_pos: lin_param("Pluck Pos", 0.12, 0.02, 0.5, "", 3),
            pick_angle: lin_param("Pick Angle", 20.0, 0.0, 90.0, "°", 0),

            bridge_pos: lin_param("Bridge Pickup Pos", 0.06, 0.01, 0.5, "", 3),
            neck_pos: lin_param("Neck Pickup Pos", 0.25, 0.01, 0.5, "", 3),
            pickup_mix: lin_param("Pickup Mix", 0.0, 0.0, 1.0, "", 2),
            coil_spacing: lin_param("Coil Spacing", 0.0, 0.0, 50.0, " mm", 1),
            aperture: log_param("Aperture", 8.0, 0.5, 40.0, " mm", 1),
            polar: lin_param("Polar Sensitivity", 0.25, 0.0, 1.0, "", 2),
            inductance: log_param("Inductance", 3.0, 0.05, 20.0, " H", 2),
            cable: log_param("Cable Capacitance", 500.0, 50.0, 22_000.0, " pF", 0),

            strum_spread: lin_param("Strum Spread", 1.0, 0.0, 3.0, "×", 2),
            position_preference: lin_param("Position Preference", 0.0, 0.0, 1.0, "", 2),
            release: log_param("Release", 0.12, 0.02, 2.0, " s", 2),
            bend_range: lin_param("Bend Range", 2.0, 0.0, 12.0, " st", 0),

            amp_on: BoolParam::new("Amp", true),
            drive: lin_param("Drive", 0.5, 0.0, 1.0, "", 2),
            preamp_stages: IntParam::new("Preamp Stages", 2, IntRange::Linear { min: 1, max: 6 }),
            bass: lin_param("Bass", 0.5, 0.0, 1.0, "", 2),
            middle: lin_param("Middle", 0.5, 0.0, 1.0, "", 2),
            treble: lin_param("Treble", 0.5, 0.0, 1.0, "", 2),
            stack_type: lin_param("Stack Type", 0.3, 0.0, 1.0, "", 2),
            master: lin_param("Master", 0.4, 0.0, 1.0, "", 2),
            sag: lin_param("Sag", 0.3, 0.0, 1.0, "", 2),
            speaker_size: log_param("Speaker Size", 12.0, 2.0, 40.0, " in", 1),
            mic_position: lin_param("Mic Position", 0.3, 0.0, 1.0, "", 2),
            mic_distance: log_param("Mic Distance", 0.05, 0.01, 1.0, " m", 3),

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
        Patch {
            gauge: self.gauge.value() * 1e-3,
            gauge_tracking: self.gauge_tracking.value(),
            core_ratio: self.core_ratio.value(),
            scale: self.scale.value(),
            density: self.density.value(),
            youngs: self.youngs.value() * 1e9,
            internal_loss: self.internal_loss.value(),

            bridge_mobility: self.bridge_mobility.value(),
            body_density: self.body_density.value(),
            body_mass: self.body_mass.value(),
            neck_stiffness: self.neck_stiffness.value() * 1e9,
            neck_mass: self.neck_mass.value(),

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
            inductance: self.inductance.value(),
            cable_capacitance: self.cable.value() * 1e-12,

            strum_spread: self.strum_spread.value(),
            position_preference: self.position_preference.value(),
            release: self.release.value(),
            bend_range: self.bend_range.value(),

            amp_on: self.amp_on.value(),
            drive: self.drive.value(),
            preamp_stages: self.preamp_stages.value() as usize,
            bass: self.bass.value(),
            middle: self.middle.value(),
            treble: self.treble.value(),
            stack_type: self.stack_type.value(),
            master: self.master.value(),
            sag: self.sag.value(),
            speaker_size: self.speaker_size.value(),
            mic_position: self.mic_position.value(),
            mic_distance: self.mic_distance.value(),

            gain: self.gain.smoothed.next_step(samples),
        }
    }
}
