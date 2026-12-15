//! 倍音系列の表示（docs/DESIGN.md §15）。
//!
//! 最後に弾いた弦とフレットについて、今のノブの値での部分音を対数周波数軸に縦線で描く。
//! 線の高さは弾く位置とピックアップの重みの積 [dB] なので、2 つのコムフィルタの谷がそのまま見える。
//! 色は張力（弦らしさ）と曲げ（棒らしさ）のどちらが支配的か。細い線はコイルとケーブルの共振。

use std::f32::consts::PI;

use nih_plug_egui::egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};

use crate::excite::pluck_alpha;
use crate::patch::Patch;
use crate::physics::{self, StringProps, NUM_STRINGS, OPEN_NOTES};
use crate::pickup::{self, sinc};
use crate::string::MAX_MODES;

const F_LO: f32 = 60.0;
const F_HI: f32 = 20_000.0;
/// これより上の部分音は合成でもミュートされる
const F_MUTE: f32 = 18_000.0;
/// 線の高さの範囲の下端 [dB]（上端は 0）
const DB_LO: f32 = -40.0;
/// 共振の線の範囲 [dB]
const COIL_LO: f32 = -24.0;
const COIL_HI: f32 = 18.0;
/// マウスがこれより近い部分音を選ぶ [px]
const PICK_RADIUS: f32 = 8.0;

pub const STRING_COLOR: Color32 = Color32::from_rgb(110, 190, 255);
const BAR_COLOR: Color32 = Color32::from_rgb(255, 170, 80);
const COIL_COLOR: Color32 = Color32::from_rgb(150, 220, 140);

pub fn note_name(note: u8) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", NAMES[note as usize % 12], note as i32 / 12 - 1)
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// 押さえた弦の、今のノブの値での部分音の並び（string.rs の `update` と同じ式。ベンドと弦の古さのずれは入れない）
pub struct Series {
    props: StringProps,
    idx: usize,
    fretted: bool,
    /// 弦長 [m]
    length: f32,
    f1: f32,
    b: f32,
}

impl Series {
    pub fn new(p: &Patch, string: usize, fret: u8) -> Self {
        let idx = string.min(NUM_STRINGS - 1);
        let f_open = 440.0 * 2f32.powf((OPEN_NOTES[idx] as f32 - 69.0) / 12.0);
        let props = physics::string_props(p, idx, f_open);
        let length = physics::fret_x(p.scale, fret as f32);
        let f1 = f_open * p.scale / length * physics::fretting_ratio(p, &props, fret as f32);
        let b = props.b_open * (p.scale / length).powi(2);
        Self { props, idx, fretted: fret > 0, length, f1, b }
    }

    fn freq(&self, n: usize) -> f32 {
        self.f1 * physics::partial_ratio(n, self.b)
    }

    /// 弾く位置と接触幅の重み × ピックアップの重み（0 … 1）
    fn weight(&self, p: &Patch, n: usize) -> f32 {
        let u = n as f32 * PI;
        let pluck = (u * pluck_alpha(p, self.length)).sin() * sinc(0.5 * u * p.pick_edge / self.length);
        let heard: f32 = pickup::pickups(p)
            .iter()
            .map(|&(x, m)| if m > 0.0 { m * pickup::mode_weight(p, x, self.length, n) } else { 0.0 })
            .sum();
        (pluck * heard).abs()
    }

    /// 弦の中の損失だけで決まる T60 [s]（駒とネックに流れる分は入らない）
    fn t60(&self, p: &Patch, n: usize) -> f32 {
        6.91 / physics::decay_rate(p, &self.props, self.idx, n, self.freq(n), self.fretted)
    }
}

/// 倍音系列を描き、マウスが乗っている部分音の番号を返す
pub fn partial_view(ui: &mut Ui, size: Vec2, p: &Patch, (string, fret): (usize, u8)) -> Option<usize> {
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, Color32::from_rgb(20, 22, 27));

    let plot = Rect::from_min_max(rect.min + Vec2::new(10.0, 26.0), rect.max - Vec2::new(10.0, 18.0));
    let x_of = |f: f32| plot.left() + plot.width() * (f / F_LO).ln() / (F_HI / F_LO).ln();

    for &(f, label) in
        &[(100.0, "100"), (200.0, "200"), (500.0, "500"), (1000.0, "1k"), (2000.0, "2k"), (5000.0, "5k"), (10_000.0, "10k")]
    {
        let x = x_of(f);
        painter.line_segment(
            [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
            Stroke::new(1.0_f32, Color32::from_gray(38)),
        );
        painter.text(
            Pos2::new(x, plot.bottom() + 9.0),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(9.5),
            Color32::from_gray(110),
        );
    }
    let mute = Rect::from_min_max(Pos2::new(x_of(F_MUTE), plot.top()), plot.max);
    painter.rect_filled(mute, 0.0, Color32::from_rgba_unmultiplied(120, 40, 40, 40));

    let series = Series::new(p, string, fret);
    // 整数倍音の位置（基準）
    let mut n = 1;
    while n as f32 * series.f1 < F_HI {
        let x = x_of(n as f32 * series.f1);
        painter.line_segment(
            [Pos2::new(x, plot.bottom() - 5.0), Pos2::new(x, plot.bottom())],
            Stroke::new(1.0_f32, Color32::from_gray(80)),
        );
        n += 1;
    }

    // マウスに最も近い部分音
    let mut hovered: Option<(f32, usize)> = None;
    if let Some(pos) = response.hover_pos() {
        for n in 1..=MAX_MODES {
            let f = series.freq(n);
            if f >= F_HI {
                break;
            }
            let d = (x_of(f) - pos.x).abs();
            if d < PICK_RADIUS && hovered.is_none_or(|(best, _)| d < best) {
                hovered = Some((d, n));
            }
        }
    }
    let hovered = hovered.map(|(_, n)| n);

    for n in 1..=MAX_MODES {
        let f = series.freq(n);
        if f >= F_HI {
            break;
        }
        let db = 20.0 * series.weight(p, n).max(1e-9).log10();
        let h = ((db - DB_LO) / -DB_LO).clamp(0.0, 1.0);
        let x = x_of(f);
        let top = plot.bottom() - plot.height() * (0.02 + 0.98 * h);
        let bend = series.b * (n * n) as f32;
        let mut color = mix(STRING_COLOR, BAR_COLOR, bend / (1.0 + bend));
        if f >= F_MUTE {
            color = color.gamma_multiply(0.3);
        }
        if hovered == Some(n) {
            color = Color32::WHITE;
        }
        // 高い部分音ほど詰まるので細くする
        let gap = x_of(f + series.f1) - x;
        painter.line_segment(
            [Pos2::new(x, plot.bottom()), Pos2::new(x, top)],
            Stroke::new((gap * 0.5).clamp(0.6, 2.0), color),
        );
        if gap > 5.0 || hovered == Some(n) {
            painter.circle_filled(Pos2::new(x, top), 2.5, color);
        }
    }

    // コイルとケーブルの共振
    const POINTS: usize = 160;
    let curve = (0..=POINTS)
        .map(|i| {
            let f = F_LO * (F_HI / F_LO).powf(i as f32 / POINTS as f32);
            let db = 20.0 * pickup::rlc_gain(p, f).max(1e-9).log10();
            let y = ((db - COIL_LO) / (COIL_HI - COIL_LO)).clamp(0.0, 1.0);
            Pos2::new(x_of(f), plot.bottom() - plot.height() * y)
        })
        .collect();
    painter.add(Shape::line(curve, Stroke::new(1.2_f32, COIL_COLOR.gamma_multiply(0.7))));

    let s = &series.props;
    let info = format!(
        "{}   string {} fret {}   f1 {:.1} Hz   {:.3} mm   T {} N   B {:.1e}",
        note_name(OPEN_NOTES[series.idx] + fret),
        series.idx + 1,
        fret,
        series.f1,
        s.diameter * 1e3,
        if s.tension < 10.0 { format!("{:.2}", s.tension) } else { format!("{:.0}", s.tension) },
        series.b,
    );
    painter.text(
        rect.min + Vec2::new(10.0, 13.0),
        Align2::LEFT_CENTER,
        info,
        FontId::proportional(12.5),
        Color32::from_gray(220),
    );
    let (right, gray) = match hovered {
        Some(n) => {
            let f = series.freq(n);
            let cents = 1200.0 * (f / (n as f32 * series.f1)).log2();
            let t60 = series.t60(p, n);
            (format!("partial {n}   {f:.0} Hz   {cents:+.1} cent from harmonic   T60 {t60:.2} s (string losses only)"), 220)
        }
        None => {
            ("height: pluck x pickup position   colour: string / bar   green: coil resonance   ticks: harmonics".to_owned(), 120)
        }
    };
    painter.text(
        Pos2::new(rect.right() - 10.0, rect.top() + 13.0),
        Align2::RIGHT_CENTER,
        right,
        FontId::proportional(10.5),
        Color32::from_gray(gray),
    );
    hovered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn series_matches_the_fretted_note() {
        let p = Patch::default();
        let s = Series::new(&p, 4, 12);
        // Intonation 100 % では 12 フレットがちょうどオクターブ（A3）
        assert!((s.freq(1) / 220.0 - 1.0).abs() < 1e-3, "{}", s.freq(1));
        // 開放弦の A2 の部分音は整数倍より少し高い
        let open = Series::new(&p, 4, 0);
        assert!(open.freq(20) > 20.0 * open.freq(1));
    }

    #[test]
    fn weight_shows_the_pickup_node() {
        // 弦長の 1/10 のピックアップは 10 次を拾わない
        let p = Patch { bridge_pos: 0.1, pickup_mix: 0.0, ..Patch::default() };
        let s = Series::new(&p, 5, 0);
        assert!(s.weight(&p, 10) < 1e-3);
        assert!(s.weight(&p, 5) > 0.1);
    }
}
