//! コードフォームの辞書と照合（docs/DESIGN.md §7.2）。
//!
//! 同時に 3 音以上来たら、鳴る音の集合どうしを比べて「いちばん近い一般的なフォーム」を選ぶ。
//! コード名は判定しない。辞書は初期化のときに作り（チューニングを変えたら作り直す）、
//! 照合はオーディオスレッドで割り当てなしに行う。

use crate::physics::{NUM_STRINGS, OPEN_NOTES};

use super::MAX_FRET;

/// 弾かない弦
pub const MUTED: u8 = u8::MAX;
/// 同時に扱うノートの最大数
pub const MAX_NOTES: usize = 16;

/// 照合の距離がこれを超えたら、フォームを使わず 1 音ずつの探索（§7.1）に戻る
const MAX_DISTANCE: f32 = 3.0;
/// 最低音: 一致しないが音名は同じ / 音名も違う
const BASS_OCTAVE: f32 = 1.0;
const BASS_WRONG: f32 = 4.0;
/// MIDI にあってフォームにない音: オクターブ違いならある / 音名もない（重い）
const MISSING_OCTAVE: f32 = 0.4;
const MISSING: f32 = 2.5;
/// フォームにあって MIDI にない音: 音名は MIDI にある（オクターブの重複、軽い）/ 音名もない（中）
const EXTRA_DOUBLING: f32 = 0.15;
const EXTRA: f32 = 1.2;
/// よく使われる度合い（0 … 1）に掛ける得点
const WEIGHT_SCORE: f32 = 0.8;
/// 手の移動 1 フレットあたりのコスト
const MOVE_COST: f32 = 0.12;
/// 前と同じ型のまま平行移動できるときの得点
const SAME_SHAPE_SCORE: f32 = 0.4;
/// 好みのポジションから 1 フレット離れるごとのコスト
const PREFERENCE_COST: f32 = 0.04;
/// 移動フォームを置く最も高い位置（人差し指のフレット）
const MAX_BASE: u8 = 15;
/// 押さえていない弦を足すときに、人差し指より手前・先に届く範囲 [フレット]
const REACH_BELOW: f32 = 1.0;
const REACH_ABOVE: f32 = 4.0;

/// 6 弦 → 1 弦の順に書いたフォーム（`x` は弾かない弦）と、よく使われる度合い
const OPEN_FORMS: &[(&str, f32)] = &[
    // C 系
    ("x32010", 1.0), ("x32310", 0.7), ("x32000", 0.6), ("x32030", 0.5), ("332010", 0.4),
    // A 系
    ("x02220", 1.0), ("x02210", 1.0), ("x02020", 0.8), ("x02010", 0.8), ("x02120", 0.6),
    ("x02200", 0.5), ("x02230", 0.5), ("x02213", 0.3),
    // G 系
    ("320003", 1.0), ("320033", 0.8), ("320001", 0.8), ("320002", 0.4), ("x20003", 0.4),
    // E 系
    ("022100", 1.0), ("022000", 1.0), ("020100", 0.8), ("022030", 0.6), ("020000", 0.7),
    ("021100", 0.5), ("022200", 0.5),
    // D 系
    ("xx0232", 1.0), ("xx0231", 1.0), ("xx0212", 0.8), ("xx0222", 0.6), ("xx0211", 0.7),
    ("xx0230", 0.5), ("xx0233", 0.5), ("200232", 0.4),
    // F・B（開放弦を含む定番）
    ("xx3211", 0.6), ("xx3210", 0.6), ("x21202", 0.8),
    // 開放弦のパワーコード
    ("022xxx", 0.9), ("x022xx", 0.9), ("xx023x", 0.6),
];

/// 移動フォーム: 数字は人差し指のフレットからのずれ（0 = セーハ）
const MOVABLE_FORMS: &[(&str, f32)] = &[
    // 6 弦ルートのバレー（E 型）
    ("022100", 1.0), ("022000", 0.9), ("020100", 0.7), ("020000", 0.7), ("021100", 0.4),
    ("022200", 0.4),
    // 5 弦ルートのバレー（A 型）
    ("x02220", 1.0), ("x02210", 0.9), ("x02020", 0.7), ("x02010", 0.7), ("x02120", 0.6),
    ("x02200", 0.4), ("x02230", 0.4),
    // 4 弦ルート（D 型）
    ("xx0232", 0.5), ("xx0231", 0.5), ("xx0212", 0.4),
    // パワーコード
    ("022xxx", 1.0), ("x022xx", 1.0), ("xx022x", 0.6), ("02xxxx", 0.5), ("x02xxx", 0.5),
];

/// トライアドとセブンスの音程（根音から [半音]）
const TRIADS: &[([u8; 3], f32)] = &[
    ([0, 4, 7], 0.5), ([0, 3, 7], 0.5), ([0, 3, 6], 0.3), ([0, 4, 8], 0.3), ([0, 5, 7], 0.3),
];
const SEVENTHS: &[([u8; 4], f32)] = &[
    ([0, 4, 7, 11], 0.4), ([0, 4, 7, 10], 0.4), ([0, 3, 7, 10], 0.4), ([0, 3, 6, 10], 0.3),
    ([0, 3, 6, 9], 0.3), ([0, 4, 7, 9], 0.3), ([0, 3, 7, 9], 0.3),
];
/// 隣り合う弦のトライアド・セブンスで、押さえる範囲 [フレット]
const VOICING_SPAN: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Form {
    /// 弦ごとのフレット（弦 0 = 1 弦。MUTED は弾かない弦）
    pub frets: [u8; NUM_STRINGS],
    /// よく使われる度合い（0 … 1）
    pub weight: f32,
    /// 元の型。平行移動したものどうしは同じ値
    pub template: u16,
    /// 人差し指のフレット
    pub hand: f32,
}

impl Form {
    fn new(frets: [u8; NUM_STRINGS], weight: f32, template: u16) -> Self {
        let hand = frets.iter().filter(|&&f| f != MUTED && f > 0).min().map_or(1.0, |&f| f as f32);
        Self { frets, weight, template, hand }
    }

    pub fn note(&self, s: usize) -> Option<u8> {
        (self.frets[s] != MUTED).then(|| OPEN_NOTES[s] + self.frets[s])
    }

    fn lowest(&self) -> Option<u8> {
        (0..NUM_STRINGS).filter_map(|s| self.note(s)).min()
    }
}

/// フォームの弦に割り当てた 1 音
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Voice {
    pub fret: u8,
    /// この弦を止める MIDI ノート（ノートオフで離す）
    pub owner: u8,
    pub velocity: f32,
}

pub struct ChordBook {
    forms: Vec<Form>,
}

impl Default for ChordBook {
    fn default() -> Self {
        Self::new()
    }
}

/// "x32010" → 弦 0 = 1 弦の順のフレット（`base` を足す）
fn parse(shape: &str, base: u8) -> [u8; NUM_STRINGS] {
    let mut frets = [MUTED; NUM_STRINGS];
    for (i, c) in shape.chars().enumerate() {
        if let Some(d) = c.to_digit(10) {
            frets[NUM_STRINGS - 1 - i] = base + d as u8;
        }
    }
    frets
}

fn pitch_class_set(notes: impl Iterator<Item = u8>) -> u16 {
    notes.fold(0, |m, n| m | 1 << (n % 12))
}

/// 音の集合が、どれかの根音から見て `intervals` の形になっているか
fn has_quality(mask: u16, intervals: &[u8]) -> bool {
    (0..12u8).any(|r| pitch_class_set(intervals.iter().map(|i| r + i)) == mask)
}

impl ChordBook {
    pub fn new() -> Self {
        let mut forms = vec![];
        let mut template = 0u16;
        for &(shape, w) in OPEN_FORMS {
            forms.push(Form::new(parse(shape, 0), w, template));
            template += 1;
        }
        for &(shape, w) in MOVABLE_FORMS {
            let top = shape.chars().filter_map(|c| c.to_digit(10)).max().unwrap_or(0) as u8;
            for base in 1..=MAX_BASE.min(MAX_FRET - top) {
                forms.push(Form::new(parse(shape, base), w, template));
            }
            template += 1;
        }
        // 隣り合う 3 弦・4 弦のトライアドとセブンス（ドロップ 2 などの定番の形はここに入る）
        Self::add_voicings(&mut forms, &mut template, 3, &|m| {
            TRIADS.iter().find(|(q, _)| has_quality(m, q)).map(|&(_, w)| w)
        });
        Self::add_voicings(&mut forms, &mut template, 4, &|m| {
            SEVENTHS.iter().find(|(q, _)| has_quality(m, q)).map(|&(_, w)| w)
        });
        Self { forms }
    }

    /// `width` 本の隣り合う弦で、`VOICING_SPAN` フレット以内に押さえられる形をすべて並べ、
    /// `quality` が重みを返したものだけ残す。押さえ方の形（最低フレットからのずれ）ごとに型を分ける
    fn add_voicings(
        forms: &mut Vec<Form>,
        template: &mut u16,
        width: usize,
        quality: &dyn Fn(u16) -> Option<f32>,
    ) {
        let combos = (VOICING_SPAN as u32 + 1).pow(width as u32);
        for low in 0..=NUM_STRINGS - width {
            for rel in 0..combos {
                let offsets: Vec<u8> = (0..width)
                    .map(|i| ((rel / (VOICING_SPAN as u32 + 1).pow(i as u32)) % (VOICING_SPAN as u32 + 1)) as u8)
                    .collect();
                // 最低フレットが base になるものだけ（同じ形を重複させない）
                if !offsets.contains(&0) {
                    continue;
                }
                for base in 0..=MAX_BASE {
                    let mut frets = [MUTED; NUM_STRINGS];
                    for (i, &o) in offsets.iter().enumerate() {
                        frets[low + i] = base + o;
                    }
                    let notes = (low..low + width).map(|s| OPEN_NOTES[s] + frets[s]);
                    let mask = pitch_class_set(notes.clone());
                    if mask.count_ones() as usize != width {
                        continue;
                    }
                    if let Some(w) = quality(mask) {
                        forms.push(Form::new(frets, w, *template));
                    }
                }
                *template += 1;
            }
        }
    }

    pub fn len(&self) -> usize {
        self.forms.len()
    }

    pub fn is_empty(&self) -> bool {
        self.forms.is_empty()
    }

    /// 音の集合どうしの距離（§7.2 の照合の 1 と 2）。`notes` は昇順で重複なし
    fn distance(form: &Form, notes: &[u8], mask: u16) -> f32 {
        let Some(low) = form.lowest() else { return f32::INFINITY };
        let mut d = if low == notes[0] {
            0.0
        } else if low % 12 == notes[0] % 12 {
            BASS_OCTAVE
        } else {
            BASS_WRONG
        };
        let form_mask = pitch_class_set((0..NUM_STRINGS).filter_map(|s| form.note(s)));
        for &n in notes {
            if !(0..NUM_STRINGS).any(|s| form.note(s) == Some(n)) {
                d += if form_mask & 1 << (n % 12) != 0 { MISSING_OCTAVE } else { MISSING };
            }
        }
        for s in 0..NUM_STRINGS {
            if let Some(f) = form.note(s) {
                if !notes.contains(&f) {
                    d += if mask & 1 << (f % 12) != 0 { EXTRA_DOUBLING } else { EXTRA };
                }
            }
        }
        d
    }

    /// いちばん近いフォーム。距離が閾値を超えたら None（1 音ずつの探索に戻る）。
    /// `notes` は昇順で重複なし、`hand` は今の人差し指のフレット、
    /// `last` は直前の和音で使った型、`preference` は Position Preference（0 … 1）
    pub fn best(&self, notes: &[u8], hand: f32, last: Option<u16>, preference: f32) -> Option<&Form> {
        if notes.is_empty() {
            return None;
        }
        let mask = pitch_class_set(notes.iter().copied());
        let preferred = 1.0 + preference * 11.0;
        let mut best: Option<(f32, &Form)> = None;
        for form in &self.forms {
            let d = Self::distance(form, notes, mask);
            if d > MAX_DISTANCE {
                continue;
            }
            let mut cost = d - WEIGHT_SCORE * form.weight
                + MOVE_COST * (form.hand - hand).abs()
                + PREFERENCE_COST * (form.hand - preferred).abs();
            if last == Some(form.template) {
                cost -= SAME_SHAPE_SCORE;
            }
            if best.is_none_or(|(c, _)| cost < c) {
                best = Some((cost, form));
            }
        }
        best.map(|(_, f)| f)
    }
}

/// フォームの弦に MIDI のノートを割り当てる（§7.2 の Shape Fidelity）。
///
/// - フォームの音と一致する MIDI のノートは、その弦とフレットで弾く
/// - フォームにない MIDI のノートは、空いている弦のうち手の届く範囲で鳴らす。
///   届かなければオクターブを動かし、それでも無理なら落とす
/// - フォームにあって MIDI にない弦は、Shape Fidelity が 1/3 を超えるとオクターブの重複を、
///   2/3 を超えるとそれ以外の音も鳴らす（1 でフォームを丸ごと鳴らす）
pub fn voice(form: &Form, notes: &[(u8, f32)], fidelity: f32) -> [Option<Voice>; NUM_STRINGS] {
    let mut out = [None; NUM_STRINGS];
    let n = notes.len().min(MAX_NOTES);
    let notes = &notes[..n];
    let mut placed = [false; MAX_NOTES];
    for s in 0..NUM_STRINGS {
        let Some(f) = form.note(s) else { continue };
        if let Some(i) = (0..n).find(|&i| !placed[i] && notes[i].0 == f) {
            placed[i] = true;
            out[s] = Some(Voice { fret: form.frets[s], owner: f, velocity: notes[i].1 });
        }
    }
    for i in 0..n {
        if placed[i] {
            continue;
        }
        let (note, velocity) = notes[i];
        let mut best: Option<(f32, usize, u8)> = None;
        for s in 0..NUM_STRINGS {
            if out[s].is_some() {
                continue;
            }
            for (shift, penalty) in [(0i16, 0.0), (-12, 2.0), (12, 2.0), (-24, 4.0), (24, 4.0)] {
                let target = note as i16 + shift;
                let fret = target - OPEN_NOTES[s] as i16;
                if !(0..=MAX_FRET as i16).contains(&fret) {
                    continue;
                }
                let f = fret as f32;
                if fret > 0 && (f < form.hand - REACH_BELOW || f > form.hand + REACH_ABOVE) {
                    continue;
                }
                // フォームで押さえる弦を別の音に変えるより、フォームで弾かない弦を使うほうが楽
                let cost = penalty + if form.frets[s] != MUTED { 0.5 } else { 0.0 };
                if best.is_none_or(|(c, _, _)| cost < c) {
                    best = Some((cost, s, fret as u8));
                }
            }
        }
        if let Some((_, s, fret)) = best {
            placed[i] = true;
            out[s] = Some(Voice { fret, owner: note, velocity });
        }
    }

    if n > 0 && fidelity > 0.0 {
        let mask = pitch_class_set(notes.iter().map(|&(n, _)| n));
        let mean = notes.iter().map(|&(_, v)| v).sum::<f32>() / n as f32;
        for s in 0..NUM_STRINGS {
            let Some(f) = form.note(s) else { continue };
            if out[s].is_some() {
                continue;
            }
            let doubling = mask & 1 << (f % 12) != 0;
            let threshold = if doubling { 1.0 / 3.0 } else { 2.0 / 3.0 };
            if fidelity <= threshold {
                continue;
            }
            // 同じ音名の MIDI ノートが離れたら一緒に離す（なければ最低音）
            let owner = notes.iter().find(|&&(m, _)| m % 12 == f % 12).map_or(notes[0].0, |&(m, _)| m);
            out[s] = Some(Voice { fret: form.frets[s], owner, velocity: mean });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frets(book: &ChordBook, notes: &[u8], hand: f32, last: Option<u16>) -> [u8; NUM_STRINGS] {
        book.best(notes, hand, last, 0.0).expect("no form").frets
    }

    /// 6 弦 → 1 弦の順の表記に戻す（テストを読みやすくするため）
    fn shape(f: [u8; NUM_STRINGS]) -> String {
        f.iter()
            .rev()
            .map(|&x| if x == MUTED { "x".to_string() } else { format!("{x}.") })
            .collect::<String>()
    }

    #[test]
    fn open_chords() {
        let book = ChordBook::new();
        assert_eq!(shape(frets(&book, &[40, 47, 52, 56, 59, 64], 1.0, None)), "0.2.2.1.0.0.");
        assert_eq!(shape(frets(&book, &[48, 52, 55, 60, 64], 1.0, None)), "x3.2.0.1.0.");
        assert_eq!(shape(frets(&book, &[43, 47, 50, 55, 59, 67], 1.0, None)), "3.2.0.0.0.3.");
        assert_eq!(shape(frets(&book, &[50, 57, 62, 66], 1.0, None)), "xx0.2.3.2.");
    }

    #[test]
    fn barre_chords() {
        let book = ChordBook::new();
        // F（E 型の 1 フレット）と B♭（A 型の 1 フレット）
        assert_eq!(shape(frets(&book, &[41, 48, 53, 57, 60, 65], 1.0, None)), "1.3.3.2.1.1.");
        assert_eq!(shape(frets(&book, &[46, 53, 58, 62, 65], 1.0, None)), "x1.3.3.3.1.");
        // Bm（A 型の 2 フレット）
        assert_eq!(shape(frets(&book, &[47, 54, 59, 62, 66], 1.0, None)), "x2.4.4.3.2.");
        // 3 音（根音・5 度・3 度）だけでも、それを含むセーハのフォームを選ぶ
        assert_eq!(shape(frets(&book, &[41, 48, 57], 1.0, None)), "1.3.3.2.1.1.");
        assert_eq!(shape(frets(&book, &[46, 53, 62], 1.0, None)), "x1.3.3.3.1.");
    }

    #[test]
    fn power_chords_move_in_parallel() {
        let book = ChordBook::new();
        let g5 = book.best(&[43, 50, 55], 1.0, None, 0.0).unwrap();
        assert_eq!(shape(g5.frets), "3.5.5.xxx");
        let a5 = book.best(&[45, 52, 57], g5.hand, Some(g5.template), 0.0).unwrap();
        // 開放の A5 ではなく、同じ形のまま 2 フレット上へ
        assert_eq!(shape(a5.frets), "5.7.7.xxx");
        // 何もなければ開放の E5
        assert_eq!(shape(frets(&book, &[40, 47, 52], 1.0, None)), "0.2.2.xxx");
    }

    #[test]
    fn high_triad_uses_top_strings() {
        let book = ChordBook::new();
        // G4 B4 D5
        let f = frets(&book, &[67, 71, 74], 8.0, None);
        assert_eq!(shape(f), "xxx12.12.10.");
    }

    #[test]
    fn far_away_notes_fall_back() {
        let book = ChordBook::new();
        // 半音の団子はフォームにない
        assert!(book.best(&[60, 61, 62, 63], 1.0, None, 0.0).is_none());
    }

    #[test]
    fn fidelity_adds_form_strings() {
        let book = ChordBook::new();
        let notes = [(48, 0.8), (52, 0.8), (55, 0.8)];
        let keys: Vec<u8> = notes.iter().map(|n| n.0).collect();
        let form = book.best(&keys, 1.0, None, 0.0).unwrap();
        assert_eq!(shape(form.frets), "x3.2.0.1.0.");
        let count = |f: f32| voice(form, &notes, f).iter().flatten().count();
        assert_eq!(count(0.0), 3);
        assert_eq!(count(1.0), 5);
        // 重複の C4 と E4 だけ足す
        assert_eq!(count(0.5), 5);
        let v = voice(form, &notes, 1.0);
        assert_eq!(v[1].unwrap().owner, 48); // 2 弦 1 フレットの C4 は C3 と一緒に離す
    }

    #[test]
    fn notes_outside_form_are_placed_nearby() {
        // E 型の F に、フォームにない D4 を足す（4 弦ではなく空いた弦か近くで鳴らす）
        let form = Form::new(parse("022100", 1), 1.0, 0);
        let notes = [(41, 0.8), (48, 0.8), (53, 0.8), (62, 0.8)];
        let v = voice(&form, &notes, 0.0);
        let placed: Vec<u8> = (0..NUM_STRINGS).filter_map(|s| v[s].map(|x| OPEN_NOTES[s] + x.fret)).collect();
        assert!(placed.contains(&62), "{placed:?}");
        assert_eq!(v.iter().flatten().count(), 4);
    }

    #[test]
    fn book_is_reasonably_sized() {
        let book = ChordBook::new();
        assert!(book.len() > 500 && book.len() < 20_000, "{}", book.len());
    }
}
