//! コンプレッサー（ペダル、docs/DESIGN.md §14）。
//!
//! 包絡で利得を変えるフィードフォワード型。強く弾くと抑え、減衰するにつれて持ち上げてサステインを伸ばす。
//! 包絡はピークを追い、Attack の時間をかけて抑え始めるので、ピッキングの粒は少し通る。

/// Sustain 0 … 1 で、抑え始める大きさ（DI の 1.0 = 1 V に対して）と比
const THRESHOLD_AT_0: f32 = 0.25;
const THRESHOLD_DB_RANGE: f32 = 30.0;
const RATIO_AT_0: f32 = 2.0;
const RATIO_RANGE: f32 = 10.0;
const RELEASE_S: f32 = 0.25;
/// この大きさ [V]（ピッキングの後の、鳴っている間のふつうの包絡）の音は素通りの音量になるよう、出力を持ち上げる
const REFERENCE: f32 = 0.07;

#[derive(Default)]
pub struct Compressor {
    env: f32,
    att: f32,
    rel: f32,
    key: (f32, f32),
}

impl Compressor {
    pub fn reset(&mut self) {
        self.env = 0.0;
    }

    /// `attack` [s]、`level` 出力の倍率
    pub fn process(&mut self, buf: &mut [f32], sustain: f32, attack: f32, level: f32, fs: f32) {
        if self.key != (attack, fs) {
            self.key = (attack, fs);
            self.att = 1.0 - (-1.0 / (attack.max(1e-4) * fs)).exp();
            self.rel = 1.0 - (-1.0 / (RELEASE_S * fs)).exp();
        }
        let thr = THRESHOLD_AT_0 * 10f32.powf(-sustain * THRESHOLD_DB_RANGE / 20.0);
        let slope = 1.0 - 1.0 / (RATIO_AT_0 + RATIO_RANGE * sustain);
        let makeup = (REFERENCE / thr).max(1.0).powf(slope);
        for x in buf.iter_mut() {
            let a = x.abs();
            let k = if a > self.env { self.att } else { self.rel };
            self.env += k * (a - self.env);
            let over = (self.env / thr).max(1.0);
            *x *= over.powf(-slope) * makeup * level;
        }
    }
}
