//! 6 本の弦、運指、ストローク、ピックアップの回路をまとめて鳴らす。

use crate::amp::Amp;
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
    rlc: Rlc,
    dc: DcBlocker,
    amp: Amp,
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
            rlc: Rlc::default(),
            dc,
            amp: Amp::new(fs),
            patch: Patch::default(),
            buf: [0.0; BLOCK],
        }
    }

    pub fn note_on(&mut self, note: u8, velocity: f32) {
        // 同じノートがすでに押さえられていれば、その弦で弾き直す
        let existing = (0..NUM_STRINGS).find(|&s| self.held[s] == Some(note));
        let (s, fret) = match existing {
            Some(s) => (s, note - self.strings[s].open_note()),
            None => {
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
        self.bend = 0.0;
    }

    pub fn active_strings(&self) -> usize {
        self.strings.iter().filter(|s| s.is_sounding()).count()
    }

    /// 今どの弦のどのフレットを押さえているか（弦 0 = 1 弦）
    pub fn held_notes(&self) -> [Option<u8>; NUM_STRINGS] {
        self.held
    }

    /// モノラルの出力（アンプを切っていれば DI）を両チャンネルに書く
    pub fn render(&mut self, patch: &Patch, left: &mut [f32], right: &mut [f32]) {
        self.patch = *patch;
        self.rlc.update(patch, self.fs);
        let bend = self.bend * patch.bend_range;
        let mut start = 0;
        while start < left.len() {
            let len = BLOCK.min(left.len() - start);
            let buf = &mut self.buf[..len];
            buf.fill(0.0);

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
                string.process(buf);
            }

            for x in buf.iter_mut() {
                *x = self.dc.process(self.rlc.process(*x)) * OUTPUT_SCALE;
            }
            if patch.amp_on {
                self.amp.process(patch, buf);
            }
            for (i, x) in buf.iter().enumerate() {
                left[start + i] = x * patch.gain;
                right[start + i] = x * patch.gain;
            }
            self.clock += len as u64;
            start += len;
        }
    }
}
