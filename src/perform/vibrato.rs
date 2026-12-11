//! ビブラート（docs/DESIGN.md §7.5）。
//!
//! 左手が押さえた弦を横に押し上げて戻す動き。ベンドと同じく張力を上げるので、音程は**上にだけ**揺れる
//! （押さえた音が下限）。手は 1 つなので、揺れの位相は押さえている弦すべてで共通にし、
//! 弦ごとには揺れの深さ（0 … 1 の包絡）だけを持つ。開放弦とミュート弦は揺れない。
//!
//! - Auto Vibrato: 長く伸ばした音に、遅れて少しずつかかる。単音と 2 音（ダブルストップ）だけ
//! - Mod Wheel（CC 1）: 押さえている弦すべてにすぐかかる。Auto と大きいほうが効く
//! - Humanize: 速さがゆっくり漂い、深さが 1 音ごとに少し違う

use super::humanize::{drift, Channel};
use crate::physics::NUM_STRINGS;
use crate::util::rng::hash_bipolar;

/// 音が始まってから Auto Vibrato がかかり始めるまで [s]
const AUTO_DELAY: f32 = 0.35;
/// かかり始めてから深さがそろうまで [s]
const AUTO_FADE: f32 = 0.6;
/// 押さえている弦がこれより多ければ（和音）Auto Vibrato をかけない
const AUTO_MAX_STRINGS: usize = 2;
/// 深さの包絡の時定数 [s]（指を離したとき・ホイールを動かしたときに音程が跳ばないように）
const ENV_TAU: f32 = 0.03;
/// Humanize = 1 のときの速さの漂い（±割合）
const RATE_DRIFT: f32 = 0.08;
/// Humanize = 1 のときの 1 音ごとの深さの違い（±割合）
const DEPTH_JITTER: f32 = 0.15;
/// これより浅ければ揺れていないとみなす（全部の弦がそうなら位相を頭に戻す）
const QUIET: f32 = 1e-4;

/// 1 本の弦の今の状態
#[derive(Clone, Copy, Default)]
pub struct VibString {
    /// 押さえていて（開放でもミュートでもなく）揺らせる
    pub fretted: bool,
    /// 今の音が始まってから [s]
    pub age: f32,
    /// 1 音ごとの揺らぎの種（音が始まった時刻など）
    pub key: u32,
}

/// ノブの値
#[derive(Clone, Copy)]
pub struct VibSettings {
    pub auto: f32,
    /// Mod Wheel（0 … 1）
    pub wheel: f32,
    /// 深さ 1 のときの上がり幅 [半音]
    pub depth: f32,
    /// [Hz]
    pub rate: f32,
    pub humanize: f32,
}

#[derive(Default)]
pub struct Vibrato {
    /// 手の揺れの位相（0 … 1）
    phase: f32,
    /// 弦ごとの深さの包絡（0 … 1）
    env: [f32; NUM_STRINGS],
    /// 弦ごとの今の上がり幅 [半音]
    offset: [f32; NUM_STRINGS],
}

impl Vibrato {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `dt` 秒進めて、弦ごとの音程の上がり幅 [半音] を返す。`time` は Humanize の漂いを読む時刻 [s]
    pub fn advance(&mut self, strings: &[VibString; NUM_STRINGS], set: &VibSettings, time: f64, dt: f32) -> [f32; NUM_STRINGS] {
        let fretted = strings.iter().filter(|s| s.fretted).count();
        let auto_ok = fretted <= AUTO_MAX_STRINGS;
        let h = set.humanize.max(0.0);
        let a = 1.0 - (-dt / ENV_TAU).exp();
        for (s, st) in strings.iter().enumerate() {
            let target = if st.fretted {
                let auto = if auto_ok { set.auto * smoothstep((st.age - AUTO_DELAY) / AUTO_FADE) } else { 0.0 };
                auto.max(set.wheel).clamp(0.0, 1.0)
            } else {
                0.0
            };
            self.env[s] += (target - self.env[s]) * a;
        }
        // どの弦も揺れていなければ、手は止まっている。次に揺らすときは押さえた音（下限）から始める
        if self.env.iter().all(|&e| e < QUIET) {
            self.phase = 0.0;
        } else {
            let rate = set.rate * (1.0 + RATE_DRIFT * h * drift(Channel::VibratoRate, time));
            self.phase = (self.phase + rate.max(0.1) * dt).fract();
        }
        // 押し上げて戻す。下限が押さえた音で、上にだけ揺れる
        let swing = 0.5 * (1.0 - (std::f32::consts::TAU * self.phase).cos());
        for (s, st) in strings.iter().enumerate() {
            let depth = set.depth * (1.0 + DEPTH_JITTER * h * hash_bipolar(0x7ab0 + s as u32, st.key));
            self.offset[s] = self.env[s] * depth.max(0.0) * swing;
        }
        self.offset
    }

    pub fn offsets(&self) -> [f32; NUM_STRINGS] {
        self.offset
    }
}

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(auto: f32, wheel: f32) -> VibSettings {
        VibSettings { auto, wheel, depth: 0.5, rate: 5.5, humanize: 0.0 }
    }

    /// 弦 0 だけ押さえて `secs` 秒進めたときの上がり幅の最小・最大
    fn range(set: &VibSettings, others: usize, from: f32, secs: f32) -> (f32, f32) {
        let mut v = Vibrato::default();
        let dt = 32.0 / 48_000.0;
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        let mut t = 0.0;
        while t < secs {
            let strings = std::array::from_fn(|s| VibString { fretted: s <= others, age: t, key: 1 });
            let o = v.advance(&strings, set, t as f64, dt)[0];
            if t >= from {
                lo = lo.min(o);
                hi = hi.max(o);
            }
            t += dt;
        }
        (lo, hi)
    }

    #[test]
    fn auto_vibrato_waits_then_swings_upward() {
        // 始めは揺れない
        let (_, hi) = range(&settings(1.0, 0.0), 0, 0.0, AUTO_DELAY);
        assert!(hi < 1e-6, "{hi}");
        // 伸ばすと、押さえた音から深さいっぱいまで上にだけ揺れる
        let (lo, hi) = range(&settings(1.0, 0.0), 0, 2.0, 3.0);
        assert!((0.0..0.01).contains(&lo), "{lo}");
        assert!((hi - 0.5).abs() < 0.02, "{hi}");
    }

    #[test]
    fn chords_need_the_wheel() {
        let (_, hi) = range(&settings(1.0, 0.0), 3, 0.0, 2.0);
        assert!(hi < 1e-6, "{hi}");
        let (_, hi) = range(&settings(0.0, 0.5), 3, 0.5, 2.0);
        assert!((hi - 0.25).abs() < 0.02, "{hi}");
    }

    #[test]
    fn open_strings_do_not_move() {
        let mut v = Vibrato::default();
        let strings = [VibString { fretted: false, age: 5.0, key: 0 }; NUM_STRINGS];
        for _ in 0..1000 {
            let o = v.advance(&strings, &settings(1.0, 1.0), 0.0, 1e-3);
            assert!(o.iter().all(|&x| x == 0.0));
        }
    }
}
