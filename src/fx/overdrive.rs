//! オーバードライブ（ペダル、docs/DESIGN.md §14）。Tube Screamer 型の回路。
//!
//! 非反転増幅の帰還に、抵抗 Rf = 51 kΩ + Drive·500 kΩ、コンデンサ 51 pF、逆並列のシリコンダイオードが並ぶ。
//! 反転入力からグラウンドへは 4.7 kΩ と 0.047 μF（720 Hz のハイパス）なので、低域は歪まず素通りする。
//!
//! ```text
//! 帰還の電圧 v:  i = v/Rf + Cf dv/dt + 2 I_s sinh(v / n V_T)、  i = HP(x) / 4.7 kΩ
//! 出力:        x + v → トーン（可変のローパス）→ レベル
//! ```
//!
//! v は毎サンプルニュートン法で解く。ダイオードの折れ目で折り返しが出るので 4 倍のレートで回す。

use std::f32::consts::PI;

use crate::amp::oversample::{Oversampler, FACTOR};

const R_IN: f32 = 4.7e3;
const HP_HZ: f32 = 720.0;
const R_FIXED: f32 = 51e3;
const R_DRIVE: f32 = 500e3;
const C_FB: f32 = 51e-12;
/// 1N914 相当
const I_S: f32 = 2.52e-9;
const N_VT: f32 = 1.752 * 0.025_85;
/// 電源 9 V の電池で動く OP アンプの出力の振れ幅 [V]
const RAIL: f32 = 4.0;
/// 出力のボリュームの位置。Level 0 dB で、Drive の中ほどがバイパスと同じくらいの大きさになる
const OUTPUT_TRIM: f32 = 0.2;
/// トーン（0 … 1）のローパスの範囲 [Hz]
const TONE_MIN_HZ: f32 = 700.0;
const TONE_MAX_HZ: f32 = 7000.0;

pub struct Overdrive {
    os: Oversampler,
    hp_x: f32,
    hp_y: f32,
    v: f32,
    tone_y: f32,
    dc_x: f32,
    dc_y: f32,
}

impl Default for Overdrive {
    fn default() -> Self {
        Self { os: Oversampler::new(), hp_x: 0.0, hp_y: 0.0, v: 0.0, tone_y: 0.0, dc_x: 0.0, dc_y: 0.0 }
    }
}

impl Overdrive {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `drive` / `tone` 0 … 1、`level` 出力の倍率、`fs` 元のサンプルレート
    pub fn process(&mut self, buf: &mut [f32], drive: f32, tone: f32, level: f32, fs: f32) {
        let hi = fs * FACTOR as f32;
        let dt = 1.0 / hi;
        // Drive は A カーブの可変抵抗
        let rf = R_FIXED + R_DRIVE * (10f32.powf(2.0 * drive.clamp(0.0, 1.0)) - 1.0) / 99.0;
        let hp_r = (-2.0 * PI * HP_HZ / hi).exp();
        let tone_hz = TONE_MIN_HZ * (TONE_MAX_HZ / TONE_MIN_HZ).powf(tone.clamp(0.0, 1.0));
        let tone_a = 1.0 - (-2.0 * PI * tone_hz / fs).exp();
        let dc_r = (-2.0 * PI * 10.0 / fs).exp();
        let g_c = C_FB / dt;
        for x in buf.iter_mut() {
            let mut up = [0.0; FACTOR];
            self.os.up(*x, &mut up);
            for u in up.iter_mut() {
                // 反転入力側の 720 Hz のハイパスを流れる電流
                let hp = *u - self.hp_x + hp_r * self.hp_y;
                self.hp_x = *u;
                self.hp_y = hp;
                let i = hp / R_IN;
                // f(v) = v/Rf + Cf (v − v_prev)/dt + 2 Is sinh(v/nVt) − i = 0
                let vp = self.v;
                let mut v = vp;
                for _ in 0..6 {
                    let e = (v / N_VT).clamp(-40.0, 40.0).exp();
                    let sinh = 0.5 * (e - 1.0 / e);
                    let cosh = 0.5 * (e + 1.0 / e);
                    let f = v / rf + g_c * (v - vp) + 2.0 * I_S * sinh - i;
                    let df = 1.0 / rf + g_c + 2.0 * I_S * cosh / N_VT;
                    v -= f / df;
                }
                self.v = v;
                let out = *u + v;
                *u = RAIL * (out / RAIL).tanh();
            }
            let y = self.os.down(&up);
            self.tone_y += tone_a * (y - self.tone_y);
            let d = self.tone_y - self.dc_x + dc_r * self.dc_y;
            self.dc_x = self.tone_y;
            self.dc_y = d;
            *x = d * OUTPUT_TRIM * level;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_softly_and_passes_bass() {
        let fs = 48_000.0;
        let run = |f: f32, amp: f32| {
            let mut od = Overdrive::default();
            let n = 24_000;
            let mut b: Vec<f32> = (0..n).map(|i| amp * (2.0 * PI * f * i as f32 / fs).sin()).collect();
            for c in b.chunks_mut(32) {
                od.process(c, 1.0, 1.0, 1.0, fs);
            }
            assert!(b.iter().all(|v| v.is_finite()));
            b[n / 2..].iter().fold(0f32, |m, v| m.max(v.abs()))
        };
        // 1 kHz は大きく増幅されるがダイオードで頭打ちになる（約 1 V 前後）
        let loud = run(1000.0, 0.5) / OUTPUT_TRIM;
        assert!(loud > 0.6 && loud < 2.0, "loud {loud}");
        // 低域は帰還のハイパスで増幅されにくい
        let bass = run(60.0, 0.05);
        let mid = run(1000.0, 0.05);
        assert!(bass < mid * 0.6, "bass {bass} mid {mid}");
    }
}
