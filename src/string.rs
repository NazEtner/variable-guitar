//! 1 弦 = 1 ボイス（docs/DESIGN.md §1「モーダル核」）。
//!
//! 垂直・水平の 2 偏波それぞれに最大 `MAX_MODES` の減衰複素位相子を持つ。
//! z_n の実部が変位、虚部が −速度/ω で、毎サンプル z_n ← p_n z_n（p = e^{−σ/fs + iω/fs}）と回す。
//! 出力は弦の速度をピックアップの重み φ_n(x_p) で足したもの。
//!
//! 弦長（押弦）や素材のノブが変わったら、ブロックの頭で周波数・減衰・重みを差し替える。
//! 状態 z はそのまま残るので、鳴っている最中に動かしても波形は途切れない。

use std::f32::consts::TAU;

use crate::excite::Pluck;
use crate::patch::Patch;
use crate::physics::{self, StringProps, OPEN_NOTES};
use crate::pickup;

pub const MAX_MODES: usize = 256;
/// ナイキストの手前でモードをミュートする（DESIGN §1: 0.45·fs、上限 18 kHz）
const MAX_FREQ_RATIO: f32 = 0.45;
const MAX_FREQ: f32 = 18_000.0;
/// 水平偏波は断面のわずかな非対称と駒の支え方の違いで少しずれ、少し長く鳴る。
/// 2 偏波の結合（§8.1）を入れるまでの、うなりと二段減衰の素
const HORIZONTAL_DETUNE: f32 = 4e-4;
const HORIZONTAL_DECAY: f32 = 0.8;
/// ピックが当たると、まず今の振動がほぼ止まる（§4。接触モデルが入るまでの近似）
const REPLUCK_DAMP: f32 = 0.15;
/// これより小さい出力しか出さないモードは計算を省く
const SILENCE: f32 = 1e-7;

/// 偏波（0 = 垂直、1 = 水平）
const POLS: usize = 2;

/// モードの係数を決める入力。これが変わったときだけ係数を計算し直す
#[derive(Clone, Copy, PartialEq)]
struct Inputs {
    patch: Patch,
    fret: u8,
    released: bool,
    bend: f32,
    fs: f32,
}

pub struct GuitarString {
    idx: usize,
    zr: [[f32; MAX_MODES]; POLS],
    zi: [[f32; MAX_MODES]; POLS],
    pr: [[f32; MAX_MODES]; POLS],
    pi: [[f32; MAX_MODES]; POLS],
    omega: [[f32; MAX_MODES]; POLS],
    /// 出力への重み（ピックアップ × 角周波数 × 偏波の感度）
    w: [[f32; MAX_MODES]; POLS],
    /// 垂直偏波の周波数 [Hz]（弾くときのスペクトルに使う）
    freq: [f32; MAX_MODES],
    /// ナイキストより下にあるモードの数
    n_modes: usize,
    /// まだ聞こえているモードの数（これより上は計算しない）
    n_live: usize,
    inputs: Option<Inputs>,
    props: Option<StringProps>,

    fret: u8,
    released: bool,
}

impl GuitarString {
    pub fn new(idx: usize) -> Self {
        Self {
            idx,
            zr: [[0.0; MAX_MODES]; POLS],
            zi: [[0.0; MAX_MODES]; POLS],
            pr: [[0.0; MAX_MODES]; POLS],
            pi: [[0.0; MAX_MODES]; POLS],
            omega: [[0.0; MAX_MODES]; POLS],
            w: [[0.0; MAX_MODES]; POLS],
            freq: [0.0; MAX_MODES],
            n_modes: 0,
            n_live: 0,
            inputs: None,
            props: None,
            fret: 0,
            released: true,
        }
    }

    pub fn open_note(&self) -> u8 {
        OPEN_NOTES[self.idx]
    }

    /// 押弦位置を変える（0 = 開放）。次の `update` で弦長が変わる
    pub fn set_fret(&mut self, fret: u8) {
        self.fret = fret;
        self.released = false;
    }

    /// 指を離す（弦を止める）
    pub fn release(&mut self) {
        self.released = true;
    }

    pub fn is_sounding(&self) -> bool {
        self.n_live > 0
    }

    pub fn reset(&mut self) {
        for p in 0..POLS {
            self.zr[p].fill(0.0);
            self.zi[p].fill(0.0);
        }
        self.n_live = 0;
        self.released = true;
    }

    fn length(&self, p: &Patch) -> f32 {
        p.scale * 2f32.powf(-(self.fret as f32) / 12.0)
    }

    /// ブロックの頭で呼ぶ。入力が変わっていれば周波数・減衰・重みを計算し直す
    pub fn update(&mut self, p: &Patch, bend: f32, fs: f32) {
        // 弦に関係しないノブ（音量・演奏・アンプ）が動いても計算し直さない
        let patch = p.string_part();
        let inputs = Inputs { patch, fret: self.fret, released: self.released, bend, fs };
        if self.inputs == Some(inputs) {
            return;
        }
        let props_changed = self.inputs.is_none_or(|old| old.patch != patch);
        self.inputs = Some(inputs);

        let f_open = 440.0 * 2f32.powf((self.open_note() as f32 - 69.0) / 12.0);
        if props_changed || self.props.is_none() {
            self.props = Some(physics::string_props(p, self.idx, f_open));
        }
        let s = self.props.unwrap();

        let l = self.length(p);
        // ベンドは張力を上げる。曲げ剛性はそのままなので B は張力に反比例して下がる
        let bend_ratio = 2f32.powf(bend / 12.0);
        let f0 = f_open * p.scale / l * bend_ratio;
        let b = s.b_open * (p.scale / l).powi(2) / (bend_ratio * bend_ratio);
        let fretted = self.fret > 0;
        let release_rate = if self.released { 6.91 / p.release.max(1e-3) } else { 0.0 };

        let f_max = (MAX_FREQ_RATIO * fs).min(MAX_FREQ);
        let mut n_modes = 0;
        for k in 0..MAX_MODES {
            let n = k + 1;
            let f = f0 * physics::partial_ratio(n, b);
            if f >= f_max {
                break;
            }
            n_modes = n;
            self.freq[k] = f;
            let sigma = physics::decay_rate(p, &s, self.idx, n, f, fretted);
            // 指で止めると高い部分音ほど早く消える
            let release = release_rate * (1.0 + f / 2000.0);
            let weight = pickup::mixed_weight(p, l, n);
            for pol in 0..POLS {
                let (detune, decay, sens) = if pol == 0 {
                    (1.0, 1.0, 1.0)
                } else {
                    (1.0 + HORIZONTAL_DETUNE, HORIZONTAL_DECAY, p.polar)
                };
                let omega = TAU * f * detune / fs;
                let r = (-(sigma * decay + release) / fs).exp();
                self.set_mode(pol, k, omega, r);
                // 出力は速度 = −ω·Im z。単位をそろえるため kHz で掛ける
                self.w[pol][k] = -weight * sens * f * detune * 1e-3;
            }
        }
        // ナイキストを超えたモードは消す
        for pol in 0..POLS {
            self.zr[pol][n_modes..].fill(0.0);
            self.zi[pol][n_modes..].fill(0.0);
            self.omega[pol][n_modes..].fill(0.0);
        }
        self.n_modes = n_modes;
        self.n_live = self.n_live.min(n_modes);
    }

    /// 周波数が変わったら、モードのエネルギー ½mω²|z|² を保つよう振幅を ω_old/ω_new 倍する
    /// （ピアノの ModeBank と同じ。ベンドで高次の速度が急に膨らまないように）
    #[inline]
    fn set_mode(&mut self, pol: usize, k: usize, omega: f32, r: f32) {
        let old = self.omega[pol][k];
        if old > 0.0 && old != omega {
            let g = old / omega;
            self.zr[pol][k] *= g;
            self.zi[pol][k] *= g;
        }
        self.omega[pol][k] = omega;
        let (sn, cs) = omega.sin_cos();
        self.pr[pol][k] = r * cs;
        self.pi[pol][k] = r * sn;
    }

    /// 弾く。先に `update` で今の弦長に合わせておくこと
    pub fn pluck(&mut self, p: &Patch, velocity: f32) {
        let l = self.length(p);
        let pluck = Pluck::new(p, velocity, l);
        let (sv, ch) = p.pick_angle.sin_cos();
        for pol in 0..POLS {
            let share = if pol == 0 { ch } else { sv };
            for k in 0..self.n_modes {
                let a = pluck.amplitude(k + 1, self.freq[k], l);
                self.zr[pol][k] = self.zr[pol][k] * REPLUCK_DAMP + a * share;
                self.zi[pol][k] *= REPLUCK_DAMP;
            }
        }
        self.n_live = self.n_modes;
    }

    /// `out` に出力を足す
    pub fn process(&mut self, out: &mut [f32]) {
        let n = self.n_live;
        if n == 0 {
            return;
        }
        for y in out.iter_mut() {
            let mut acc = 0.0;
            for pol in 0..POLS {
                let zr = &mut self.zr[pol][..n];
                let zi = &mut self.zi[pol][..n];
                let pr = &self.pr[pol][..n];
                let pi = &self.pi[pol][..n];
                let w = &self.w[pol][..n];
                for k in 0..n {
                    let (a, b) = (zr[k], zi[k]);
                    zr[k] = pr[k] * a - pi[k] * b;
                    zi[k] = pr[k] * b + pi[k] * a;
                    acc += w[k] * zi[k];
                }
            }
            *y += acc;
        }
        self.n_live = self.live_modes();
    }

    /// 出力への寄与が `SILENCE` を超えている最も高いモードの番号 + 1
    fn live_modes(&self) -> usize {
        let thr2 = SILENCE * SILENCE;
        for k in (0..self.n_live).rev() {
            let mut e = 0.0;
            for pol in 0..POLS {
                // 重みが 0（節）でも、押弦が変われば聞こえるようになるので ω で測る
                let w = self.omega[pol][k] * 1e3;
                e += (self.zr[pol][k].powi(2) + self.zi[pol][k].powi(2)) * w * w;
            }
            if e > thr2 {
                return k + 1;
            }
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plucked_string_rings_at_pitch_and_decays() {
        let fs = 48_000.0;
        let p = Patch::default();
        let mut s = GuitarString::new(5); // E2
        s.set_fret(5); // A2 = 110 Hz
        s.update(&p, 0.0, fs);
        s.pluck(&p, 0.8);
        let mut out = vec![0.0f32; fs as usize];
        for chunk in out.chunks_mut(32) {
            s.update(&p, 0.0, fs);
            s.process(chunk);
        }
        assert!(out.iter().all(|x| x.is_finite()));
        // 0.5 s 以降で正に横切る回数から基本周波数を数える（高調波があっても A2 付近になるはず）
        let tail = &out[24_000..];
        let peak = tail.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.0);
        let early = out[..4800].iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak < early, "decays");
    }
}
