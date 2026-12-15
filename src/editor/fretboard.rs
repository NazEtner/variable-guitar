//! 指板の表示（docs/DESIGN.md §15）。ナット（左）から駒（右）までを実際の比で描く。
//!
//! 押さえているフレット、触れている弦、弦の大きさ、左手の位置、ピックとピックアップと手のひらの位置を見せる。
//! マウスで弾け、下の段の取っ手で位置を動かせる。

use std::f32::consts::PI;

use nih_plug::prelude::{FloatParam, Param, ParamSetter};
use nih_plug_egui::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};

use super::partials::{note_name, STRING_COLOR};
use crate::engine::EngineView;
use crate::params::VariableGuitarParams;
use crate::patch::Patch;
use crate::perform::MAX_FRET;
use crate::physics::{fret_x, string_props, NUM_STRINGS, OPEN_NOTES};
use crate::shared::{Request, SharedState};

/// 左端の、弦の名前と開放弦を弾く場所の幅 [px]
const OPEN_WIDTH: f32 = 46.0;
const RIGHT_MARGIN: f32 = 18.0;
const TOP_MARGIN: f32 = 24.0;
/// 弦の下の、フレットの番号と取っ手の段 [px]
const NUMBERS: f32 = 13.0;
const LANE: f32 = 16.0;

const WOOD: Color32 = Color32::from_rgb(52, 42, 36);
/// 左手の指が届く範囲
const REACH: Color32 = Color32::from_rgb(70, 58, 50);
const BODY: Color32 = Color32::from_rgb(34, 36, 43);
const WIRE: Color32 = Color32::from_rgb(120, 116, 108);
const INLAY: Color32 = Color32::from_rgb(84, 72, 64);
const METAL: Color32 = Color32::from_rgb(176, 176, 170);
const HELD: Color32 = Color32::from_rgb(255, 170, 80);
const MUTED: Color32 = Color32::from_rgb(200, 130, 130);
const PICK: Color32 = Color32::from_rgb(255, 170, 80);
const PICKUP: Color32 = Color32::from_rgb(150, 220, 140);
const PALM: Color32 = Color32::from_rgb(230, 160, 170);

#[derive(Default)]
pub struct FretboardState {
    /// マウスで弾いている（弦, フレット）
    pressed: Option<(usize, u8)>,
}

impl FretboardState {
    /// マウスの下の弦とフレットが変わったら鳴らす・離す。
    /// 同じ弦の上なら、次の音を前の音に重ねて送る（Auto Legato でハンマリングやスライドになる）
    fn play(&mut self, target: Option<(usize, u8)>, velocity: f32, shared: &SharedState) {
        if self.pressed == target {
            return;
        }
        let note = |(s, f): (usize, u8)| OPEN_NOTES[s] + f;
        let on = |t: (usize, u8)| Request::On { note: note(t), velocity, string: Some(t.0) };
        match (self.pressed, target) {
            (Some(old), Some(new)) if old.0 == new.0 => {
                shared.request(on(new));
                shared.request(Request::Off { note: note(old) });
            }
            (old, new) => {
                if let Some(old) = old {
                    shared.request(Request::Off { note: note(old) });
                }
                if let Some(new) = new {
                    shared.request(on(new));
                }
            }
        }
        self.pressed = target;
    }
}

struct Layout {
    rect: Rect,
    nut: f32,
    bridge: f32,
    top: f32,
    spacing: f32,
}

impl Layout {
    fn new(rect: Rect) -> Self {
        let top = rect.top() + TOP_MARGIN;
        let bottom = rect.bottom() - LANE - NUMBERS - 10.0;
        Self {
            rect,
            nut: rect.left() + OPEN_WIDTH,
            bridge: rect.right() - RIGHT_MARGIN,
            top,
            spacing: (bottom - top) / (NUM_STRINGS - 1) as f32,
        }
    }

    /// 駒からの位置（スケールに対する比）→ 画面の x
    fn x(&self, frac: f32) -> f32 {
        self.bridge - frac * (self.bridge - self.nut)
    }

    fn frac(&self, x: f32) -> f32 {
        (self.bridge - x) / (self.bridge - self.nut)
    }

    /// フレットの線の x（0 = ナット）
    fn fret(&self, fret: u8) -> f32 {
        self.x(fret_x(1.0, fret as f32))
    }

    fn string(&self, s: usize) -> f32 {
        self.top + s as f32 * self.spacing
    }

    /// 押さえる指の中心の x。開放はナットの左
    fn finger(&self, fret: u8) -> f32 {
        if fret == 0 {
            self.nut - 11.0
        } else {
            0.5 * (self.fret(fret - 1) + self.fret(fret))
        }
    }

    fn strings_rect(&self) -> Rect {
        let pad = 0.5 * self.spacing;
        Rect::from_min_max(
            Pos2::new(self.rect.left(), self.top - pad),
            Pos2::new(self.bridge, self.string(NUM_STRINGS - 1) + pad),
        )
    }

    /// 画面の位置の弦とフレット（ナットの左は開放弦。いちばん高いフレットより駒側なら None）
    fn hit(&self, pos: Pos2) -> Option<(usize, u8)> {
        if !self.strings_rect().contains(pos) {
            return None;
        }
        let s = ((pos.y - self.top) / self.spacing).round().clamp(0.0, (NUM_STRINGS - 1) as f32) as usize;
        (0..=MAX_FRET).find(|&f| pos.x <= self.fret(f)).map(|f| (s, f))
    }
}

/// 高さ `y` の弦に沿って、`shape(t)`（t = 0 が駒、1 が弦の端 `end`）[px] だけずらした線
fn curve(l: &Layout, y: f32, end: f32, points: usize, shape: impl Fn(f32) -> f32) -> Vec<Pos2> {
    (0..=points)
        .map(|i| {
            let t = i as f32 / points as f32;
            Pos2::new(l.bridge + (end - l.bridge) * t, y - shape(t))
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn fretboard(
    ui: &mut Ui,
    size: Vec2,
    params: &VariableGuitarParams,
    p: &Patch,
    setter: &ParamSetter,
    shared: &SharedState,
    view: &EngineView,
    state: &mut FretboardState,
    velocity: f32,
    mode: Option<usize>,
) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let l = Layout::new(rect);
    let strings = l.strings_rect();
    let response = ui.interact(strings, ui.id().with("strings"), Sense::click_and_drag());
    let target = if response.is_pointer_button_down_on() {
        // 指板の外へ出たら離す
        response.interact_pointer_pos().and_then(|pos| l.hit(pos))
    } else {
        None
    };
    state.play(target, velocity, shared);

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, Color32::from_rgb(20, 22, 27));
    let span = |a: f32, b: f32| Rect::from_min_max(Pos2::new(a, strings.top()), Pos2::new(b, strings.bottom()));
    let vertical = |x: f32, stroke: Stroke| {
        painter.line_segment([Pos2::new(x, strings.top()), Pos2::new(x, strings.bottom())], stroke);
    };
    let board_end = l.fret(MAX_FRET) + 6.0;
    painter.rect_filled(span(board_end, l.bridge + 8.0), 0.0, BODY);
    painter.rect_filled(span(l.nut, board_end), 0.0, WOOD);

    // 左手の位置（人差し指から 4 フレット）
    let hand = (view.hand.round() as u8).clamp(1, MAX_FRET);
    let reach = (hand + 3).min(MAX_FRET);
    painter.rect_filled(span(l.fret(hand - 1), l.fret(reach)), 0.0, REACH);

    // ポジションマークとフレット
    let mid = strings.center().y;
    for f in 1..=MAX_FRET {
        let x = l.finger(f);
        let marked = matches!(f, 3 | 5 | 7 | 9 | 12 | 15 | 17 | 19 | 21);
        if f == 12 {
            painter.circle_filled(Pos2::new(x, mid - l.spacing), 4.0, INLAY);
            painter.circle_filled(Pos2::new(x, mid + l.spacing), 4.0, INLAY);
        } else if marked {
            painter.circle_filled(Pos2::new(x, mid), 4.0, INLAY);
        }
        vertical(l.fret(f), Stroke::new(1.5_f32, WIRE));
        if marked {
            let at = Pos2::new(x, strings.bottom() + 0.5 * NUMBERS);
            painter.text(at, Align2::CENTER_CENTER, f, FontId::proportional(9.5), Color32::from_gray(120));
        }
    }
    vertical(l.nut, Stroke::new(4.0_f32, Color32::from_gray(215)));
    vertical(l.bridge, Stroke::new(4.0_f32, METAL));

    // ピックアップ（開口の幅とコイルの間隔。混ぜる割合だけ濃くする）、手のひら、弾く位置
    let px_per_m = (l.bridge - l.nut) / p.scale;
    let mix = p.pickup_mix.clamp(0.0, 1.0);
    for (pos, share) in [(p.bridge_pos, 1.0 - mix), (p.neck_pos, mix)] {
        let w = (p.aperture * px_per_m).clamp(3.0, 60.0);
        let half = 0.5 * p.coil_spacing * px_per_m;
        let coils: &[f32] = if half > 0.0 { &[-1.0, 1.0] } else { &[0.0] };
        for c in coils {
            let x = l.x(pos) + c * half;
            painter.rect_filled(span(x - 0.5 * w, x + 0.5 * w), 2.0, PICKUP.gamma_multiply(0.12 + 0.4 * share));
        }
    }
    if view.palm > 0.0 {
        let x = l.bridge - p.palm_position * px_per_m;
        let shade = PALM.gamma_multiply(0.15 + 0.5 * view.palm.min(1.0));
        painter.rect_filled(span(x - 9.0, (x + 9.0).min(rect.right())), 6.0, shade);
    }
    vertical(l.x(p.pluck_pos), Stroke::new(1.5_f32, PICK.gamma_multiply(0.7)));

    // 弦
    let hovered = response.hover_pos().and_then(|pos| l.hit(pos));
    for s in 0..NUM_STRINGS {
        let v = view.strings[s];
        let y = l.string(s);
        let props = string_props(p, s, 440.0 * 2f32.powf((OPEN_NOTES[s] as f32 - 69.0) / 12.0));
        // 太さの比は実物どおり（.010 で約 0.9 px）
        let width = (props.diameter * 3.5e3).clamp(0.6, 6.0);
        painter.line_segment([Pos2::new(l.nut, y), Pos2::new(l.bridge, y)], Stroke::new(width, METAL));
        // 鳴っている弦は、出力の大きさだけ膨らむ
        let end = if v.held && !v.touched { l.fret(v.fret) } else { l.nut };
        let amp = (v.level.max(0.0).sqrt() * 12.0).min(0.45 * l.spacing);
        if amp > 0.4 {
            for sign in [-1.0, 1.0] {
                let line = curve(&l, y, end, 24, |t| sign * amp * (PI * t).sin());
                painter.add(Shape::line(line, Stroke::new(1.2_f32, STRING_COLOR.gamma_multiply(0.8))));
            }
        }
        let label = Color32::from_gray(if v.held { 240 } else { 140 });
        let at = Pos2::new(rect.left() + 14.0, y);
        painter.text(at, Align2::CENTER_CENTER, note_name(OPEN_NOTES[s]), FontId::proportional(10.5), label);
        if v.touched {
            // 触れて止めている弦
            let c = Pos2::new(l.finger(if v.held { v.fret } else { 0 }), y);
            for d in [Vec2::new(3.5, 3.5), Vec2::new(3.5, -3.5)] {
                painter.line_segment([c - d, c + d], Stroke::new(1.8_f32, MUTED));
            }
        } else if v.held {
            let c = Pos2::new(l.finger(v.fret), y);
            if v.fret == 0 {
                painter.circle_stroke(c, 4.5, Stroke::new(1.8_f32, HELD));
            } else {
                painter.circle_filled(c, 6.0, HELD);
            }
        }
    }
    if let Some((s, f)) = hovered {
        painter.circle_stroke(Pos2::new(l.finger(f), l.string(s)), 6.5, Stroke::new(1.0_f32, Color32::from_gray(200)));
    }
    let hint = match hovered {
        Some((s, f)) => format!("string {} fret {}   {}", s + 1, f, note_name(OPEN_NOTES[s] + f)),
        None => "click to play   drag along a string to slide".to_owned(),
    };
    painter.text(
        Pos2::new(rect.right() - 10.0, rect.top() + 7.0),
        Align2::RIGHT_CENTER,
        hint,
        FontId::proportional(10.5),
        Color32::from_gray(if hovered.is_some() { 200 } else { 110 }),
    );

    // 倍音系列で選んだモードの形（最後に弾いた弦の上に）
    if let Some(n) = mode {
        let (s, fret) = view.last;
        let points = (n * 10).clamp(40, 1200);
        let line = curve(&l, l.string(s), l.fret(fret), points, |t| 8.0 * (n as f32 * PI * t).sin());
        painter.add(Shape::line(line, Stroke::new(1.5_f32, Color32::WHITE)));
    }

    // 位置を動かす取っ手
    let handle = |label: &str, param: &FloatParam, frac: f32, to_value: &dyn Fn(f32) -> f32, color: Color32| {
        let w = 7.0 * label.len() as f32 + 6.0;
        let x = l.x(frac);
        let center = Pos2::new(
            x.clamp(rect.left() + 0.5 * w, rect.right() - 0.5 * w),
            rect.bottom() - 0.5 * LANE - 2.0,
        );
        let area = Rect::from_center_size(center, Vec2::new(w, LANE - 1.0));
        let r = ui.interact(area, ui.id().with(label), Sense::click_and_drag());
        if r.double_clicked() {
            setter.begin_set_parameter(param);
            setter.set_parameter_normalized(param, param.default_normalized_value());
            setter.end_set_parameter(param);
        } else {
            if r.drag_started() {
                setter.begin_set_parameter(param);
            }
            if r.dragged() && r.drag_delta().x != 0.0 {
                if let Some(pos) = r.interact_pointer_pos() {
                    setter.set_parameter_normalized(param, param.preview_normalized(to_value(l.frac(pos.x))));
                }
            }
            if r.drag_stopped() {
                setter.end_set_parameter(param);
            }
        }
        let active = r.hovered() || r.dragged();
        if active {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        painter.line_segment(
            [Pos2::new(x, strings.bottom()), Pos2::new(x, area.top())],
            Stroke::new(1.0_f32, color.gamma_multiply(0.5)),
        );
        painter.rect_filled(area, 3.0, color.gamma_multiply(if active { 0.95 } else { 0.65 }));
        painter.text(area.center(), Align2::CENTER_CENTER, label, FontId::proportional(10.0), Color32::from_gray(10));
    };
    let same = |v: f32| v;
    handle("NECK", &params.neck_pos, p.neck_pos, &same, PICKUP);
    handle("BRIDGE", &params.bridge_pos, p.bridge_pos, &same, PICKUP);
    handle("PICK", &params.pluck_pos, p.pluck_pos, &same, PICK);
    handle("PALM", &params.palm_position, p.palm_position / p.scale, &|v| v * p.scale * 1e3, PALM);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> Layout {
        Layout::new(Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(960.0, 150.0)))
    }

    #[test]
    fn every_finger_position_hits_its_own_fret() {
        let l = layout();
        for s in 0..NUM_STRINGS {
            for f in 0..=MAX_FRET {
                assert_eq!(l.hit(Pos2::new(l.finger(f), l.string(s))), Some((s, f)));
            }
        }
        // ピックアップのあたりと、弦の外は弾けない
        assert_eq!(l.hit(Pos2::new(l.x(0.1), l.string(0))), None);
        assert_eq!(l.hit(Pos2::new(l.finger(3), l.rect.bottom() - 5.0)), None);
    }

    #[test]
    fn frets_are_spaced_like_a_real_neck() {
        let l = layout();
        assert!((l.frac(l.fret(12)) - 0.5).abs() < 1e-5);
        assert!((l.frac(l.fret(0)) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn dragging_overlaps_on_a_string_and_releases_across_strings() {
        let shared = SharedState::default();
        let mut st = FretboardState::default();
        let mut got = Vec::new();
        for target in [Some((1, 5)), Some((1, 5)), Some((1, 7)), Some((2, 7)), None] {
            st.play(target, 1.0, &shared);
            let mut now = Vec::new();
            shared.drain_requests(|r| now.push(r));
            got.push(now);
        }
        let on = |note, s| Request::On { note, velocity: 1.0, string: Some(s) };
        let off = |note| Request::Off { note };
        assert_eq!(
            got,
            vec![vec![on(64, 1)], vec![], vec![on(66, 1), off(64)], vec![off(66), on(62, 2)], vec![off(62)]]
        );
    }
}
