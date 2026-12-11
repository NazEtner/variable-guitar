//! ストロークとピッキングの向き（docs/DESIGN.md §7.3）。
//!
//! 右腕は拍に合わせて振り子のように振れ続けていて、下がるところで弾けばダウン、
//! 上がるところで弾けばアップになる。振り子の細かさ（8 分か 16 分か）は、
//! 直前の音の間隔から決める。ホストが止まっていて拍の位置がないとき（リアルタイムに弾くとき）は、
//! 続けて速く弾いたら交互に、間が空いたらダウンに戻す。

/// ピッキングの向き。ダウンは 6 弦から 1 弦へ（弦の番号が小さくなる向き）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stroke {
    Down,
    Up,
}

impl Stroke {
    pub fn flip(self) -> Self {
        match self {
            Self::Down => Self::Up,
            Self::Up => Self::Down,
        }
    }
}

/// 16 分の振り子に切り替える音の間隔 [拍]
const SIXTEENTH_IOI: f64 = 0.3;
/// 16 分の振り子を続ける長さ [拍]（1 小節）
const SIXTEENTH_HOLD: f64 = 4.0;
/// 拍の位置がないとき、これより間が空いたらダウンに戻す [s]
const ALTERNATE_GAP: f32 = 0.25;

/// ストロークで隣の弦までの遅れ（ベロシティ 0.5・120 BPM・Strum Spread 1）[s]
const STRUM_STEP: f32 = 0.012;
const STRUM_STEP_MIN: f32 = 0.005;
const STRUM_STEP_MAX: f32 = 0.040;
/// アップは振りが小さく速い
const UP_STEP: f32 = 0.8;
/// アップは弱く当たる（ピックの角度は string.rs で逆にする）
pub const UP_VELOCITY: f32 = 0.85;

#[derive(Clone, Copy, Debug)]
pub struct Pendulum {
    last_beat: Option<f64>,
    sixteenth_until: f64,
    last_clock: Option<u64>,
    last: Stroke,
    /// 直前の単音の弦（エコノミーピッキング用。和音のあとは None）
    last_string: Option<usize>,
}

impl Default for Pendulum {
    fn default() -> Self {
        Self { last_beat: None, sixteenth_until: f64::NEG_INFINITY, last_clock: None, last: Stroke::Up, last_string: None }
    }
}

impl Pendulum {
    /// 次に弾く向き。`beat` はホストの拍の位置（止まっていれば None）、`clock` はサンプル単位の時刻、
    /// `single` は単音ならその弦（和音なら None）。`economy` なら、単音で弦を移るときは移る向きに弾く
    pub fn next(&mut self, beat: Option<f64>, clock: u64, fs: f32, economy: bool, single: Option<usize>) -> Stroke {
        let mut dir = match beat {
            Some(b) => {
                if let Some(lb) = self.last_beat {
                    let ioi = b - lb;
                    if ioi < 0.0 {
                        // ループで戻った
                        self.sixteenth_until = f64::NEG_INFINITY;
                    } else if ioi > 0.05 && ioi <= SIXTEENTH_IOI {
                        self.sixteenth_until = b + SIXTEENTH_HOLD;
                    }
                }
                self.direction_at(b)
            }
            None => match self.last_clock {
                Some(c) if (clock.saturating_sub(c) as f32) < ALTERNATE_GAP * fs => self.last.flip(),
                _ => Stroke::Down,
            },
        };
        if economy {
            if let (Some(s), Some(ls)) = (single, self.last_string) {
                if s != ls {
                    dir = if s < ls { Stroke::Down } else { Stroke::Up };
                }
            }
        }
        self.last_beat = beat;
        self.last_clock = Some(clock);
        self.last = dir;
        self.last_string = single;
        dir
    }

    /// 拍の位置 `b` での振り子の細かさ [拍]（8 分なら 0.5、16 分なら 0.25）
    pub fn grid(&self, b: f64) -> f64 {
        if b < self.sixteenth_until {
            0.25
        } else {
            0.5
        }
    }

    /// 拍の位置 `b` を格子に丸めたとき、腕が下がるところならダウン
    pub fn direction_at(&self, b: f64) -> Stroke {
        let grid = self.grid(b);
        if ((b / grid).round() as i64).rem_euclid(2) == 0 {
            Stroke::Down
        } else {
            Stroke::Up
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// ストロークで隣の弦までの遅れ [s]。強く弾くほど、テンポが速いほど速く振り抜く
pub fn strum_step(spread: f32, velocity: f32, tempo: f32, dir: Stroke) -> f32 {
    let tempo = tempo.clamp(30.0, 300.0);
    let step = (STRUM_STEP * (1.5 - velocity.clamp(0.0, 1.0)) * (120.0 / tempo).sqrt())
        .clamp(STRUM_STEP_MIN, STRUM_STEP_MAX);
    let dir = if dir == Stroke::Up { UP_STEP } else { 1.0 };
    step * spread * dir
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(beats: &[f64]) -> Vec<Stroke> {
        let mut p = Pendulum::default();
        beats.iter().map(|&b| p.next(Some(b), (b * 24_000.0) as u64, 48_000.0, false, None)).collect()
    }

    #[test]
    fn eighths_follow_the_beat() {
        use Stroke::*;
        assert_eq!(run(&[0.0, 1.0, 1.5, 2.5, 3.0, 3.5]), vec![Down, Down, Up, Up, Down, Up]);
    }

    #[test]
    fn sixteenths_switch_the_grid() {
        use Stroke::*;
        assert_eq!(run(&[0.0, 0.25, 0.5, 0.75, 1.0]), vec![Down, Up, Down, Up, Down]);
    }

    #[test]
    fn without_transport_fast_notes_alternate() {
        use Stroke::*;
        let mut p = Pendulum::default();
        let fs = 48_000.0;
        let dirs: Vec<_> = [0u64, 4800, 9600, 96_000].iter().map(|&c| p.next(None, c, fs, false, None)).collect();
        assert_eq!(dirs, vec![Down, Up, Down, Down]);
    }

    #[test]
    fn economy_sweeps_across_strings() {
        use Stroke::*;
        let mut p = Pendulum::default();
        let fs = 48_000.0;
        // 5 弦 → 4 弦 → 3 弦と上がるあいだはダウンのまま
        let dirs: Vec<_> = [(0u64, 4), (4800, 3), (9600, 2), (14_400, 2)]
            .iter()
            .map(|&(c, s)| p.next(None, c, fs, true, Some(s)))
            .collect();
        assert_eq!(dirs, vec![Down, Down, Down, Up]);
    }

    #[test]
    fn strum_step_range() {
        let soft = strum_step(1.0, 0.1, 120.0, Stroke::Down);
        let hard = strum_step(1.0, 1.0, 120.0, Stroke::Down);
        let fast = strum_step(1.0, 0.5, 200.0, Stroke::Down);
        assert!(soft > hard && hard >= STRUM_STEP_MIN, "{soft} {hard}");
        assert!(fast < strum_step(1.0, 0.5, 120.0, Stroke::Down));
    }
}
