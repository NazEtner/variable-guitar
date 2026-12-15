//! 揺らぎ（docs/DESIGN.md §7.5）。
//!
//! 1 音ごとに「手の具合」（ピックの位置・角度・力・押弦の圧力）と、ストロークの遅れを決める。
//! ゆっくり漂う手の状態（時刻の関数。周期 8〜1 s の値ノイズを 1/f に近く重ねる）と、
//! 1 音ごとの小さな揺らぎ（ノートと位置から作るハッシュ）の和にする。
//! どちらもホスト上の位置だけで決まるので、書き出すたびに同じ音になる。

use crate::util::rng::hash_bipolar;

/// Humanize = 1 のときの大きさ（DESIGN §7.5 の表。どれも最大値）
const POS_DRIFT: f32 = 3e-3;
const POS_JITTER: f32 = 1.5e-3;
const ANGLE_DRIFT: f32 = 4.0 * std::f32::consts::PI / 180.0;
const ANGLE_JITTER: f32 = 2.0 * std::f32::consts::PI / 180.0;
/// ベロシティ 0.8 付近では 1 % が約 0.3 dB（ベロシティ 0 … 1 で 36 dB）なので、力の揺らぎは控えめにする
const FORCE_DRIFT: f32 = 0.03;
const FORCE_JITTER: f32 = 0.025;
/// ストロークの遅れの幅 [s]。先読みがなければ遅らせる向きだけ（0 … DELAY_MAX）、
/// あれば先読みの分だけ前にずらす（最大で ±DELAY_MAX / 2、§7.6）
const DELAY_MAX: f32 = 0.004;
/// ストロークの中の隣の弦までの遅れのばらつき
const STEP_JITTER: f32 = 0.15;
/// 押弦の圧力による音程の上がり [セント]（最小と幅）
const PRESS_MIN: f32 = 1.0;
const PRESS_RANGE: f32 = 2.0;
/// 拍の位置によるアクセント（拍頭・8 分の裏・16 分の位置）。拍頭 +0.9 dB、裏 −0.4 dB、16 分 −0.9 dB ほど
const ACCENT_DOWNBEAT: f32 = 1.03;
const ACCENT_OFFBEAT: f32 = 0.985;
const ACCENT_SIXTEENTH: f32 = 0.97;
/// 拍の位置をこれ以内なら格子の上とみなす [拍]
const GRID_TOLERANCE: f64 = 0.03;
/// 直前のストロークからこれより短いと弱く浅く弾く [s] と、そのときのいちばん弱い力
const FAST_IOI: f32 = 0.15;
const FAST_FORCE: f32 = 0.9;

/// 漂う手の状態の周期 [s]
const DRIFT_PERIODS: [f64; 4] = [8.0, 4.0, 2.0, 1.0];

/// 揺らぎの種類（種を分ける）
#[derive(Clone, Copy)]
pub(crate) enum Channel {
    Pos = 1,
    Angle = 2,
    Force = 3,
    Delay = 4,
    Step = 5,
    Press = 6,
    VibratoRate = 7,
}

/// 弾く瞬間。`time` は漂う状態を読む時刻 [s]、`key` は 1 音ごとの揺らぎの種にする位置
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub time: f64,
    pub key: u64,
}

impl Moment {
    /// ホストが動いていれば拍の位置（1/960 拍に丸める）、止まっていれば時刻（1 ms に丸める）から
    pub fn new(beat: Option<f64>, tempo: f32, clock: u64, fs: f32) -> Self {
        match beat {
            Some(b) => Self { time: b * 60.0 / tempo.max(1.0) as f64, key: (b * 960.0).round() as i64 as u64 },
            None => {
                let t = clock as f64 / fs as f64;
                Self { time: t, key: (t * 1000.0).round() as u64 ^ 0x5555_0000_0000 }
            }
        }
    }

    fn key32(&self) -> u32 {
        (self.key ^ (self.key >> 32)) as u32
    }

    /// 1 音ごとの揺らぎ（−1 … 1）
    fn jitter(&self, ch: Channel, note: u8, string: usize) -> f32 {
        hash_bipolar((ch as u32) << 16 | (note as u32) << 4 | string as u32, self.key32())
    }
}

/// 漂う手の状態（−1 … 1）。周期の長い成分ほど大きい
pub(crate) fn drift(ch: Channel, t: f64) -> f32 {
    let mut sum = 0.0;
    let mut total = 0.0;
    for (o, &period) in DRIFT_PERIODS.iter().enumerate() {
        let x = t / period;
        let i = x.floor();
        let f = (x - i) as f32;
        let seed = (ch as u32) << 8 | o as u32;
        let a = hash_bipolar(seed, i as i64 as u32);
        let b = hash_bipolar(seed, (i as i64 + 1) as u32);
        let s = f * f * (3.0 - 2.0 * f);
        let w = (period as f32).sqrt();
        sum += w * (a + (b - a) * s);
        total += w;
    }
    sum / total
}

/// 1 本の弦の手の具合
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feel {
    /// ピックの位置のずれ [m]（ブリッジから離れる向きが正）
    pub pos: f32,
    /// ピックの角度のずれ [rad]
    pub angle: f32,
    /// ベロシティに掛ける倍率
    pub force: f32,
    /// 押弦の圧力による音程の上がり [セント]
    pub press: f32,
    /// 手のひらの当たり方のむらの種（§7.7）。揺らぎがなければいつも同じ
    pub skin: u32,
}

impl Feel {
    pub const NONE: Self = Self { pos: 0.0, angle: 0.0, force: 1.0, press: 0.0, skin: 0 };
}

/// 弦 `string` でノート `note` を弾くときの手の具合。`fretted` なら押弦の圧力も乗せる
pub fn feel(amount: f32, m: &Moment, note: u8, string: usize, fretted: bool) -> Feel {
    if amount <= 0.0 {
        return Feel::NONE;
    }
    let j = |ch| m.jitter(ch, note, string);
    let d = |ch| drift(ch, m.time);
    let press = if fretted { amount * (PRESS_MIN + PRESS_RANGE * 0.5 * (1.0 + j(Channel::Press))) } else { 0.0 };
    Feel {
        pos: amount * (POS_DRIFT * d(Channel::Pos) + POS_JITTER * j(Channel::Pos)),
        angle: amount * (ANGLE_DRIFT * d(Channel::Angle) + ANGLE_JITTER * j(Channel::Angle)),
        force: (1.0 + amount * (FORCE_DRIFT * d(Channel::Force) + FORCE_JITTER * j(Channel::Force))).max(0.0),
        press,
        skin: m.key32().wrapping_mul(0x9E37_79B9) ^ (note as u32) << 8,
    }
}

/// ストローク全体の遅れ [s]（0 … 4 ms × Humanize）。漂う分と 1 音ごとの分を半分ずつ。
/// `early` [s] は先読みの長さで、範囲を min(early, 2 ms × Humanize) だけ前にずらす（負なら拍より前に突っ込む）
pub fn stroke_delay(amount: f32, m: &Moment, early: f32) -> f32 {
    if amount <= 0.0 {
        return 0.0;
    }
    let x = 0.5 * drift(Channel::Delay, m.time) + 0.5 * m.jitter(Channel::Delay, 0, 0);
    let half = amount * DELAY_MAX * 0.5;
    half * (1.0 + x.clamp(-1.0, 1.0)) - early.clamp(0.0, half)
}

/// ストロークの中で、`rank` 番目の弦の手前の間隔に掛ける倍率
pub fn step_factor(amount: f32, m: &Moment, rank: usize) -> f32 {
    (1.0 + amount * STEP_JITTER * m.jitter(Channel::Step, 0, rank)).max(0.0)
}

/// 拍の位置と、直前のストロークからの間隔 [s] で決まる力の倍率
pub fn accent(amount: f32, beat: Option<f64>, since_last: Option<f32>) -> f32 {
    if amount <= 0.0 {
        return 1.0;
    }
    let mut g = 1.0;
    if let Some(b) = beat {
        let near = |grid: f64| {
            let x = b / grid;
            (x - x.round()).abs() * grid < GRID_TOLERANCE
        };
        if near(1.0) {
            g = ACCENT_DOWNBEAT;
        } else if near(0.5) {
            g = ACCENT_OFFBEAT;
        } else if near(0.25) {
            g = ACCENT_SIXTEENTH;
        }
    }
    if let Some(dt) = since_last.filter(|&dt| dt < FAST_IOI) {
        g *= FAST_FORCE + (1.0 - FAST_FORCE) * (dt / FAST_IOI).max(0.0);
    }
    (1.0 + amount * (g - 1.0)).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_position_gives_same_feel() {
        let m = Moment::new(Some(12.5), 120.0, 0, 48_000.0);
        let again = Moment::new(Some(12.5), 120.0, 999_999, 48_000.0);
        assert_eq!(feel(1.0, &m, 45, 4, true), feel(1.0, &again, 45, 4, true));
        let next = Moment::new(Some(13.0), 120.0, 0, 48_000.0);
        assert_ne!(feel(1.0, &m, 45, 4, true), feel(1.0, &next, 45, 4, true));
        assert_eq!(feel(0.0, &m, 45, 4, true), Feel::NONE);
    }

    #[test]
    fn feel_stays_within_the_table() {
        for i in 0..2000 {
            let m = Moment::new(Some(i as f64 * 0.37), 97.0, 0, 48_000.0);
            let f = feel(1.0, &m, (40 + i % 30) as u8, i % 6, true);
            assert!(f.pos.abs() <= POS_DRIFT + POS_JITTER);
            assert!(f.angle.abs() <= ANGLE_DRIFT + ANGLE_JITTER);
            assert!((f.force - 1.0).abs() <= FORCE_DRIFT + FORCE_JITTER + 1e-6);
            assert!((PRESS_MIN..=PRESS_MIN + PRESS_RANGE).contains(&f.press));
            let d = stroke_delay(1.0, &m, 0.0);
            assert!((0.0..=DELAY_MAX).contains(&d));
            // 先読みが十分あれば拍をはさむ
            let e = stroke_delay(1.0, &m, 0.03);
            assert!((-DELAY_MAX / 2.0..=DELAY_MAX / 2.0).contains(&e) && (d - e - DELAY_MAX / 2.0).abs() < 1e-7);
        }
    }

    #[test]
    fn drift_moves_slowly() {
        // 隣り合う 10 ms の差は、1 音ごとの揺らぎよりずっと小さい
        let mut max_step = 0f32;
        let mut spread = (f32::MAX, f32::MIN);
        for i in 0..3000 {
            let t = i as f64 * 0.01;
            let a = drift(Channel::Pos, t);
            max_step = max_step.max((drift(Channel::Pos, t + 0.01) - a).abs());
            spread = (spread.0.min(a), spread.1.max(a));
        }
        assert!(max_step < 0.02, "{max_step}");
        assert!(spread.1 - spread.0 > 0.5, "{spread:?}");
    }

    #[test]
    fn accents_follow_the_beat() {
        assert!(accent(1.0, Some(4.0), None) > accent(1.0, Some(4.5), None));
        assert!(accent(1.0, Some(4.5), None) > accent(1.0, Some(4.25), None));
        assert!(accent(1.0, None, Some(0.05)) < accent(1.0, None, Some(0.5)));
        assert_eq!(accent(0.0, Some(4.0), Some(0.01)), 1.0);
    }
}
