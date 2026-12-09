//! ディレイ（docs/DESIGN.md §14）。ステレオ。
//!
//! 帰還の中にローパス（Tone）と柔らかい飽和を入れ、繰り返すほど暗く丸くなるアナログ・テープ風。
//! Feedback は 1 を超えても飽和で頭打ちになり、発振したまま鳴り続ける。
//! 時間を変えると、読む位置がなめらかに追いかける（テープの速度を変えたように音程が揺れる）。

use std::f32::consts::PI;

pub const MAX_S: f32 = 2.0;
/// 音価（Sync）: なし, 1/4, 1/8, 付点 1/8, 1/16, 1/4 3 連 の長さ [拍]
pub const SYNC_BEATS: [f32; 6] = [0.0, 1.0, 0.5, 0.75, 0.25, 2.0 / 3.0];
pub const SYNC_NAMES: [&str; 6] = ["Off", "1/4", "1/8", "1/8 dotted", "1/16", "1/4 triplet"];
const TIME_SMOOTH_S: f32 = 0.08;

pub struct Delay {
    buf: [Box<[f32]>; 2],
    pos: usize,
    time: f32,
    lp: [f32; 2],
}

impl Delay {
    pub fn new(fs: f32) -> Self {
        let n = (MAX_S * fs) as usize + 4;
        Self { buf: [vec![0.0; n].into(), vec![0.0; n].into()], pos: 0, time: -1.0, lp: [0.0; 2] }
    }

    pub fn reset(&mut self) {
        for b in self.buf.iter_mut() {
            b.fill(0.0);
        }
        self.lp = [0.0; 2];
    }

    /// `time` [s]、`tone` 帰還のローパス [Hz]
    #[allow(clippy::too_many_arguments)]
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], time: f32, feedback: f32, tone: f32, mix: f32, fs: f32) {
        let n = self.buf[0].len();
        let target = (time * fs).clamp(1.0, (n - 2) as f32);
        if self.time < 0.0 {
            self.time = target;
        }
        let glide = 1.0 - (-1.0 / (TIME_SMOOTH_S * fs)).exp();
        let lp_a = 1.0 - (-2.0 * PI * tone.min(0.45 * fs) / fs).exp();
        for (xl, xr) in l.iter_mut().zip(r.iter_mut()) {
            self.time += glide * (target - self.time);
            let d = self.time;
            let i = d as usize;
            let f = d - i as f32;
            self.pos = (self.pos + 1) % n;
            let xs = [*xl, *xr];
            let mut ys = [0.0; 2];
            for ch in 0..2 {
                let a = self.buf[ch][(self.pos + n - i) % n];
                let b = self.buf[ch][(self.pos + n - i - 1) % n];
                let y = a + f * (b - a);
                self.lp[ch] += lp_a * (y - self.lp[ch]);
                // 帰還は飽和させる（1 を超えても発散しない）
                self.buf[ch][self.pos] = xs[ch] + (feedback * self.lp[ch]).tanh();
                ys[ch] = y;
            }
            *xl = xs[0] + mix * ys[0];
            *xr = xs[1] + mix * ys[1];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_arrives_on_time_and_runaway_stays_bounded() {
        let fs = 48_000.0;
        let mut d = Delay::new(fs);
        let n = 48_000;
        let (mut l, mut r) = (vec![0.0f32; n], vec![0.0f32; n]);
        l[0] = 1.0;
        r[0] = 1.0;
        d.process(&mut l, &mut r, 0.1, 1.2, 20_000.0, 1.0, fs);
        let echo = (100..n).max_by(|&a, &b| l[a].abs().total_cmp(&l[b].abs())).unwrap();
        assert!((echo as i32 - 4800).abs() < 3 || l[4800].abs() > 0.5, "echo at {echo}");
        assert!(l.iter().all(|v| v.is_finite() && v.abs() < 3.0));
    }
}
