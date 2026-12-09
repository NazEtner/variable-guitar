//! 割り当て不要で決定的な疑似乱数（xorshift32）。
//! オーディオスレッドでも使えるよう、状態は u32 ひとつだけ。

#[derive(Clone, Copy, Debug)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        // 0 は xorshift の不動点なので避ける
        Self(seed.wrapping_mul(0x9E37_79B9) | 1)
    }

    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    /// [0, 1)
    pub fn uniform(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    /// [-1, 1)
    pub fn bipolar(&mut self) -> f32 {
        self.uniform() * 2.0 - 1.0
    }
}

/// 整数から決定的な [-1, 1) の値を作る（鍵ごとの固定ばらつき用）。
pub fn hash_bipolar(a: u32, b: u32) -> f32 {
    let mut r = Rng::new(a.wrapping_mul(0x85EB_CA6B) ^ b.wrapping_mul(0xC2B2_AE35));
    r.next_u32();
    r.bipolar()
}
