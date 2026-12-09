//! 出力トランス・キャビネット・マイク（docs/DESIGN.md §13.3, §13.4）。すべて線形なので元のレートで回す。
//!
//! - 出力トランス: 低域と高域の帯域
//! - スピーカーの最低共振 f_s: 箱に入れたときの低域の山と、その下の −12 dB/oct
//! - コーンの分割振動: 縁を固定した円板の曲げ振動とみなし、固有振動数の比（λ² の比）で山と谷を置く。
//!   基準の周波数は口径の 2 乗に反比例する（f ∝ h/a²·√(E/ρ)）。その上は急に落ちる
//! - マイク: 位置で高域の量（センター ↔ 端）、距離で床の反射のコムフィルタと近接効果

use std::f32::consts::PI;

use crate::util::filters::Biquad;

/// 12 インチのときの最低共振 [Hz] と分割振動の基準 [Hz]
const FS_12IN: f32 = 85.0;
const BREAKUP_12IN: f32 = 1400.0;
/// 縁を固定した円板の固有振動数の比（λ² = 10.22, 21.26, 34.88, 39.77, 51.04, 60.82）
const PLATE_RATIOS: [f32; 6] = [1.0, 2.08, 3.41, 3.89, 4.99, 5.95];
/// 分割振動の山（+）と谷（−）[dB]。ピストン運動と同相の山と逆相の谷が交互に来る
const PLATE_GAINS: [f32; 6] = [4.0, -5.0, 5.0, -4.0, 3.0, -3.0];
const PLATE_Q: f32 = 3.5;
/// 分割振動の何番目の上で急に落とすか（基準の何倍か）
const ROLLOFF_RATIO: f32 = 3.9;
/// キャビネットの中心の床からの高さ [m]
const CAB_HEIGHT: f32 = 0.35;
const SPEED_OF_SOUND: f32 = 343.0;
const FLOOR_REFLECTION: f32 = 0.7;
/// 反射の遅れを持てる長さ（192 kHz で 2 ms が収まる）
const DELAY_LEN: usize = 1024;

/// RBJ の双二次フィルタ
fn rbj(kind: &str, f: f32, q: f32, gain_db: f32, fs: f32) -> ([f32; 3], [f32; 2]) {
    let w = 2.0 * PI * (f / fs).min(0.49);
    let (sn, cs) = w.sin_cos();
    let alpha = sn / (2.0 * q);
    let a = 10f32.powf(gain_db / 40.0);
    let (b, a_) = match kind {
        "lp" => ([(1.0 - cs) / 2.0, 1.0 - cs, (1.0 - cs) / 2.0], [1.0 + alpha, -2.0 * cs, 1.0 - alpha]),
        "hp" => ([(1.0 + cs) / 2.0, -(1.0 + cs), (1.0 + cs) / 2.0], [1.0 + alpha, -2.0 * cs, 1.0 - alpha]),
        _ => (
            [1.0 + alpha * a, -2.0 * cs, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * cs, 1.0 - alpha / a],
        ),
    };
    let n = a_[0];
    ([b[0] / n, b[1] / n, b[2] / n], [a_[1] / n, a_[2] / n])
}

pub struct Cabinet {
    ot_hp: Biquad,
    ot_lp: Biquad,
    resonance: Biquad,
    plate: [Biquad; 6],
    rolloff: [Biquad; 2],
    /// マイクの位置による高域の量（1 次ローパス）
    mic_a: f32,
    mic_y: f32,
    /// 近接効果（低域の棚）
    prox_a: f32,
    prox_y: f32,
    prox_gain: f32,
    delay: [f32; DELAY_LEN],
    delay_pos: usize,
    reflect_delay: f32,
    reflect_gain: f32,
    key: [f32; 4],
}

impl Default for Cabinet {
    fn default() -> Self {
        Self {
            ot_hp: Biquad::default(),
            ot_lp: Biquad::default(),
            resonance: Biquad::default(),
            plate: [Biquad::default(); 6],
            rolloff: [Biquad::default(); 2],
            mic_a: 1.0,
            mic_y: 0.0,
            prox_a: 0.0,
            prox_y: 0.0,
            prox_gain: 0.0,
            delay: [0.0; DELAY_LEN],
            delay_pos: 0,
            reflect_delay: 1.0,
            reflect_gain: 0.0,
            key: [0.0; 4],
        }
    }
}

impl Cabinet {
    /// `size` はスピーカーの口径 [inch]、`mic_pos` 0 = センター … 1 = 端、`mic_dist` [m]
    pub fn update(&mut self, size: f32, mic_pos: f32, mic_dist: f32, fs: f32) {
        let key = [size, mic_pos, mic_dist, fs];
        if key == self.key {
            return;
        }
        self.key = key;
        let ny = 0.45 * fs;
        let (b, a) = rbj("hp", 60.0, 0.6, 0.0, fs);
        self.ot_hp.set(b, a);
        let (b, a) = rbj("lp", 15_000f32.min(ny), 0.6, 0.0, fs);
        self.ot_lp.set(b, a);

        let rel = 12.0 / size;
        let (b, a) = rbj("hp", (FS_12IN * rel).min(ny), 1.3, 0.0, fs);
        self.resonance.set(b, a);
        let base = BREAKUP_12IN * rel * rel;
        for (k, f) in self.plate.iter_mut().enumerate() {
            let fk = base * PLATE_RATIOS[k];
            // ナイキストより上の分割振動は無視する（小さすぎる口径）
            let g = if fk < ny { PLATE_GAINS[k] } else { 0.0 };
            let (b, a) = rbj("peak", fk.min(ny), PLATE_Q, g, fs);
            f.set(b, a);
        }
        let fr = (base * ROLLOFF_RATIO).min(ny);
        for (i, f) in self.rolloff.iter_mut().enumerate() {
            let (b, a) = rbj("lp", fr, [0.54, 1.31][i], 0.0, fs);
            f.set(b, a);
        }

        // センターキャップの正面は明るく、端へ行くほど高域が落ちる
        let mic_fc = (12_000f32.ln() + (2_500f32.ln() - 12_000f32.ln()) * mic_pos).exp() * rel;
        self.mic_a = 1.0 - (-2.0 * PI * mic_fc.min(ny) / fs).exp();
        // 近接効果: 近いほど 150 Hz より下が持ち上がる
        self.prox_a = 1.0 - (-2.0 * PI * 150.0 / fs).exp();
        self.prox_gain = (0.03 / mic_dist).min(2.0);
        // 床の反射: 経路の差だけ遅れ、距離に反比例して弱まる
        let path = (mic_dist * mic_dist + 4.0 * CAB_HEIGHT * CAB_HEIGHT).sqrt();
        self.reflect_delay = ((path - mic_dist) / SPEED_OF_SOUND * fs).clamp(1.0, (DELAY_LEN - 2) as f32);
        self.reflect_gain = FLOOR_REFLECTION * mic_dist / path;
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let mut y = self.ot_lp.process(self.ot_hp.process(x));
        y = self.resonance.process(y);
        for f in self.plate.iter_mut() {
            y = f.process(y);
        }
        for f in self.rolloff.iter_mut() {
            y = f.process(y);
        }
        self.mic_y += self.mic_a * (y - self.mic_y);
        y = self.mic_y;
        self.prox_y += self.prox_a * (y - self.prox_y);
        y += self.prox_gain * self.prox_y;

        // 床の反射（線形補間の分数遅延）
        self.delay_pos = (self.delay_pos + 1) % DELAY_LEN;
        self.delay[self.delay_pos] = y;
        let d = self.reflect_delay;
        let i = d as usize;
        let f = d - i as f32;
        let a = self.delay[(self.delay_pos + DELAY_LEN - i) % DELAY_LEN];
        let b = self.delay[(self.delay_pos + DELAY_LEN - i - 1) % DELAY_LEN];
        let refl = a + f * (b - a);
        (y + self.reflect_gain * refl) / (1.0 + self.reflect_gain)
    }

    pub fn reset(&mut self) {
        self.ot_hp.reset();
        self.ot_lp.reset();
        self.resonance.reset();
        for f in self.plate.iter_mut().chain(self.rolloff.iter_mut()) {
            f.reset();
        }
        self.mic_y = 0.0;
        self.prox_y = 0.0;
        self.delay.fill(0.0);
    }
}
