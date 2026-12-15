//! Variable Guitar — 弦・ピック・ピックアップを実物の値から物理的にありえない値まで
//! 連続的に変えられるエレキギター音源。設計は docs/DESIGN.md を参照。
//!
//! 今は §10 の 1〜4・6 と 7 の大半（弦・ピック・ピックアップ、駒とネックを通した結合、
//! 運指・コードフォームの辞書・ストローク、ミュート・レガート・ビブラート・先読み）と、内蔵アンプ・エフェクト。

// DSP のループは同じ添字で複数の配列（SoA）を読み書きするので、添字のループのほうが読みやすい
#![allow(clippy::needless_range_loop)]

pub mod amp;
pub mod body;
pub mod editor;
pub mod engine;
pub mod fx;
pub mod excite;
pub mod params;
pub mod patch;
pub mod perform;
pub mod physics;
pub mod pickup;
pub mod shared;
pub mod string;
pub mod util;

use std::num::NonZeroU32;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use nih_plug::prelude::*;

use engine::{Engine, BLOCK};
use params::VariableGuitarParams;
use shared::{Request, SharedState};

/// 画面のピークメーターの減り方 [s]
const PEAK_DECAY: f32 = 0.2;

pub struct VariableGuitar {
    params: Arc<VariableGuitarParams>,
    engine: Engine,
    /// 画面とのやりとり（§15）
    shared: Arc<SharedState>,
    /// ホストに報告している遅延 [サンプル]
    latency: u32,
    sample_rate: f32,
}

impl Default for VariableGuitar {
    fn default() -> Self {
        Self {
            params: Arc::new(VariableGuitarParams::default()),
            engine: Engine::new(48_000.0),
            shared: Arc::new(SharedState::default()),
            latency: 0,
            sample_rate: 48_000.0,
        }
    }
}

impl VariableGuitar {
    /// 内蔵アンプとオーバードライブのオーバーサンプリングの分と、先読み（§7.6）の分の遅延（DAW に補償してもらう）
    fn total_latency(&self) -> u32 {
        let on = |b: bool| if b { amp::oversample::LATENCY } else { 0 };
        let lookahead = Engine::lookahead_samples(self.params.lookahead.value() * 1e-3, self.sample_rate) as u32;
        on(self.params.amp_on.value()) + on(self.params.od_on.value()) + lookahead
    }

    fn handle_event(&mut self, event: NoteEvent<()>) {
        match event {
            NoteEvent::NoteOn { note, velocity, channel, .. } => {
                if velocity > 0.0 {
                    self.engine.note_on_channel(note, velocity, channel);
                } else {
                    self.engine.note_off(note);
                }
            }
            NoteEvent::NoteOff { note, .. } => self.engine.note_off(note),
            NoteEvent::MidiPitchBend { value, .. } => self.engine.set_pitch_bend(value * 2.0 - 1.0),
            NoteEvent::MidiCC { cc, value, .. } => match cc {
                engine::PALM_MUTE_CC => self.engine.set_palm_mute(value),
                engine::MOD_WHEEL_CC => self.engine.set_mod_wheel(value),
                120 => self.engine.reset(),
                123 => self.engine.all_notes_off(),
                _ => {}
            },
            _ => {}
        }
    }
}

impl Plugin for VariableGuitar {
    const NAME: &'static str = "Variable Guitar";
    const VENDOR: &'static str = "variable-guitar";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: None,
        main_output_channels: NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];

    const MIDI_INPUT: MidiConfig = MidiConfig::MidiCCs;
    const SAMPLE_ACCURATE_AUTOMATION: bool = false;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        editor::create(self.params.clone(), self.shared.clone())
    }

    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        context: &mut impl InitContext<Self>,
    ) -> bool {
        self.sample_rate = buffer_config.sample_rate;
        self.engine = Engine::new(buffer_config.sample_rate);
        self.latency = self.total_latency();
        context.set_latency_samples(self.latency);
        true
    }

    fn reset(&mut self) {
        self.engine.reset();
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        let latency = self.total_latency();
        if latency != self.latency {
            self.latency = latency;
            context.set_latency_samples(latency);
        }

        // ストロークの振り子（§7.3）は拍の位置で向きを決める。止まっているあいだは拍の位置を渡さない
        let transport = context.transport();
        let beat = if transport.playing { transport.pos_beats() } else { None };
        let bpm = transport.tempo.unwrap_or(120.0) as f32;
        self.engine.set_transport(bpm, beat);

        // 画面で弾かれた音
        let engine = &mut self.engine;
        self.shared.drain_requests(|r| match r {
            Request::On { note, velocity, string } => engine.note_on_string(note, velocity, string),
            Request::Off { note } => engine.note_off(note),
        });

        let num_samples = buffer.samples();
        let output = buffer.as_slice();
        let (left, right) = output.split_at_mut(1);
        let (left, right) = (&mut *left[0], &mut *right[0]);

        let mut next_event = context.next_event();
        let mut start = 0;
        while start < num_samples {
            let mut end = (start + BLOCK).min(num_samples);
            // このブロックの頭までのイベントを処理し、途中にあるイベントでブロックを切る
            while let Some(event) = next_event {
                let t = event.timing() as usize;
                if t <= start {
                    self.handle_event(event);
                    next_event = context.next_event();
                } else {
                    if t < end {
                        end = t;
                    }
                    break;
                }
            }

            let patch = self.params.patch((end - start) as u32);
            self.engine.render(&patch, &mut left[start..end], &mut right[start..end]);
            start = end;
        }

        let peak = left.iter().chain(right.iter()).fold(0f32, |m, x| m.max(x.abs()));
        let fade = (-(num_samples as f32) / (PEAK_DECAY * self.sample_rate)).exp();
        self.shared.peak.store(peak.max(self.shared.peak.load(Ordering::Relaxed) * fade), Ordering::Relaxed);
        self.shared.set_view(&self.engine.view());

        ProcessStatus::KeepAlive
    }
}

impl ClapPlugin for VariableGuitar {
    const CLAP_ID: &'static str = "com.variable-guitar.variable-guitar";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("Modal electric guitar whose strings, pick and pickups morph beyond real values");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::Instrument, ClapFeature::Synthesizer, ClapFeature::Stereo];
}

impl Vst3Plugin for VariableGuitar {
    const VST3_CLASS_ID: [u8; 16] = *b"VariableGuitarV1";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Instrument, Vst3SubCategory::Synth];
}

nih_export_clap!(VariableGuitar);
nih_export_vst3!(VariableGuitar);
