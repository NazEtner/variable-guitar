//! コーラス（docs/DESIGN.md §14）。ステレオ。
//! 7 ms 前後の遅延を左右で 90° ずらした LFO で揺らし、BBD 風に揺らした音だけ高域を落とす。

use std::f32::consts::{PI, TAU};

const BASE_S: f32 = 0.007;
const DEPTH_S: f32 = 0.004;
const WET_LP_HZ: f32 = 7000.0;
const MAX_S: f32 = 0.02;

pub struct Chorus {
    buf: [Box<[f32]>; 2],
    pos: usize,
    phase: f32,
    lp: [f32; 2],
}

impl Chorus {
    pub fn new(fs: f32) -> Self {
        let n = (MAX_S * fs) as usize + 4;
        Self { buf: [vec![0.0; n].into(), vec![0.0; n].into()], pos: 0, phase: 0.0, lp: [0.0; 2] }
    }

    pub fn reset(&mut self) {
        for b in self.buf.iter_mut() {
            b.fill(0.0);
        }
        self.lp = [0.0; 2];
    }

    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], rate: f32, depth: f32, mix: f32, fs: f32) {
        let n = self.buf[0].len();
        let lp_a = 1.0 - (-2.0 * PI * WET_LP_HZ / fs).exp();
        let dphi = TAU * rate / fs;
        for (xl, xr) in l.iter_mut().zip(r.iter_mut()) {
            self.pos = (self.pos + 1) % n;
            let xs = [*xl, *xr];
            for ch in 0..2 {
                self.buf[ch][self.pos] = xs[ch];
                let lfo = (self.phase + ch as f32 * 0.5 * PI).sin();
                let d = ((BASE_S + DEPTH_S * depth * lfo) * fs).clamp(1.0, (n - 2) as f32);
                let i = d as usize;
                let f = d - i as f32;
                let a = self.buf[ch][(self.pos + n - i) % n];
                let b = self.buf[ch][(self.pos + n - i - 1) % n];
                self.lp[ch] += lp_a * (a + f * (b - a) - self.lp[ch]);
            }
            self.phase = (self.phase + dphi) % TAU;
            let norm = 1.0 / (1.0 + 0.5 * mix);
            *xl = (xs[0] + mix * self.lp[0]) * norm;
            *xr = (xs[1] + mix * self.lp[1]) * norm;
        }
    }
}
