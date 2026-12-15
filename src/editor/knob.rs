//! 回転ノブと押しボタン（variable-piano と同じ作り）。
//!
//! 上下にドラッグで変更（Shift で細かく）、ホイールでも変更、ダブルクリックで既定値に戻す。

use std::f32::consts::PI;

use nih_plug::prelude::{BoolParam, Param, ParamSetter};
use nih_plug_egui::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};

pub const KNOB_SIZE: Vec2 = Vec2::new(66.0, 82.0);
const RADIUS: f32 = 19.0;
/// 0 の位置（左下）と、そこから時計回りに回せる角度
const START: f32 = 0.75 * PI;
const SWEEP: f32 = 1.5 * PI;
/// 全範囲を動かすのに必要なドラッグ量 [px]
const DRAG_PIXELS: f32 = 200.0;
const FINE: f32 = 0.1;
const WHEEL_STEP: f32 = 0.0015;

pub fn knob<P: Param>(ui: &mut Ui, label: &str, param: &P, setter: &ParamSetter, accent: Color32) -> egui::Response {
    let (rect, mut response) = ui.allocate_exact_size(KNOB_SIZE, Sense::click_and_drag());
    let id = response.id;

    if response.double_clicked() {
        setter.begin_set_parameter(param);
        setter.set_parameter_normalized(param, param.default_normalized_value());
        setter.end_set_parameter(param);
        response.mark_changed();
    } else {
        if response.drag_started() {
            setter.begin_set_parameter(param);
            // 段階のあるパラメータでも少しずつ動かせるよう、ドラッグ中の値は自前で持つ
            ui.data_mut(|d| d.insert_temp(id, param.unmodulated_normalized_value()));
        }
        if response.dragged() {
            let fine = ui.input(|i| i.modifiers.shift);
            let dy = response.drag_delta().y;
            let start: f32 = ui
                .data(|d| d.get_temp(id))
                .unwrap_or_else(|| param.unmodulated_normalized_value());
            let v = (start - dy / DRAG_PIXELS * if fine { FINE } else { 1.0 }).clamp(0.0, 1.0);
            ui.data_mut(|d| d.insert_temp(id, v));
            setter.set_parameter_normalized(param, v);
            response.mark_changed();
        }
        if response.drag_stopped() {
            setter.end_set_parameter(param);
        }
    }
    if response.hovered() && !response.dragged() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            let v = (param.unmodulated_normalized_value() + scroll * WHEEL_STEP).clamp(0.0, 1.0);
            setter.begin_set_parameter(param);
            setter.set_parameter_normalized(param, v);
            setter.end_set_parameter(param);
            response.mark_changed();
        }
    }

    let painter = ui.painter_at(rect);
    let center = Pos2::new(rect.center().x, rect.top() + 27.0);
    let arc = |from: f32, to: f32| -> Vec<Pos2> {
        const N: usize = 40;
        (0..=N)
            .map(|i| {
                let a = from + (to - from) * i as f32 / N as f32;
                center + RADIUS * Vec2::new(a.cos(), a.sin())
            })
            .collect()
    };
    let value = param.unmodulated_normalized_value();
    let angle = START + SWEEP * value;
    let active = response.hovered() || response.dragged();

    painter.add(Shape::line(arc(START, START + SWEEP), Stroke::new(4.0_f32, Color32::from_gray(58))));
    if value > 0.002 {
        painter.add(Shape::line(arc(START, angle), Stroke::new(4.0_f32, accent)));
    }
    painter.circle_filled(center, RADIUS - 6.0, Color32::from_gray(if active { 70 } else { 50 }));
    let dir = Vec2::new(angle.cos(), angle.sin());
    painter.line_segment(
        [center + dir * (RADIUS - 14.0), center + dir * (RADIUS - 6.0)],
        Stroke::new(2.5_f32, Color32::from_gray(235)),
    );

    painter.text(
        Pos2::new(center.x, rect.bottom() - 22.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.5),
        Color32::from_gray(if active { 255 } else { 205 }),
    );
    painter.text(
        Pos2::new(center.x, rect.bottom() - 8.0),
        Align2::CENTER_CENTER,
        param.normalized_value_to_string(value, true),
        FontId::proportional(10.5),
        if active { accent } else { Color32::from_gray(140) },
    );

    response
}

/// 入り切りの押しボタン（ノブと同じ大きさ）
pub fn toggle(ui: &mut Ui, label: &str, param: &BoolParam, setter: &ParamSetter, accent: Color32) -> egui::Response {
    let (rect, mut response) = ui.allocate_exact_size(KNOB_SIZE, Sense::click());
    if response.clicked() {
        setter.begin_set_parameter(param);
        setter.set_parameter(param, !param.value());
        setter.end_set_parameter(param);
        response.mark_changed();
    }

    let painter = ui.painter_at(rect);
    let on = param.value();
    let active = response.hovered();
    let button = Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + 27.0), Vec2::new(40.0, 22.0));
    let off = Color32::from_gray(if active { 70 } else { 50 });
    painter.rect_filled(button, 5.0, if on { accent } else { off });
    painter.text(
        button.center(),
        Align2::CENTER_CENTER,
        if on { "ON" } else { "OFF" },
        FontId::proportional(11.5),
        if on { Color32::from_gray(20) } else { Color32::from_gray(170) },
    );
    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 22.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.5),
        Color32::from_gray(if active { 255 } else { 205 }),
    );
    response
}
