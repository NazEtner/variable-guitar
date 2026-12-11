//! 「人がどう弾いたか」の推定（docs/DESIGN.md §7）。
//!
//! - 運指（§7.1、このファイル）: 左手の位置を状態として持ち、コスト（手の移動 + ハイフレット +
//!   好みのポジション + 弦ごとの罰）が最小の弦を選ぶ。開放弦は手を動かさずに弾けるので安い。
//!   弦ごとの罰は呼ぶ側が決める（同じ和音で使う弦は使えない、Let Ring で鳴っている弦を避ける）
//! - コードフォームの辞書（§7.2）: [`chords`]
//! - ストロークの振り子（§7.3）: [`stroke`]
//! - 揺らぎ（§7.5）: [`humanize`]
//! - ビブラート（§7.5）: [`vibrato`]
//! - Auto Palm Mute（§7.4）: [`palm`]

pub mod chords;
pub mod humanize;
pub mod palm;
pub mod stroke;
pub mod vibrato;

use crate::physics::{NUM_STRINGS, OPEN_NOTES};

pub const MAX_FRET: u8 = 22;
/// 手を動かさずに届く範囲 [フレット]
const HAND_SPAN: f32 = 3.0;
/// 使えない弦（同じ和音でほかの音が使う）につける罰
pub const BLOCKED: f32 = 100.0;
const OPEN_COST: f32 = 0.5;
const HIGH_FRET_FROM: f32 = 12.0;
const HIGH_FRET_COST: f32 = 0.3;

pub struct Fingering {
    /// 人差し指のフレット
    hand: f32,
}

impl Default for Fingering {
    fn default() -> Self {
        Self { hand: 1.0 }
    }
}

impl Fingering {
    /// `penalty[s]` は弦 s を使うときに足すコスト（[`BLOCKED`] なら使わない）。
    /// 返り値は（弦, フレット）。どの弦でも出せない音なら None
    pub fn choose(
        &mut self,
        note: u8,
        penalty: &[f32; NUM_STRINGS],
        position_preference: f32,
    ) -> Option<(usize, u8)> {
        let preferred = 1.0 + position_preference * 11.0;
        let mut best: Option<(f32, usize, u8)> = None;
        for s in 0..NUM_STRINGS {
            let Some(fret) = note.checked_sub(OPEN_NOTES[s]) else { continue };
            if fret > MAX_FRET {
                continue;
            }
            let f = fret as f32;
            let mut cost = if fret == 0 {
                OPEN_COST + position_preference * 4.0
            } else {
                // 手の届く範囲の中なら移動しなくてよい
                let reach = (f - (self.hand + HAND_SPAN)).max(self.hand - f).max(0.0);
                reach + 0.15 * (f - preferred).abs() + HIGH_FRET_COST * (f - HIGH_FRET_FROM).max(0.0)
            };
            if penalty[s] >= BLOCKED {
                continue;
            }
            cost += penalty[s];
            if best.is_none_or(|(c, _, _)| cost < c) {
                best = Some((cost, s, fret));
            }
        }
        let (_, s, fret) = best?;
        self.reach(fret);
        Some((s, fret))
    }

    /// `fret` を押さえる（届かなければ手を動かす。開放弦なら動かさない）
    pub fn reach(&mut self, fret: u8) {
        if fret > 0 {
            let f = fret as f32;
            if f < self.hand {
                self.hand = f;
            } else if f > self.hand + HAND_SPAN {
                self.hand = f - HAND_SPAN;
            }
        }
    }

    /// 人差し指のフレット
    pub fn hand(&self) -> f32 {
        self.hand
    }

    /// コードフォームで手を動かしたとき
    pub fn set_hand(&mut self, hand: f32) {
        self.hand = hand;
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_e_chord_spreads_over_strings() {
        // E メジャーのオープンコード: E2 B2 E3 G#3 B3 E4
        let mut f = Fingering::default();
        let mut busy = [0.0; NUM_STRINGS];
        let mut used = vec![];
        for note in [40, 47, 52, 56, 59, 64] {
            let (s, fret) = f.choose(note, &busy, 0.0).unwrap();
            assert!(busy[s] == 0.0, "note {note} stole string {s}");
            busy[s] = BLOCKED;
            used.push((s, fret));
        }
        assert_eq!(used, vec![(5, 0), (4, 2), (3, 2), (2, 1), (1, 0), (0, 0)]);
    }

    #[test]
    fn too_low_note_is_rejected() {
        let mut f = Fingering::default();
        assert!(f.choose(30, &[0.0; NUM_STRINGS], 0.0).is_none());
    }
}
