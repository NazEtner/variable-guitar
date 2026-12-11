//! Auto Palm Mute（docs/DESIGN.md §7.4）。
//!
//! 同じリズムで低音を短く刻んでいたら、右手の手のひらを駒の近くに少しずつ乗せる。
//! 未来は見ないので、ストロークを弾くときにそれまでの数ストロークだけで決め、次のストロークまで量を変えない。
//! ただし刻みの次の拍を過ぎても押さえたままなら、鳴らしたい音とみなして手のひらを離す。
//!
//! - 低音: 最低弦が 6〜4 弦で、弾く弦の範囲が 3 本以内（呼ぶ側が判定する）
//! - 同じリズム: 直前の 3 ストロークも低音で、今を含む 3 つの間隔がどれも短く、ばらつきが小さい
//! - 量: 直前の 2 ストロークの長さの割合（押さえていた長さ / 次までの間隔）が短いほど多く、刻むたびに目標へ半分近づく
//! - アクセント（直前のどれよりも強い）のストロークだけ手のひらを離す。条件から外れたらすぐ 0 に戻す

/// 覚えておくストロークの数（今のストロークの前）
const HISTORY: usize = 3;
/// 刻みとみなす間隔の上限 [s]（75 BPM の 8 分）
const MAX_INTERVAL: f32 = 0.4;
/// 間隔の最長 / 最短の上限（8 分 + 16 分 ×2 のギャロップを含める）
const MAX_INTERVAL_RATIO: f32 = 2.5;
/// 直前のどのストロークよりこれだけ強ければアクセントとみなして手のひらを離す
/// （強弱を交互につけた刻みの強いほうはアクセントにしない）
const ACCENT: f32 = 0.08;
/// 刻みの次のストロークが来るはずの時刻からこれだけ過ぎても押さえたままなら、手のひらを離していく [s]
const LIFT_GRACE: f32 = 0.01;
/// 手のひらを離す速さ（時定数 [s]）
const LIFT_TAU: f32 = 0.02;
/// これより少なくなったら離しきる
const LIFT_FLOOR: f32 = 0.02;
/// 長さの割合がこれ以上なら乗せない、これより `DUTY_RANGE` 短ければいっぱいに乗せる
const DUTY_OPEN: f32 = 0.95;
const DUTY_RANGE: f32 = 0.35;
/// 刻むたびに目標へ近づく割合
const APPROACH: f32 = 0.5;

#[derive(Clone, Copy, Debug)]
struct Past {
    /// 弾いた時刻 [サンプル]
    start: u64,
    /// 離した時刻（押さえたまま次が来れば None）
    end: Option<u64>,
    velocity: f32,
}

#[derive(Default)]
pub struct AutoPalm {
    /// 新しい順
    past: [Option<Past>; HISTORY],
    /// 今乗せている量（0 … 1、Palm Mute と同じ尺度）
    amount: f32,
}

impl AutoPalm {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// 今乗せている量（0 … 1）
    pub fn amount(&self) -> f32 {
        self.amount
    }

    /// 弾いていたストロークの弦をすべて離した
    pub fn release(&mut self, now: u64) {
        if let Some(p) = &mut self.past[0] {
            if p.end.is_none() {
                p.end = Some(now);
            }
        }
    }

    /// レガートなど、ピックで弾かない音が来た（手のひらを離して、刻みを忘れる）
    pub fn lift(&mut self) {
        self.past = [None; HISTORY];
        self.amount = 0.0;
    }

    /// ストロークを弾く。`low` は低音の刻みになりうるか、`velocity` は平均のベロシティ（揺らぎを掛ける前）、
    /// `knob` は Auto Palm Mute。乗せる量を返す
    pub fn stroke(&mut self, now: u64, low: bool, velocity: f32, fs: f32, knob: f32) -> f32 {
        let chugging = low && self.chugging(now, fs);
        let accent = chugging && {
            let loudest = self.past.iter().flatten().map(|p| p.velocity).fold(0.0, f32::max);
            velocity >= loudest + ACCENT
        };
        if chugging && !accent {
            let target = knob.clamp(0.0, 1.0) * self.shortness(now);
            self.amount += (target - self.amount) * APPROACH;
        } else {
            self.amount = 0.0;
        }
        if !low {
            self.past = [None; HISTORY];
        } else {
            self.past.rotate_right(1);
            self.past[0] = Some(Past { start: now, end: None, velocity });
        }
        self.amount
    }

    /// ブロックごとに呼ぶ。刻みの次の拍を過ぎても押さえたままなら、手のひらを `dt` 秒分離していく
    pub fn hold(&mut self, now: u64, fs: f32, dt: f32) {
        if self.amount <= 0.0 {
            return;
        }
        let (Some(cur), Some(prev)) = (self.past[0], self.past[1]) else { return };
        let interval = cur.start.saturating_sub(prev.start) as f32;
        if cur.end.is_none() && now.saturating_sub(cur.start) as f32 > interval + LIFT_GRACE * fs {
            self.amount *= (-dt / LIFT_TAU).exp();
            if self.amount < LIFT_FLOOR {
                self.amount = 0.0;
            }
        }
    }

    /// 直前の 3 ストロークと今が、同じリズムの短い刻みになっているか
    fn chugging(&self, now: u64, fs: f32) -> bool {
        let mut prev = now;
        let (mut lo, mut hi) = (f32::INFINITY, 0.0f32);
        for p in &self.past {
            let Some(p) = p else { return false };
            let gap = prev.saturating_sub(p.start) as f32 / fs;
            lo = lo.min(gap);
            hi = hi.max(gap);
            prev = p.start;
        }
        lo > 0.0 && hi <= MAX_INTERVAL && hi <= lo * MAX_INTERVAL_RATIO
    }

    /// 直前の 2 ストロークがどれだけ短く切られていたか（0 … 1）
    fn shortness(&self, now: u64) -> f32 {
        let mut next = now;
        let mut duty = 0.0;
        for p in self.past.iter().take(2).flatten() {
            let interval = next.saturating_sub(p.start).max(1) as f32;
            let held = p.end.map_or(interval, |e| e.min(next).saturating_sub(p.start) as f32);
            duty += held / interval / 2.0;
            next = p.start;
        }
        ((DUTY_OPEN - duty) / DUTY_RANGE).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f32 = 48_000.0;

    /// `interval` [s] ごとに `duty` の長さで `n` 回刻み、最後に乗せた量を返す
    fn chug(palm: &mut AutoPalm, n: usize, interval: f32, duty: f32, velocity: f32) -> Vec<f32> {
        let step = (interval * FS) as u64;
        (0..n as u64)
            .map(|i| {
                let a = palm.stroke(i * step, true, velocity, FS, 0.5);
                palm.release(i * step + (step as f32 * duty) as u64);
                a
            })
            .collect()
    }

    #[test]
    fn short_chugs_build_up() {
        let mut palm = AutoPalm::default();
        let a = chug(&mut palm, 8, 0.25, 0.5, 0.8);
        assert_eq!(&a[..3], &[0.0; 3]);
        assert!(a[3] > 0.2 && a[3] < a[4] && a[4] < a[7], "{a:?}");
        assert!((a[7] - 0.5).abs() < 0.03, "{a:?}");
    }

    #[test]
    fn long_notes_and_slow_notes_stay_open() {
        let mut palm = AutoPalm::default();
        assert!(chug(&mut palm, 8, 0.25, 0.97, 0.8).iter().all(|&a| a == 0.0));
        let mut palm = AutoPalm::default();
        assert!(chug(&mut palm, 8, 0.6, 0.5, 0.8).iter().all(|&a| a == 0.0));
    }

    #[test]
    fn alternating_dynamics_are_not_accents() {
        let mut palm = AutoPalm::default();
        let step = (0.25 * FS) as u64;
        let mut a = 0.0;
        for i in 0..8u64 {
            a = palm.stroke(i * step, true, if i % 2 == 0 { 0.9 } else { 0.55 }, FS, 0.5);
            palm.release(i * step + step / 2);
        }
        assert!(a > 0.4, "{a}");
    }

    #[test]
    fn holding_past_the_pattern_lifts_the_palm() {
        let mut palm = AutoPalm::default();
        let a = chug(&mut palm, 6, 0.25, 0.5, 0.8)[5];
        // 最後の刻みを離さずに次の拍を待つ
        let step = (0.25 * FS) as u64;
        let t = 6 * step;
        palm.stroke(t, true, 0.8, FS, 0.5);
        palm.hold(t + step * 9 / 10, FS, 0.01);
        assert!(palm.amount() > a * 0.9, "{} vs {a}", palm.amount());
        for k in 0..20 {
            palm.hold(t + step * 11 / 10 + k * 480, FS, 0.01);
        }
        assert_eq!(palm.amount(), 0.0);
    }

    #[test]
    fn accent_and_high_strings_lift_the_palm() {
        let mut palm = AutoPalm::default();
        chug(&mut palm, 6, 0.25, 0.5, 0.7);
        let t = (6.0 * 0.25 * FS) as u64;
        assert_eq!(palm.stroke(t, true, 1.0, FS, 0.5), 0.0);
        let mut palm = AutoPalm::default();
        chug(&mut palm, 6, 0.25, 0.5, 0.7);
        assert_eq!(palm.stroke(t, false, 0.7, FS, 0.5), 0.0);
        // 高い弦を弾いたら刻みを数え直す
        let step = (0.25 * FS) as u64;
        assert_eq!(palm.stroke(t + step, true, 0.7, FS, 0.5), 0.0);
    }
}
