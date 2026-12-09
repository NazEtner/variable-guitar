//! 6 本の弦、運指、ストローク、ピックアップの回路をまとめて鳴らす。

use crate::amp::Amp;
use crate::body::Body;
use crate::fx::{chorus::Chorus, comp::Compressor, delay, delay::Delay, overdrive::Overdrive, reverb};
use crate::patch::Patch;
use crate::perform::Fingering;
use crate::physics::NUM_STRINGS;
use crate::pickup::Rlc;
use crate::string::GuitarString;
use crate::util::filters::DcBlocker;

/// 係数を計算し直す単位 [サンプル]（DESIGN §1: 32 サンプルごと）
pub const BLOCK: usize = 32;
/// これ以内に来たノートオンは同じ和音としてストロークにする [s]
const CHORD_WINDOW: f32 = 0.004;
/// ストロークで隣の弦までの遅れ（Strum Spread = 1、ベロシティ 0.5 のとき）[s]
const STRUM_STEP: f32 = 0.012;
/// 出力の基準の大きさ（強く弾いて −10 dBFS 前後になるように）
const OUTPUT_SCALE: f32 = 500.0;

#[derive(Clone, Copy)]
struct Pending {
    velocity: f32,
    fret: u8,
    /// 弾く時刻 [サンプル]
    at: u64,
}

pub struct Engine {
    fs: f32,
    strings: [GuitarString; NUM_STRINGS],
    /// 弦ごとに今押さえているノート（離したら None）
    held: [Option<u8>; NUM_STRINGS],
    /// まだ弾いていない（ストロークの途中の）ノート
    pending: [Option<Pending>; NUM_STRINGS],
    fingering: Fingering,
    /// 今の和音の始まりの時刻 [サンプル]
    chord_start: u64,
    clock: u64,
    /// ピッチベンド（−1 … 1）
    bend: f32,
    body: Body,
    rlc: Rlc,
    dc: DcBlocker,
    amp: Amp,
    comp: Compressor,
    od: Overdrive,
    chorus: Chorus,
    delay: Delay,
    reverb: reverb::Reverb,
    /// ホストのテンポ [BPM]（ディレイの音価に使う）
    tempo: f32,
    right: [f32; BLOCK],
    /// 直前の render で受け取ったパラメータ（ノートオンのときに使う）
    patch: Patch,
    buf: [f32; BLOCK],
}

impl Engine {
    pub fn new(fs: f32) -> Self {
        let mut dc = DcBlocker::default();
        dc.set_cutoff(10.0, fs);
        Self {
            fs,
            strings: std::array::from_fn(GuitarString::new),
            held: [None; NUM_STRINGS],
            pending: [None; NUM_STRINGS],
            fingering: Fingering::default(),
            chord_start: 0,
            clock: 0,
            bend: 0.0,
            body: Body::new(),
            rlc: Rlc::default(),
            dc,
            amp: Amp::new(fs),
            comp: Compressor::default(),
            od: Overdrive::default(),
            chorus: Chorus::new(fs),
            delay: Delay::new(fs),
            reverb: reverb::Reverb::new(fs),
            tempo: 120.0,
            right: [0.0; BLOCK],
            patch: Patch::default(),
            buf: [0.0; BLOCK],
        }
    }

    pub fn note_on(&mut self, note: u8, velocity: f32) {
        self.note_on_string(note, velocity, None);
    }

    /// 弦を指定して弾く（0 = 1 弦。None なら運指で決める）。その弦で出せない音なら鳴らさない
    pub fn note_on_string(&mut self, note: u8, velocity: f32, string: Option<usize>) {
        // 同じノートがすでに押さえられていれば、その弦で弾き直す
        let existing = (0..NUM_STRINGS).find(|&s| self.held[s] == Some(note));
        let (s, fret) = match (string, existing) {
            (Some(s), _) if s < NUM_STRINGS => {
                match note.checked_sub(self.strings[s].open_note()) {
                    Some(f) if f <= crate::perform::MAX_FRET => (s, f),
                    _ => return,
                }
            }
            (_, Some(s)) => (s, note - self.strings[s].open_note()),
            _ => {
                let busy = std::array::from_fn(|s| self.held[s].is_some());
                match self.fingering.choose(note, &busy, self.patch.position_preference) {
                    Some(c) => c,
                    None => return,
                }
            }
        };
        self.held[s] = Some(note);

        // 和音なら低い弦から順に遅らせて弾く（ストローク）
        let window = (CHORD_WINDOW * self.fs) as u64;
        if self.clock > self.chord_start + window {
            self.chord_start = self.clock;
        }
        self.pending[s] = Some(Pending { velocity, fret, at: self.clock });
        self.schedule_strum();
    }

    /// 今の和音のうちまだ弾いていない弦に、低い弦から順に弾く時刻を割り振る
    fn schedule_strum(&mut self) {
        let mut rank = 0u64;
        let mut vel_sum = 0.0;
        let mut count = 0;
        for p in self.pending.iter().flatten() {
            vel_sum += p.velocity;
            count += 1;
        }
        if count == 0 {
            return;
        }
        // 強く弾くほど速く振り抜く
        let vel = vel_sum / count as f32;
        let step = STRUM_STEP * self.patch.strum_spread * (1.5 - vel) * self.fs;
        let start = self.chord_start;
        for s in (0..NUM_STRINGS).rev() {
            if let Some(p) = &mut self.pending[s] {
                p.at = start + (rank as f32 * step) as u64;
                rank += 1;
            }
        }
    }

    pub fn note_off(&mut self, note: u8) {
        for s in 0..NUM_STRINGS {
            if self.held[s] == Some(note) {
                self.held[s] = None;
                if self.pending[s].take().is_none() {
                    self.strings[s].release();
                }
            }
        }
    }

    pub fn set_tempo(&mut self, bpm: f32) {
        if bpm.is_finite() && bpm > 0.0 {
            self.tempo = bpm;
        }
    }

    /// −1 … 1（ベンドの幅は Patch::bend_range）
    pub fn set_pitch_bend(&mut self, value: f32) {
        self.bend = value.clamp(-1.0, 1.0);
    }

    pub fn all_notes_off(&mut self) {
        for s in 0..NUM_STRINGS {
            self.held[s] = None;
            self.pending[s] = None;
            self.strings[s].release();
        }
    }

    pub fn reset(&mut self) {
        for s in self.strings.iter_mut() {
            s.reset();
        }
        self.held = [None; NUM_STRINGS];
        self.pending = [None; NUM_STRINGS];
        self.fingering.reset();
        self.rlc.reset();
        self.dc.reset();
        self.amp.reset();
        self.comp.reset();
        self.od.reset();
        self.chorus.reset();
        self.delay.reset();
        self.reverb.reset();
        self.body.reset();
        self.bend = 0.0;
    }

    pub fn active_strings(&self) -> usize {
        self.strings.iter().filter(|s| s.is_sounding()).count()
    }

    /// 今どの弦のどのフレットを押さえているか（弦 0 = 1 弦）
    pub fn held_notes(&self) -> [Option<u8>; NUM_STRINGS] {
        self.held
    }

    /// 弦と駒・ネックを 1 サンプルずつ結合して進め、`buf[..len]` に弦の出力を書く
    fn render_strings(&mut self, len: usize) {
        self.body.prepare(std::array::from_fn(|s| self.strings[s].coupling()));
        // 弦と駒・ネックを 1 サンプルずつ結合して進める
        let mut fb = [[0.0; 2]; NUM_STRINGS];
        let mut fnut = [[0.0; 2]; NUM_STRINGS];
        let mut dvb = [[0.0; 2]; NUM_STRINGS];
        let mut dvn = [[0.0; 2]; NUM_STRINGS];
        for y in self.buf[..len].iter_mut() {
            let mut acc = 0.0;
            for s in 0..NUM_STRINGS {
                let (out, b, n) = self.strings[s].step();
                acc += out;
                fb[s] = b;
                fnut[s] = n;
            }
            self.body.step(&fb, &fnut, &mut dvb, &mut dvn);
            for s in 0..NUM_STRINGS {
                self.strings[s].set_pending(dvb[s], dvn[s]);
            }
            *y = acc + self.body.output_correction(&dvb, &dvn);
        }
        for s in self.strings.iter_mut() {
            s.end_block();
        }
    }

    /// ステレオの出力を書く（アンプもエフェクトも切っていれば、両チャンネルとも DI）
    pub fn render(&mut self, patch: &Patch, left: &mut [f32], right: &mut [f32]) {
        self.patch = *patch;
        self.rlc.update(patch, self.fs);
        let bend = self.bend * patch.bend_range;
        let mut start = 0;
        while start < left.len() {
            let len = BLOCK.min(left.len() - start);

            for s in 0..NUM_STRINGS {
                let string = &mut self.strings[s];
                match self.pending[s] {
                    Some(p) if p.at <= self.clock => {
                        self.pending[s] = None;
                        string.set_fret(p.fret);
                        string.update(patch, bend, self.fs);
                        string.pluck(patch, p.velocity);
                    }
                    _ => string.update(patch, bend, self.fs),
                }
            }
            let frets = std::array::from_fn(|s| self.strings[s].fret());
            self.body.update(patch, frets, self.fs);

            // 何も鳴っていなければ（DAW で止まっているあいだ）弦とボディの計算を省く
            let idle = self.strings.iter().all(|s| !s.is_sounding()) && self.body.is_quiet();
            if !idle {
                self.render_strings(len);
            } else {
                self.buf[..len].fill(0.0);
            }
            let fs = self.fs;
            let buf = &mut self.buf[..len];
            let rbuf = &mut self.right[..len];
            for x in buf.iter_mut() {
                *x = self.dc.process(self.rlc.process(*x)) * OUTPUT_SCALE;
            }
            // ペダル（モノラル）→ アンプとキャビネット（ここからステレオ）→ 空間系
            if patch.comp_on {
                self.comp.process(buf, patch.comp_sustain, patch.comp_attack, patch.comp_level, fs);
            }
            if patch.od_on {
                self.od.process(buf, patch.od_drive, patch.od_tone, patch.od_level, fs);
            }
            if patch.amp_on {
                self.amp.process(patch, buf, rbuf);
            } else {
                rbuf.copy_from_slice(buf);
            }
            if patch.chorus_on {
                self.chorus.process(buf, rbuf, patch.chorus_rate, patch.chorus_depth, patch.chorus_mix, fs);
            }
            if patch.delay_on {
                let beats = delay::SYNC_BEATS[(patch.delay_sync as usize).min(delay::SYNC_BEATS.len() - 1)];
                let time = if beats > 0.0 { beats * 60.0 / self.tempo } else { patch.delay_time };
                self.delay.process(buf, rbuf, time, patch.delay_feedback, patch.delay_tone, patch.delay_mix, fs);
            }
            let kind = reverb::SpaceKind::ALL[(patch.reverb_type as usize).min(reverb::SpaceKind::ALL.len() - 1)];
            self.reverb.configure(kind, patch.reverb_tail);
            self.reverb.process(buf, rbuf, patch.reverb_mix);
            for i in 0..len {
                left[start + i] = buf[i] * patch.gain;
                right[start + i] = rbuf[i] * patch.gain;
            }
            self.clock += len as u64;
            start += len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn energy(e: &mut Engine, p: &Patch, secs: f32) -> f32 {
        let n = (secs * 48_000.0) as usize;
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        e.render(p, &mut l, &mut r);
        l.iter().map(|x| x * x).sum::<f32>() / n as f32
    }

    #[test]
    fn heavy_coupling_stays_finite_and_drains_faster() {
        let mut tail = [0.0; 2];
        for (i, mobility) in [1e-4, 1e-1].into_iter().enumerate() {
            let p = Patch { bridge_mobility: mobility, amp_on: false, ..Patch::default() };
            let mut e = Engine::new(48_000.0);
            energy(&mut e, &p, 0.01);
            for note in [40, 45, 50, 55, 59, 64] {
                e.note_on(note, 1.0);
            }
            let head = energy(&mut e, &p, 0.5);
            energy(&mut e, &p, 2.0);
            tail[i] = energy(&mut e, &p, 0.5) / head;
            assert!(tail[i].is_finite() && tail[i] < 1.0, "mobility {mobility}: {}", tail[i]);
        }
        // 駒が動きやすいほど弦のエネルギーが早く抜ける
        assert!(tail[1] < tail[0] * 0.5, "{tail:?}");
    }

    #[test]
    fn idle_engine_outputs_silence() {
        let p = Patch::default();
        let mut e = Engine::new(48_000.0);
        assert_eq!(energy(&mut e, &p, 0.1), 0.0);
    }
}
