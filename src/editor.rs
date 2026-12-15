//! プラグインの画面（egui、docs/DESIGN.md §15）。
//!
//! 上から: 見出しとメーター、倍音系列、指板、ノブ（3 つのタブ）、PC のキーボードの行。

pub mod edits;
pub mod fretboard;
pub mod knob;
pub mod partials;
pub mod pc_keys;

use std::sync::atomic::Ordering;
use std::sync::Arc;

use nih_plug::prelude::*;
use nih_plug_egui::egui::{self, Align2, Color32, FontId, Pos2, Rect, Vec2};
use nih_plug_egui::{create_egui_editor, widgets::ParamSlider, EguiState};

use crate::engine::EngineView;
use crate::params::VariableGuitarParams;
use crate::shared::SharedState;
use edits::Edits;
use fretboard::FretboardState;
use knob::{knob, toggle};
use pc_keys::PcKeysState;

pub const WIDTH: u32 = 1000;
pub const HEIGHT: u32 = 740;
const PARTIALS_HEIGHT: f32 = 130.0;
const FRETBOARD_HEIGHT: f32 = 156.0;

const BACKGROUND: Color32 = Color32::from_rgb(28, 30, 36);
const PANEL: Color32 = Color32::from_rgb(38, 41, 49);
const BLUE: Color32 = Color32::from_rgb(110, 190, 255);
const ORANGE: Color32 = Color32::from_rgb(255, 170, 80);
const GREEN: Color32 = Color32::from_rgb(150, 220, 140);
const PURPLE: Color32 = Color32::from_rgb(220, 140, 230);
const TEAL: Color32 = Color32::from_rgb(120, 220, 200);
const SAND: Color32 = Color32::from_rgb(230, 200, 120);
const ROSE: Color32 = Color32::from_rgb(255, 120, 140);
const INDIGO: Color32 = Color32::from_rgb(140, 160, 255);

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Tab {
    #[default]
    Guitar,
    Playing,
    AmpFx,
}

#[derive(Default)]
struct EditorState {
    tab: Tab,
    board: FretboardState,
    pc_keys: PcKeysState,
    edits: Edits,
}

pub fn default_state() -> Arc<EguiState> {
    EguiState::from_size(WIDTH, HEIGHT)
}

pub fn create(params: Arc<VariableGuitarParams>, shared: Arc<SharedState>) -> Option<Box<dyn Editor>> {
    create_egui_editor(
        params.editor_state.clone(),
        EditorState::default(),
        |ctx, _| ctx.set_visuals(egui::Visuals::dark()),
        move |ctx, setter, state| {
            update(ctx, &params, &shared, setter.raw_context, state);
            // メーターと指板の表示を動かし続ける
            ctx.request_repaint();
        },
    )
}

/// 1 フレーム分の処理。操作は `Edits` を通してホストに渡す
fn update(
    ctx: &egui::Context,
    params: &VariableGuitarParams,
    shared: &SharedState,
    host: &dyn GuiContext,
    state: &mut EditorState,
) {
    let now = ctx.input(|i| i.time);
    let mut edits = std::mem::take(&mut state.edits);
    edits.finish(host, now, |param| unsafe { param.unmodulated_normalized_value() });
    draw(ctx, params, shared, &ParamSetter::new(&edits.recorder), state);
    edits.send(host, now);
    state.edits = edits;
}

/// 1 フレーム分の画面
fn draw(
    ctx: &egui::Context,
    params: &VariableGuitarParams,
    shared: &SharedState,
    setter: &ParamSetter,
    state: &mut EditorState,
) {
    state.pc_keys.handle(ctx, shared);
    egui::CentralPanel::default()
        .frame(egui::Frame::default().fill(BACKGROUND).inner_margin(12.0))
        .show(ctx, |ui| {
            let p = params.snapshot();
            let view = shared.view();
            header(ui, params, setter, shared, &view);
            let width = ui.available_width();
            let mode = partials::partial_view(ui, Vec2::new(width, PARTIALS_HEIGHT), &p, view.last);
            let size = Vec2::new(width, FRETBOARD_HEIGHT);
            let velocity = state.pc_keys.velocity();
            fretboard::fretboard(ui, size, params, &p, setter, shared, &view, &mut state.board, velocity, mode);
            tabs(ui, &mut state.tab);
            match state.tab {
                Tab::Guitar => guitar(ui, params, setter),
                Tab::Playing => playing(ui, params, setter),
                Tab::AmpFx => amp_fx(ui, params, setter),
            }
            // タブを替えても動かないよう、下にそろえる
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| state.pc_keys.status(ui, shared));
        });
}

fn tabs(ui: &mut egui::Ui, tab: &mut Tab) {
    ui.horizontal(|ui| {
        for (t, name) in [(Tab::Guitar, "Guitar"), (Tab::Playing, "Playing"), (Tab::AmpFx, "Amp & FX")] {
            if ui.selectable_label(*tab == t, egui::RichText::new(name).size(12.5)).clicked() {
                *tab = t;
            }
        }
    });
}

fn guitar(ui: &mut egui::Ui, p: &VariableGuitarParams, set: &ParamSetter) {
    ui.horizontal(|ui| {
        group(ui, "STRINGS", BLUE, |ui| {
            knob(ui, "Gauge", &p.gauge, set, BLUE)
                .on_hover_text("Diameter of the 1st string. The pitch stays: the tension follows");
            knob(ui, "Tracking", &p.gauge_tracking, set, BLUE)
                .on_hover_text("0 = all strings as thin as the 1st, 1 = a real string set");
            knob(ui, "Core Ratio", &p.core_ratio, set, BLUE)
                .on_hover_text("Core of the wound strings relative to a real set");
            knob(ui, "Scale", &p.scale, set, BLUE);
            knob(ui, "Density", &p.density, set, BLUE).on_hover_text("Nylon 1150, steel 7850, tungsten 19300");
            knob(ui, "Young's", &p.youngs, set, BLUE).on_hover_text("Nylon 4, steel 200");
            knob(ui, "Loss", &p.internal_loss, set, BLUE)
                .on_hover_text("Internal loss: how fast the high partials die");
            knob(ui, "Age", &p.string_age, set, BLUE).on_hover_text("0 = new strings, 1 = dead strings");
            knob(ui, "Tension Mod", &p.tension_mod, set, BLUE).on_hover_text("Pitch glide of hard notes (0.25 = real)");
        });
        group(ui, "PICK", ORANGE, |ui| {
            knob(ui, "Stiffness", &p.pick_stiffness, set, ORANGE).on_hover_text("From a fingertip to thick metal");
            knob(ui, "Edge", &p.pick_edge, set, ORANGE).on_hover_text("Width of the contact with the string");
            knob(ui, "Position", &p.pluck_pos, set, ORANGE).on_hover_text("From the bridge, as a fraction of the scale");
            knob(ui, "Angle", &p.pick_angle, set, ORANGE)
                .on_hover_text("0 = parallel to the fretboard, 90 = into the body");
        });
    });
    ui.horizontal(|ui| {
        group(ui, "FRETS & SADDLE", TEAL, |ui| {
            knob(ui, "Action", &p.action, set, TEAL).on_hover_text("String height at the 12th fret. Low action buzzes");
            knob(ui, "Relief", &p.neck_relief, set, TEAL).on_hover_text("Forward bow of the neck");
            knob(ui, "Saddle R", &p.saddle_radius, set, TEAL)
                .on_hover_text("Saddle radius: 2 mm = normal, 1 m = flat (sitar-like jawari)");
            knob(ui, "Saddle Hard", &p.saddle_hardness, set, TEAL);
            knob(ui, "Intonation", &p.intonation, set, TEAL);
        });
        group(ui, "BODY & NECK", PURPLE, |ui| {
            knob(ui, "Bridge Mob", &p.bridge_mobility, set, PURPLE)
                .on_hover_text("Bridge mobility: 1e-6 = rigid, 1e-4 = solid body, 1e-1 = floating or acoustic");
            knob(ui, "Body Dens", &p.body_density, set, PURPLE).on_hover_text("Balsa 50, alder 500, steel 7850");
            knob(ui, "Body Mass", &p.body_mass, set, PURPLE);
            knob(ui, "Neck Stiff", &p.neck_stiffness, set, PURPLE);
            knob(ui, "Neck Mass", &p.neck_mass, set, PURPLE);
        });
        group(ui, "HUM", SAND, |ui| {
            knob(ui, "Hum", &p.hum, set, SAND)
                .on_hover_text("Mains hum picked up by the coil. A humbucker cancels most of it");
            toggle(ui, "60 Hz", &p.mains_60, set, SAND).on_hover_text("Off = 50 Hz mains");
        });
    });
    group(ui, "PICKUPS", GREEN, |ui| {
        knob(ui, "Bridge Pos", &p.bridge_pos, set, GREEN);
        knob(ui, "Neck Pos", &p.neck_pos, set, GREEN);
        knob(ui, "Mix", &p.pickup_mix, set, GREEN).on_hover_text("0 = bridge, 1 = neck");
        knob(ui, "Height", &p.pickup_height, set, GREEN)
            .on_hover_text("Distance to the strings. Closer is more nonlinear");
        knob(ui, "Magnet", &p.magnet, set, GREEN).on_hover_text("Magnetic pull on the strings");
        knob(ui, "Polar", &p.polar, set, GREEN).on_hover_text("How much of the horizontal motion is picked up");
        knob(ui, "Aperture", &p.aperture, set, GREEN).on_hover_text("Width of the magnetic window");
        knob(ui, "Coil Space", &p.coil_spacing, set, GREEN).on_hover_text("0 = single coil, 18 mm = humbucker");
        knob(ui, "Inductance", &p.inductance, set, GREEN);
        knob(ui, "Cable Cap", &p.cable, set, GREEN).on_hover_text("Cable capacitance: more is darker");
    });
}

fn playing(ui: &mut egui::Ui, p: &VariableGuitarParams, set: &ParamSetter) {
    ui.horizontal(|ui| {
        group(ui, "FINGERING", BLUE, |ui| {
            knob(ui, "Position", &p.position_preference, set, BLUE)
                .on_hover_text("Preferred hand position: 0 = low, 1 = high");
            knob(ui, "Let Ring", &p.let_ring, set, BLUE).on_hover_text("Avoid strings that are still ringing");
            knob(ui, "Shape Fid.", &p.shape_fidelity, set, BLUE)
                .on_hover_text("Shape Fidelity: 0 = only the MIDI notes, 1 = the whole chord form");
            toggle(ui, "Ch = String", &p.channel_strings, set, BLUE)
                .on_hover_text("MIDI channels 1-6 select strings 1-6");
            knob(ui, "Bend", &p.bend_range, set, BLUE).on_hover_text("Pitch bend range");
        });
        group(ui, "LEGATO", TEAL, |ui| {
            toggle(ui, "Auto Legato", &p.legato, set, TEAL)
                .on_hover_text("Overlapping single notes on one string become hammer-ons, pull-offs and slides");
            knob(ui, "Slide Time", &p.slide_time, set, TEAL).on_hover_text("Time to slide 5 frets");
        });
        group(ui, "VIBRATO", PURPLE, |ui| {
            knob(ui, "Auto", &p.auto_vibrato, set, PURPLE)
                .on_hover_text("Delayed vibrato on long notes. The mod wheel adds more");
            knob(ui, "Depth", &p.vibrato_depth, set, PURPLE);
            knob(ui, "Rate", &p.vibrato_rate, set, PURPLE);
        });
    });
    ui.horizontal(|ui| {
        group(ui, "STRUMMING", ORANGE, |ui| {
            knob(ui, "Spread", &p.strum_spread, set, ORANGE).on_hover_text("Time between the strings of a strum");
            knob(ui, "Sloppiness", &p.strum_sloppiness, set, ORANGE)
                .on_hover_text("Catches neighbouring strings, fingers land late on chord changes");
            knob(ui, "Ghost", &p.ghost_strokes, set, ORANGE)
                .on_hover_text("Muted strokes in the gaps of a pattern while the host plays");
            toggle(ui, "Economy", &p.economy_picking, set, ORANGE)
                .on_hover_text("Economy picking: sweep in the direction of the string change");
        });
        group(ui, "HUMANIZE", SAND, |ui| {
            knob(ui, "Humanize", &p.humanize, set, SAND).on_hover_text("Timing, force and position variations");
            knob(ui, "Lookahead", &p.lookahead, set, SAND)
                .on_hover_text("Delays the sound (reported to the host) to gather rolled chords and rush strokes");
        });
    });
    group(ui, "MUTING", ROSE, |ui| {
        knob(ui, "Palm Mute", &p.palm_mute, set, ROSE).on_hover_text("Also CC 20");
        knob(ui, "Auto Palm", &p.auto_palm_mute, set, ROSE).on_hover_text("Puts the palm down on short low chugs");
        knob(ui, "Palm Pos", &p.palm_position, set, ROSE).on_hover_text("Distance from the bridge");
        knob(ui, "Mute Amt", &p.mute_amount, set, ROSE).on_hover_text("Level of muted strings and dead notes");
        knob(ui, "Dead Below", &p.dead_note_threshold, set, ROSE)
            .on_hover_text("Notes at or below this velocity are dead notes (0 = off)");
        knob(ui, "Release", &p.release, set, ROSE);
        knob(ui, "Rel. Touch", &p.release_touch, set, ROSE)
            .on_hover_text("How firmly the fingers stop a released string");
    });
}

fn amp_fx(ui: &mut egui::Ui, p: &VariableGuitarParams, set: &ParamSetter) {
    group(ui, "AMP", ORANGE, |ui| {
        toggle(ui, "Amp", &p.amp_on, set, ORANGE).on_hover_text("Off = the direct signal of the pickups");
        knob(ui, "Drive", &p.drive, set, ORANGE);
        knob(ui, "Stages", &p.preamp_stages, set, ORANGE).on_hover_text("Number of 12AX7 stages");
        knob(ui, "Cath. Cap", &p.cathode_cap, set, ORANGE)
            .on_hover_text("Smaller keeps the bass tight when distorted");
        knob(ui, "Bass", &p.bass, set, ORANGE);
        knob(ui, "Middle", &p.middle, set, ORANGE);
        knob(ui, "Treble", &p.treble, set, ORANGE);
        knob(ui, "Stack", &p.stack_type, set, ORANGE).on_hover_text("Tone stack: 0 = Fender, 1 = Marshall");
        knob(ui, "Master", &p.master, set, ORANGE).on_hover_text("Level into the power amp");
        knob(ui, "Sag", &p.sag, set, ORANGE).on_hover_text("Weakness of the power supply");
    });
    ui.horizontal(|ui| {
        group(ui, "CABINET", SAND, |ui| {
            knob(ui, "Speaker", &p.speaker_size, set, SAND);
            knob(ui, "Mic Pos", &p.mic_position, set, SAND).on_hover_text("0 = centre of the cone, 1 = edge");
            knob(ui, "Mic Dist", &p.mic_distance, set, SAND);
            knob(ui, "Open Back", &p.cab_back, set, SAND).on_hover_text("0 = closed, 1 = open");
            knob(ui, "Room", &p.room, set, SAND);
        });
        group(ui, "COMPRESSOR", TEAL, |ui| {
            toggle(ui, "Comp", &p.comp_on, set, TEAL);
            knob(ui, "Sustain", &p.comp_sustain, set, TEAL);
            knob(ui, "Attack", &p.comp_attack, set, TEAL);
            knob(ui, "Level", &p.comp_level, set, TEAL);
        });
        group(ui, "OVERDRIVE", GREEN, |ui| {
            toggle(ui, "OD", &p.od_on, set, GREEN);
            knob(ui, "Drive", &p.od_drive, set, GREEN);
            knob(ui, "Tone", &p.od_tone, set, GREEN);
            knob(ui, "Level", &p.od_level, set, GREEN);
        });
    });
    ui.horizontal(|ui| {
        group(ui, "CHORUS", BLUE, |ui| {
            toggle(ui, "Chorus", &p.chorus_on, set, BLUE);
            knob(ui, "Rate", &p.chorus_rate, set, BLUE);
            knob(ui, "Depth", &p.chorus_depth, set, BLUE);
            knob(ui, "Mix", &p.chorus_mix, set, BLUE);
        });
        group(ui, "DELAY", PURPLE, |ui| {
            toggle(ui, "Delay", &p.delay_on, set, PURPLE);
            knob(ui, "Time", &p.delay_time, set, PURPLE).on_hover_text("Used when Sync is off");
            knob(ui, "Sync", &p.delay_sync, set, PURPLE);
            knob(ui, "Feedback", &p.delay_feedback, set, PURPLE);
            knob(ui, "Tone", &p.delay_tone, set, PURPLE);
            knob(ui, "Mix", &p.delay_mix, set, PURPLE);
        });
        group(ui, "REVERB", INDIGO, |ui| {
            knob(ui, "Type", &p.reverb_type, set, INDIGO);
            knob(ui, "Mix", &p.reverb_mix, set, INDIGO);
            knob(ui, "Tail", &p.reverb_tail, set, INDIGO);
        });
    });
}

fn group(ui: &mut egui::Ui, title: &str, color: Color32, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::default()
        .fill(PANEL)
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.label(egui::RichText::new(title).color(color).size(11.0).strong());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    add(ui);
                });
            });
        });
}

/// 押さえているフォーム。6 弦から順に、フレットか x
fn shape_text(view: &EngineView) -> Option<String> {
    if view.strings.iter().all(|s| !s.held) {
        return None;
    }
    let frets: Vec<String> =
        view.strings.iter().rev().map(|s| if s.held { s.fret.to_string() } else { "x".to_owned() }).collect();
    Some(frets.join(" "))
}

fn header(
    ui: &mut egui::Ui,
    params: &VariableGuitarParams,
    setter: &ParamSetter,
    shared: &SharedState,
    view: &EngineView,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        "VARIABLE GUITAR",
        FontId::proportional(20.0),
        Color32::from_gray(240),
    );
    if let Some(shape) = shape_text(view) {
        let at = rect.left_center() + Vec2::new(210.0, 0.0);
        painter.text(at, Align2::LEFT_CENTER, shape, FontId::monospace(15.0), ORANGE);
    }

    // ピークメーター
    let meter = Rect::from_min_size(Pos2::new(rect.right() - 180.0, rect.center().y - 6.0), Vec2::new(180.0, 12.0));
    painter.rect_filled(meter, 3.0, Color32::from_gray(18));
    let db = util::gain_to_db(shared.peak.load(Ordering::Relaxed)).max(-60.0);
    let fill = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    let color = if db > -0.5 {
        Color32::from_rgb(240, 80, 70)
    } else if db > -6.0 {
        Color32::from_rgb(240, 200, 80)
    } else {
        Color32::from_rgb(110, 200, 120)
    };
    painter.rect_filled(Rect::from_min_size(meter.min, Vec2::new(meter.width() * fill, meter.height())), 3.0, color);
    painter.text(
        meter.left_center() - Vec2::new(8.0, 0.0),
        Align2::RIGHT_CENTER,
        if db > -60.0 { format!("{db:5.1} dB") } else { "  -inf dB".to_owned() },
        FontId::monospace(11.0),
        Color32::from_gray(170),
    );

    let gain = Rect::from_min_size(Pos2::new(meter.left() - 290.0, rect.top() + 3.0), Vec2::new(200.0, 20.0));
    painter.text(
        gain.left_center() - Vec2::new(6.0, 0.0),
        Align2::RIGHT_CENTER,
        "Gain",
        FontId::proportional(11.5),
        Color32::from_gray(205),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(gain), |ui| {
        ui.add(ParamSlider::for_param(&params.gain, setter).with_width(110.0));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::StringView;
    use crate::shared::Request;
    use std::sync::Mutex;

    /// ホストの代わり。パラメータを動かす要求を記録する
    #[derive(Default)]
    struct FakeHost {
        begun: Mutex<Vec<ParamPtr>>,
        set: Mutex<Vec<(ParamPtr, f32)>>,
    }

    impl GuiContext for FakeHost {
        fn plugin_api(&self) -> PluginApi {
            PluginApi::Standalone
        }
        fn request_resize(&self) -> bool {
            false
        }
        unsafe fn raw_begin_set_parameter(&self, param: ParamPtr) {
            self.begun.lock().unwrap().push(param);
        }
        unsafe fn raw_set_parameter_normalized(&self, param: ParamPtr, normalized: f32) {
            assert!(self.begun.lock().unwrap().contains(&param), "set outside begin/end");
            self.set.lock().unwrap().push((param, normalized));
        }
        unsafe fn raw_end_set_parameter(&self, param: ParamPtr) {
            self.begun.lock().unwrap().retain(|p| *p != param);
        }
        fn get_state(&self) -> PluginState {
            unimplemented!()
        }
        fn set_state(&self, _: PluginState) {}
    }

    /// 窓なしで画面を動かし、マウスで触る
    struct Rig {
        ctx: egui::Context,
        host: FakeHost,
        params: VariableGuitarParams,
        shared: SharedState,
        state: EditorState,
        time: f64,
    }

    impl Rig {
        fn new() -> Self {
            let mut rig = Self {
                ctx: egui::Context::default(),
                host: FakeHost::default(),
                params: VariableGuitarParams::default(),
                shared: SharedState::default(),
                state: EditorState::default(),
                time: 0.0,
            };
            rig.frame(vec![]);
            rig
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            self.time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(WIDTH as f32, HEIGHT as f32))),
                time: Some(self.time),
                focused: true,
                events,
                ..Default::default()
            };
            let Self { ctx, host, params, shared, state, .. } = self;
            ctx.run(input, |ctx| update(ctx, params, shared, host, state))
        }

        fn to(&mut self, pos: Pos2) {
            self.frame(vec![egui::Event::PointerMoved(pos)]);
        }

        fn button(&mut self, pos: Pos2, pressed: bool) {
            let button = egui::PointerButton::Primary;
            self.frame(vec![egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE }]);
        }

        fn click(&mut self, pos: Pos2) {
            self.to(pos);
            self.button(pos, true);
            self.button(pos, false);
            self.time += 1.0;
        }

        /// 画面に出ている文字の真ん中の位置
        fn find(&mut self, text: &str) -> Pos2 {
            let out = self.frame(vec![]);
            let hit = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect().center()),
                _ => None,
            });
            hit.unwrap_or_else(|| panic!("{text} is not on the screen"))
        }

        fn requests(&self) -> Vec<Request> {
            let mut got = Vec::new();
            self.shared.drain_requests(|r| got.push(r));
            got
        }

        fn last_set(&mut self) -> Option<(ParamPtr, f32)> {
            // このホストは値を届けないので、操作の終わりは待ちきれずに送られる
            self.time += 1.0;
            self.frame(vec![]);
            assert!(self.host.begun.lock().unwrap().is_empty(), "begin without end");
            self.host.set.lock().unwrap().last().copied()
        }
    }

    #[test]
    fn clicking_the_fretboard_plays_that_string_and_fret() {
        let mut rig = Rig::new();
        // 5 フレットの番号の列の、5 弦（A2）の高さ → D3
        let pos = Pos2::new(rig.find("5").x, rig.find("A2").y);
        rig.to(pos);
        assert!(rig.requests().is_empty());
        rig.button(pos, true);
        let got = rig.requests();
        assert!(matches!(got[..], [Request::On { note: 50, string: Some(4), .. }]), "{got:?}");
        // 押したまま 7 フレットへ: 前の音に重ねて次の音を送る
        let next = Pos2::new(rig.find("7").x, pos.y);
        rig.to(next);
        let got = rig.requests();
        assert!(matches!(got[..], [Request::On { note: 52, string: Some(4), .. }, Request::Off { note: 50 }]), "{got:?}");
        rig.button(next, false);
        assert_eq!(rig.requests(), vec![Request::Off { note: 52 }]);
    }

    #[test]
    fn handles_move_the_pickup_and_double_click_resets() {
        let mut rig = Rig::new();
        let (pick, neck) = (rig.find("PICK"), rig.find("NECK"));
        rig.to(pick);
        rig.button(pick, true);
        for i in 1..=4 {
            rig.to(pick + (neck - pick) * (i as f32 / 4.0));
        }
        rig.button(neck, false);
        let (param, value) = rig.last_set().unwrap();
        assert_eq!(param, rig.params.pluck_pos.as_ptr());
        // ネックのピックアップ（0.25）の上まで動かした
        assert!((rig.params.pluck_pos.preview_plain(value) - 0.25).abs() < 2e-3, "{value}");
        assert!(rig.requests().is_empty());

        let pos = rig.find("PICK");
        for pressed in [true, false, true, false] {
            rig.button(pos, pressed);
        }
        assert_eq!(rig.last_set(), Some((param, rig.params.pluck_pos.default_normalized_value())));
    }

    #[test]
    fn tabs_knobs_and_toggles_work() {
        let mut rig = Rig::new();
        let gauge = rig.find("Gauge") - Vec2::new(0.0, 33.0);
        rig.to(gauge);
        rig.button(gauge, true);
        rig.to(gauge - Vec2::new(0.0, 20.0));
        rig.button(gauge - Vec2::new(0.0, 20.0), false);
        let (param, value) = rig.last_set().unwrap();
        assert_eq!(param, rig.params.gauge.as_ptr());
        assert!(value > rig.params.gauge.default_normalized_value());

        let tab = rig.find("Playing");
        rig.click(tab);
        assert!(rig.state.tab == Tab::Playing);
        let legato = rig.find("Auto Legato") - Vec2::new(0.0, 33.0);
        rig.click(legato);
        assert_eq!(rig.last_set(), Some((rig.params.legato.as_ptr(), 0.0)));
        let tab = rig.find("Amp & FX");
        rig.click(tab);
        rig.find("OVERDRIVE");
    }

    /// Gain 以外の全部のパラメータが、どこかのタブのノブかボタンで動かせる
    #[test]
    fn every_parameter_can_be_changed() {
        let mut rig = Rig::new();
        let mut touched = std::collections::HashSet::new();
        for tab in [Tab::Guitar, Tab::Playing, Tab::AmpFx] {
            rig.state.tab = tab;
            rig.frame(vec![]);
            let out = rig.frame(vec![]);
            let labels: Vec<Pos2> = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.visual_bounding_rect().center()),
                    _ => None,
                })
                .filter(|pos| pos.y > 355.0 && pos.y < 700.0)
                .collect();
            for at in labels {
                let pos = at - Vec2::new(0.0, 33.0);
                // ボタンはクリック、ノブは上下のドラッグで動く
                for dy in [0.0, 60.0, -60.0] {
                    rig.state.tab = tab;
                    rig.host.set.lock().unwrap().clear();
                    rig.to(pos);
                    rig.button(pos, true);
                    if dy != 0.0 {
                        rig.to(pos + Vec2::new(0.0, dy));
                    }
                    rig.button(pos + Vec2::new(0.0, dy), false);
                    rig.time += 1.0;
                    if let Some((param, _)) = rig.last_set() {
                        touched.insert(param);
                    }
                }
            }
        }
        let missing: Vec<String> = rig
            .params
            .param_map()
            .into_iter()
            .filter(|(id, param, _)| id != "gain" && !touched.contains(param))
            .map(|(id, _, _)| id)
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    /// どのタブでも、ノブが窓からはみ出さず、PC のキーボードの行と重ならない
    #[test]
    fn every_tab_fits_in_the_window() {
        let mut rig = Rig::new();
        for tab in [Tab::Guitar, Tab::Playing, Tab::AmpFx] {
            rig.state.tab = tab;
            let keys = rig.find("PC keyboard");
            let out = rig.frame(vec![]);
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    let r = t.visual_bounding_rect();
                    assert!(r.right() < WIDTH as f32 && r.bottom() < HEIGHT as f32, "{} {r:?}", t.galley.text());
                    assert!(r.bottom() < keys.y - 5.0 || r.top() > keys.y - 10.0, "{} {r:?}", t.galley.text());
                }
            }
        }
    }

    #[test]
    fn shape_is_written_from_the_low_string() {
        let mut v = EngineView::default();
        assert_eq!(shape_text(&v), None);
        // C: x 3 2 0 1 0
        for (s, fret) in [(0, 0), (1, 1), (2, 0), (3, 2), (4, 3)] {
            v.strings[s] = StringView { fret, held: true, ..StringView::default() };
        }
        assert_eq!(shape_text(&v).as_deref(), Some("x 3 2 0 1 0"));
    }
}
