//! PC のキーボードを MIDI キーボードのように使う（variable-piano と同じ並び）。弦は運指で決まる。
//!
//! FL Studio やトラッカーと同じ並び（2 オクターブ）:
//! - 下のオクターブ: Z X C V B N M が白鍵、S D G H J が黒鍵（Z = C3）
//! - 上のオクターブ: Q W E R T Y U I O P が白鍵、2 3 5 6 7 9 0 が黒鍵（Q = C4 から E5 まで）
//!
//! ← / → でオクターブを下げる / 上げる、↓ / ↑ でベロシティを下げる / 上げる。
//! （, . ; / のキーは egui-baseview が渡してこないので、下の段は M までしか使えない）
//!
//! 文字入力欄を選んでいるとき、Shift などを押しているとき、画面が選ばれていないときは鳴らさず、
//! 押さえていた音も離す（キーを離したことが届かず、音が鳴りっぱなしになるのを防ぐ）。

use nih_plug_egui::egui::{self, Key};

use super::partials::note_name;
use crate::shared::{Request, SharedState};

/// キー → 一番下の音（Z）からの半音数
const NOTE_KEYS: [(Key, u8); 29] = [
    // 下のオクターブ
    (Key::Z, 0),
    (Key::S, 1),
    (Key::X, 2),
    (Key::D, 3),
    (Key::C, 4),
    (Key::V, 5),
    (Key::G, 6),
    (Key::B, 7),
    (Key::H, 8),
    (Key::N, 9),
    (Key::J, 10),
    (Key::M, 11),
    // 上のオクターブ
    (Key::Q, 12),
    (Key::Num2, 13),
    (Key::W, 14),
    (Key::Num3, 15),
    (Key::E, 16),
    (Key::R, 17),
    (Key::Num5, 18),
    (Key::T, 19),
    (Key::Num6, 20),
    (Key::Y, 21),
    (Key::Num7, 22),
    (Key::U, 23),
    (Key::I, 24),
    (Key::Num9, 25),
    (Key::O, 26),
    (Key::Num0, 27),
    (Key::P, 28),
];
/// 一番下の音（Z キー）の範囲: C2 … C5（ギターで出せるのは E2 … D6）
const LOWEST_BASE: u8 = 36;
const HIGHEST_BASE: u8 = 72;
const DEFAULT_BASE: u8 = 48;
const DEFAULT_VELOCITY: u8 = 100;
const VELOCITY_STEP: u8 = 20;

pub struct PcKeysState {
    pub enabled: bool,
    /// Z キーで鳴る音（MIDI ノート番号）
    base: u8,
    velocity: u8,
    /// 押さえているキーと、そのとき鳴らした音（途中でオクターブを変えても、正しい音を離す）
    held: Vec<(Key, u8)>,
}

impl Default for PcKeysState {
    fn default() -> Self {
        Self { enabled: true, base: DEFAULT_BASE, velocity: DEFAULT_VELOCITY, held: Vec::new() }
    }
}

impl PcKeysState {
    /// 指板をマウスで弾くときの強さも同じ値を使う（0 … 1）
    pub fn velocity(&self) -> f32 {
        self.velocity as f32 / 127.0
    }

    fn release_all(&mut self, shared: &SharedState) {
        for (_, note) in self.held.drain(..) {
            shared.request(Request::Off { note });
        }
    }

    /// このフレームのキー入力を処理する（毎フレーム呼ぶ）
    pub fn handle(&mut self, ctx: &egui::Context, shared: &SharedState) {
        if !self.enabled {
            self.release_all(shared);
            return;
        }
        let (events, focused, modifiers, clicked) =
            ctx.input(|i| (i.events.clone(), i.focused, i.modifiers, i.pointer.any_pressed()));
        if clicked {
            // プラグインの窓は、クリックしただけではキー入力を受け取れない（Windows）。
            // egui-baseview は画面に何か起きたと伝えると窓にキーボードのフォーカスを渡すので、
            // クリックのたびにそれを伝える
            ctx.output_mut(|o| {
                o.events.push(egui::output::OutputEvent::Clicked(egui::WidgetInfo::new(egui::WidgetType::Other)))
            });
        }
        let blocked = ctx.wants_keyboard_input()
            || !focused
            || modifiers.shift
            || modifiers.ctrl
            || modifiers.alt
            || modifiers.command;
        if blocked {
            self.release_all(shared);
            return;
        }

        for event in events {
            let egui::Event::Key { key, pressed, repeat, .. } = event else {
                continue;
            };
            if let Some(&(_, offset)) = NOTE_KEYS.iter().find(|(k, _)| *k == key) {
                if pressed {
                    // キーを押し続けたときの繰り返しでは鳴らし直さない
                    if repeat || self.held.iter().any(|(k, _)| *k == key) {
                        continue;
                    }
                    let note = (self.base + offset).min(127);
                    shared.request(Request::On { note, velocity: self.velocity(), string: None });
                    self.held.push((key, note));
                } else if let Some(i) = self.held.iter().position(|(k, _)| *k == key) {
                    let (_, note) = self.held.swap_remove(i);
                    shared.request(Request::Off { note });
                }
            } else if pressed && !repeat {
                match key {
                    Key::ArrowLeft => self.base = self.base.saturating_sub(12).max(LOWEST_BASE),
                    Key::ArrowRight => self.base = (self.base + 12).min(HIGHEST_BASE),
                    Key::ArrowDown => self.velocity = self.velocity.saturating_sub(VELOCITY_STEP).max(1),
                    Key::ArrowUp => self.velocity = (self.velocity + VELOCITY_STEP).min(127),
                    _ => {}
                }
            }
        }
    }

    /// 鍵盤の上の 1 行: 入り切り・音の範囲・ベロシティ
    pub fn status(&mut self, ui: &mut egui::Ui, shared: &SharedState) {
        ui.horizontal(|ui| {
            let was = self.enabled;
            ui.checkbox(&mut self.enabled, egui::RichText::new("PC keyboard").small())
                .on_hover_text(
                    "Play with the computer keyboard after clicking this window.\n\
                     Z X C V B N M = white keys, S D G H J = black keys (lower octave)\n\
                     Q W E R T Y U I O P = white keys, 2 3 5 6 7 9 0 = black keys (upper octave)",
                );
            if was && !self.enabled {
                self.release_all(shared);
            }
            if self.enabled {
                let (low, high) = (self.base as i32, self.base as i32 + NOTE_KEYS.len() as i32 - 1);
                ui.label(
                    egui::RichText::new(format!(
                        "Z / Q rows: {} - {}    Left / Right: octave    Down / Up: velocity {}",
                        note_name(low as u8),
                        note_name(high as u8),
                        self.velocity
                    ))
                    .small()
                    .weak(),
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: Key, pressed: bool, repeat: bool) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed, repeat, modifiers: egui::Modifiers::NONE }
    }

    /// 1 フレームぶんの入力を渡して、届いた打鍵・離鍵を返す
    fn frame(ctx: &egui::Context, state: &mut PcKeysState, shared: &SharedState, events: Vec<egui::Event>, modifiers: egui::Modifiers) -> Vec<(u8, Option<f32>)> {
        let mut input = egui::RawInput { events, modifiers, focused: true, ..Default::default() };
        input.modifiers = modifiers;
        let _ = ctx.run(input, |ctx| state.handle(ctx, shared));
        let mut got = Vec::new();
        shared.drain_requests(|r| {
            got.push(match r {
                Request::On { note, velocity, string } => {
                    assert_eq!(string, None);
                    (note, Some(velocity))
                }
                Request::Off { note } => (note, None),
            })
        });
        got
    }

    #[test]
    fn keys_play_notes_and_octaves_move() {
        let ctx = egui::Context::default();
        let shared = SharedState::default();
        let mut s = PcKeysState::default();
        let none = egui::Modifiers::NONE;
        let got = frame(&ctx, &mut s, &shared, vec![key(Key::Z, true, false), key(Key::S, true, false)], none);
        assert_eq!(got.len(), 2);
        let velocity = |v: &Option<f32>| v.is_some_and(|v| (v - 100.0 / 127.0).abs() < 1e-6);
        assert!(got.iter().any(|(n, v)| *n == 48 && velocity(v)));
        assert!(got.iter().any(|(n, v)| *n == 49 && velocity(v)));
        // 押し続けの繰り返しでは鳴らし直さない
        assert!(frame(&ctx, &mut s, &shared, vec![key(Key::Z, true, true)], none).is_empty());
        // オクターブを上げてから離しても、鳴らした音を離す
        frame(&ctx, &mut s, &shared, vec![key(Key::ArrowRight, true, false), key(Key::ArrowRight, false, false)], none);
        assert_eq!(frame(&ctx, &mut s, &shared, vec![key(Key::Z, false, false)], none), vec![(48, None)]);
        // 上の段: Q は 1 オクターブ上、P は E
        let got = frame(&ctx, &mut s, &shared, vec![key(Key::Q, true, false), key(Key::P, true, false)], none);
        assert_eq!(got.len(), 2);
        assert!(got.iter().any(|(n, _)| *n == 72));
        assert!(got.iter().any(|(n, _)| *n == 60 + 28));
    }

    /// Shift を押すと、押さえていた音を離す（Shift 中の離鍵は届かないので）
    #[test]
    fn modifiers_release_held_notes() {
        let ctx = egui::Context::default();
        let shared = SharedState::default();
        let mut s = PcKeysState::default();
        frame(&ctx, &mut s, &shared, vec![key(Key::C, true, false)], egui::Modifiers::NONE);
        let got = frame(&ctx, &mut s, &shared, vec![], egui::Modifiers::SHIFT);
        assert_eq!(got, vec![(52, None)]);
        // Shift 中は鳴らさない
        assert!(frame(&ctx, &mut s, &shared, vec![key(Key::C, true, false)], egui::Modifiers::SHIFT).is_empty());
    }

    #[test]
    fn velocity_and_octave_stay_in_range() {
        let ctx = egui::Context::default();
        let shared = SharedState::default();
        let mut s = PcKeysState::default();
        let none = egui::Modifiers::NONE;
        for _ in 0..10 {
            frame(
                &ctx,
                &mut s,
                &shared,
                vec![
                    key(Key::ArrowLeft, true, false),
                    key(Key::ArrowLeft, false, false),
                    key(Key::ArrowDown, true, false),
                    key(Key::ArrowDown, false, false),
                ],
                none,
            );
        }
        assert_eq!(s.base, LOWEST_BASE);
        assert_eq!(s.velocity, 1);
        for _ in 0..10 {
            frame(
                &ctx,
                &mut s,
                &shared,
                vec![
                    key(Key::ArrowRight, true, false),
                    key(Key::ArrowRight, false, false),
                    key(Key::ArrowUp, true, false),
                    key(Key::ArrowUp, false, false),
                ],
                none,
            );
        }
        assert_eq!(s.base, HIGHEST_BASE);
        assert_eq!(s.velocity, 127);
    }
}
