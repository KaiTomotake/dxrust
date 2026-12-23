//! Mersenne Twister(MT19937)による擬似乱数です。
//!
//! 漸化式と調律は、松本眞と西村拓士が公開したものです。状態の初期化は、同じ乱数列を再現できるように、
//! DxLibと同じ線形合同法(乗数69069)を使います。標準的な`init_genrand`による列とは異なります。

const N: usize = 624;
const M: usize = 397;

/// 独立した乱数列です。DxLibの乱数ハンドルに当たります。
///
/// 同じ初期値からは、DxLibと同じ乱数列が得られます。暗号には使えません。
///
/// ```
/// # use dxrust_core::RandHandle;
/// let mut dice = RandHandle::new(1);
/// let mut same = RandHandle::new(1);
/// let value = dice.rand(5) + 1;
/// assert!((1..=6).contains(&value));
/// assert_eq!(same.rand(5) + 1, value);
/// ```
#[derive(Clone)]
pub struct RandHandle {
    state: [u32; N],
    /// 次に返す要素の番号。`N`なら、返す前に状態を更新する。
    index: usize,
}

impl RandHandle {
    /// 初期値を指定して乱数列を作ります。`CreateRandHandle`に当たります。
    ///
    /// 初期値を自動で決めるときは、`dxrust`の`Dx::create_rand_handle`を使います。
    pub fn new(seed: u32) -> Self {
        let mut seed = seed;
        let mut next_high = || {
            let high = seed >> 16;
            seed = seed.wrapping_mul(69069).wrapping_add(1);
            high
        };
        Self {
            // 配列の要素は、番号の順に作られる。
            state: std::array::from_fn(|_| (next_high() << 16) | next_high()),
            index: N,
        }
    }

    /// 初期値を設定し直します。`SRandHandle`に当たります。
    ///
    /// 同じ初期値の[`RandHandle::new`]と同じ状態になります。
    pub fn srand(&mut self, seed: u32) {
        *self = Self::new(seed);
    }

    /// 0以上`rand_max`以下の乱数を返します。`GetRandHandle`に当たります。
    pub fn rand(&mut self, rand_max: u32) -> u32 {
        let product = u64::from(self.mersenne_twister_rand()) * (u64::from(rand_max) + 1);
        // 積は2の64乗未満なので、上位32ビットは`rand_max`以下になる。
        (product >> 32) as u32
    }

    /// 32ビットの乱数を、加工せずに返します。`GetMersenneTwisterRandHandle`に当たります。
    pub fn mersenne_twister_rand(&mut self) -> u32 {
        if self.index >= N {
            self.generate();
        }
        let mut value = self.state[self.index];
        self.index += 1;
        value ^= value >> 11;
        value ^= (value << 7) & 0x9d2c_5680;
        value ^= (value << 15) & 0xefc6_0000;
        value ^ (value >> 18)
    }

    /// 漸化式で、状態の全体を次の`N`個に進める。
    fn generate(&mut self) {
        for i in 0..N {
            let joined = (self.state[i] & 0x8000_0000) | (self.state[(i + 1) % N] & 0x7fff_ffff);
            let twist = if joined & 1 == 0 { 0 } else { 0x9908_b0df };
            self.state[i] = self.state[(i + M) % N] ^ (joined >> 1) ^ twist;
        }
        self.index = 0;
    }
}

impl std::fmt::Debug for RandHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RandHandle").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
