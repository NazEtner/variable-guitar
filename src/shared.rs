//! 音声スレッドと画面のあいだで受け渡す状態（docs/DESIGN.md §15）。
//!
//! どちらの側もロックや確保をしないよう、すべて原子変数で持つ。

use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};

use nih_plug::prelude::AtomicF32;

use crate::engine::{EngineView, StringView};
use crate::physics::NUM_STRINGS;

/// 画面からの要求の待ち行列の長さ（2 のべき乗）
const QUEUE: usize = 64;
/// ノートオンはここまでしか溜めない（音声が止まっていても、ノートオフは必ず入るように空きを残す）
const MAX_QUEUED_ON: u32 = QUEUE as u32 / 2;

/// 画面で弾いた音
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    /// `string` は弦の指定（0 = 1 弦）。None なら運指で決める
    On { note: u8, velocity: f32, string: Option<usize> },
    Off { note: u8 },
}

const ON_BIT: u32 = 1 << 31;

impl Request {
    fn pack(self) -> u32 {
        match self {
            Request::On { note, velocity, string } => {
                let v = (velocity.clamp(0.0, 1.0) * 127.0).round().max(1.0) as u32;
                ON_BIT | (note as u32 & 127) | v << 7 | string.map_or(0, |s| s as u32 + 1) << 14
            }
            Request::Off { note } => note as u32 & 127,
        }
    }

    fn unpack(x: u32) -> Self {
        let note = (x & 127) as u8;
        if x & ON_BIT == 0 {
            return Request::Off { note };
        }
        let string = (x >> 14 & 7).checked_sub(1).map(|s| s as usize);
        Request::On { note, velocity: (x >> 7 & 127) as f32 / 127.0, string }
    }
}

const HELD_BIT: u32 = 1 << 8;
const TOUCHED_BIT: u32 = 1 << 9;

pub struct SharedState {
    // --- 音声 → 画面 ---
    /// 弦ごとのフレット（下位 8 ビット）と、押さえているか・触れているか
    strings: [AtomicU32; NUM_STRINGS],
    levels: [AtomicF32; NUM_STRINGS],
    palm: AtomicF32,
    hand: AtomicF32,
    last_string: AtomicU8,
    last_fret: AtomicU8,
    /// 出力のピーク（線形、減衰付き）
    pub peak: AtomicF32,
    // --- 画面 → 音声 ---
    /// 書き手は画面のスレッドだけ、読み手は音声スレッドだけの輪の待ち行列
    queue: [AtomicU32; QUEUE],
    head: AtomicU32,
    tail: AtomicU32,
}

impl Default for SharedState {
    fn default() -> Self {
        let s = Self {
            strings: std::array::from_fn(|_| AtomicU32::new(0)),
            levels: std::array::from_fn(|_| AtomicF32::new(0.0)),
            palm: AtomicF32::new(0.0),
            hand: AtomicF32::new(1.0),
            last_string: AtomicU8::new(0),
            last_fret: AtomicU8::new(0),
            peak: AtomicF32::new(0.0),
            queue: std::array::from_fn(|_| AtomicU32::new(0)),
            head: AtomicU32::new(0),
            tail: AtomicU32::new(0),
        };
        s.set_view(&EngineView::default());
        s
    }
}

impl SharedState {
    pub fn set_view(&self, v: &EngineView) {
        for (s, x) in v.strings.iter().enumerate() {
            let held = if x.held { HELD_BIT } else { 0 };
            let touched = if x.touched { TOUCHED_BIT } else { 0 };
            self.strings[s].store(x.fret as u32 | held | touched, Ordering::Relaxed);
            self.levels[s].store(x.level, Ordering::Relaxed);
        }
        self.palm.store(v.palm, Ordering::Relaxed);
        self.hand.store(v.hand, Ordering::Relaxed);
        self.last_string.store(v.last.0 as u8, Ordering::Relaxed);
        self.last_fret.store(v.last.1, Ordering::Relaxed);
    }

    pub fn view(&self) -> EngineView {
        EngineView {
            strings: std::array::from_fn(|s| {
                let x = self.strings[s].load(Ordering::Relaxed);
                StringView {
                    fret: x as u8,
                    held: x & HELD_BIT != 0,
                    touched: x & TOUCHED_BIT != 0,
                    level: self.levels[s].load(Ordering::Relaxed),
                }
            }),
            palm: self.palm.load(Ordering::Relaxed),
            hand: self.hand.load(Ordering::Relaxed),
            last: (self.last_string.load(Ordering::Relaxed) as usize, self.last_fret.load(Ordering::Relaxed)),
        }
    }

    /// 画面から音を要求する。いっぱいなら捨てる（音声が止まっているとき）
    pub fn request(&self, r: Request) {
        let head = self.head.load(Ordering::Relaxed);
        let used = head.wrapping_sub(self.tail.load(Ordering::Acquire));
        let limit = if matches!(r, Request::On { .. }) { MAX_QUEUED_ON } else { QUEUE as u32 };
        if used >= limit {
            return;
        }
        self.queue[head as usize % QUEUE].store(r.pack(), Ordering::Relaxed);
        self.head.store(head.wrapping_add(1), Ordering::Release);
    }

    /// 溜まった要求を順番に取り出す（音声側。process ごとに 1 回）。
    /// 今取り出した音のノートオフが続いていたら、そこから後は次の回に残す（弾く前に離したことになって鳴らないのを防ぐ）
    pub fn drain_requests(&self, mut f: impl FnMut(Request)) {
        let head = self.head.load(Ordering::Acquire);
        let mut tail = self.tail.load(Ordering::Relaxed);
        let mut started = 0u128;
        while tail != head {
            let r = Request::unpack(self.queue[tail as usize % QUEUE].load(Ordering::Relaxed));
            match r {
                Request::On { note, .. } => started |= 1 << note,
                Request::Off { note } if started >> note & 1 == 1 => break,
                Request::Off { .. } => {}
            }
            f(r);
            tail = tail.wrapping_add(1);
        }
        self.tail.store(tail, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(s: &SharedState) -> Vec<Request> {
        let mut got = Vec::new();
        s.drain_requests(|r| got.push(r));
        got
    }

    #[test]
    fn quick_click_is_spread_over_two_drains() {
        let s = SharedState::default();
        let on = Request::On { note: 64, velocity: 1.0, string: Some(5) };
        let off = Request::Off { note: 64 };
        for r in [on, off, on, off] {
            s.request(r);
        }
        assert_eq!(drain(&s), vec![on]);
        assert_eq!(drain(&s), vec![off, on]);
        assert_eq!(drain(&s), vec![off]);
        assert!(drain(&s).is_empty());
    }

    #[test]
    fn full_queue_still_takes_note_offs() {
        let s = SharedState::default();
        for i in 0..QUEUE as u8 {
            s.request(Request::On { note: i, velocity: 0.5, string: None });
        }
        s.request(Request::Off { note: 100 });
        let got = drain(&s);
        assert_eq!(got.len(), MAX_QUEUED_ON as usize + 1);
        assert_eq!(got.last(), Some(&Request::Off { note: 100 }));
    }

    #[test]
    fn view_survives_the_round_trip() {
        let s = SharedState::default();
        let mut v = EngineView { palm: 0.5, hand: 7.0, last: (4, 12), ..EngineView::default() };
        v.strings[4] = StringView { fret: 12, held: true, touched: true, level: 0.25 };
        s.set_view(&v);
        assert_eq!(s.view(), v);
    }
}
