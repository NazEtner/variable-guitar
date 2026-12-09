//! 12AX7 のカソード接地の段（docs/DESIGN.md §13.1）。
//!
//! Koren のモデルのプレート電流と負荷線を連立させ、「グリッドへの入力電圧 → プレート電圧の変化」の
//! 表を作っておき、毎サンプルはその表を引くだけにする。グリッドが正になると流れるグリッド電流は、
//! 入力の正の側を柔らかく頭打ちにすることで表す。

/// 12AX7（Koren）
const MU: f64 = 100.0;
const EX: f64 = 1.4;
const KG1: f64 = 1060.0;
const KP: f64 = 600.0;
const KVB: f64 = 300.0;

/// 電源電圧 [V]、プレート抵抗 [Ω]、カソード抵抗 [Ω]（パスコンで交流的に接地）
const B_PLUS: f64 = 300.0;
const R_PLATE: f64 = 100e3;
const R_CATHODE: f64 = 1.5e3;
/// グリッド電流が流れ始めてから頭打ちになるまでの幅 [V]
const GRID_KNEE: f64 = 0.7;

/// 表の範囲 [V]（グリッドに入る交流の電圧）と点の数
const V_MIN: f32 = -24.0;
const V_MAX: f32 = 24.0;
const POINTS: usize = 2049;

/// 12AX7 の小信号の増幅率（この負荷のとき、およそ）
pub const GAIN: f32 = 60.0;
/// カソード抵抗にパスコンがないときの増幅率 μRa / (Ra + rp + (μ+1)Rk)
pub const GAIN_UNBYPASSED: f32 = 32.0;
/// パスコンから見た抵抗 Rk ∥ (rp + Ra)/(μ+1) [Ω]
pub const CATHODE_R: f32 = 780.0;
/// ミラー効果で効く容量 [F]
pub const MILLER_CAPACITANCE: f32 = 1.7e-12 * (1.0 + GAIN) + 1.6e-12;

/// プレート電流 [A]
fn plate_current(vg: f64, vp: f64) -> f64 {
    let e1 = vp / KP * (1.0 + (KP * (1.0 / MU + vg / (KVB + vp * vp).sqrt())).exp()).ln();
    if e1 > 0.0 {
        2.0 * e1.powf(EX) / KG1
    } else {
        0.0
    }
}

/// 負荷線 Vp = B+ − Ra·Ip(Vg, Vp) の解（Vp について単調なので二分法）
fn plate_voltage(vg: f64) -> f64 {
    let (mut lo, mut hi) = (0.0, B_PLUS);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if mid - B_PLUS + R_PLATE * plate_current(vg, mid) > 0.0 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    0.5 * (lo + hi)
}

pub struct TriodeTable {
    table: Box<[f32; POINTS]>,
    /// 動作点のグリッド電圧 [V]（負）。入力の交流がこれを打ち消すとグリッド電流が流れ始める
    pub bias: f32,
}

impl Default for TriodeTable {
    fn default() -> Self {
        Self::new()
    }
}

impl TriodeTable {
    /// 初期化のときに 1 回だけ作る（割り当てがあるのでオーディオスレッドでは呼ばない）
    pub fn new() -> Self {
        // カソード抵抗による自己バイアス: Vg = −Rk·Ip を不動点反復で解く
        let mut bias = -1.0;
        for _ in 0..100 {
            let ip = plate_current(bias, plate_voltage(bias));
            bias = 0.5 * bias + 0.5 * (-R_CATHODE * ip);
        }
        let vp0 = plate_voltage(bias);
        let mut table = Box::new([0f32; POINTS]);
        for (i, v) in table.iter_mut().enumerate() {
            let vin = V_MIN as f64 + (V_MAX - V_MIN) as f64 * i as f64 / (POINTS - 1) as f64;
            let mut vg = vin + bias;
            if vg > 0.0 {
                vg = GRID_KNEE * (vg / GRID_KNEE).tanh();
            }
            // 段は反転するが、聴感には関係ないので符号を戻しておく
            *v = (vp0 - plate_voltage(vg)) as f32;
        }
        Self { table, bias: bias as f32 }
    }

    /// グリッドに入る交流 [V] → プレートの交流 [V]
    #[inline]
    pub fn process(&self, vin: f32) -> f32 {
        let x = ((vin - V_MIN) / (V_MAX - V_MIN) * (POINTS - 1) as f32).clamp(0.0, (POINTS - 1) as f32 - 1e-3);
        let i = x as usize;
        let f = x - i as f32;
        self.table[i] + f * (self.table[i + 1] - self.table[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_signal_gain_and_asymmetry() {
        let t = TriodeTable::new();
        let g = (t.process(0.01) - t.process(-0.01)) / 0.02;
        assert!((40.0..80.0).contains(&g), "gain {g}");
        // 大きく振ると上下で潰れ方が違う（偶数次の歪み）
        let up = t.process(5.0);
        let down = -t.process(-5.0);
        assert!(up > 0.0 && down > 0.0);
        assert!((up - down).abs() > 5.0, "up {up} down {down}");
    }
}
