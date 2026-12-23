//! `Dx`が持つ乱数。

use dxrust_core::RandHandle;

use crate::Dx;

/// 乱数の関数です。
///
/// 乱数列は`Dx`ごとに1つです。独立した乱数列が必要なときは[`RandHandle`]を使います。
impl Dx {
    /// 0以上`rand_max`以下の乱数を返します。`GetRand`に当たります。
    pub fn rand(&self, rand_max: u32) -> u32 {
        self.enter().system.random.borrow_mut().rand(rand_max)
    }

    /// 乱数の初期値を設定します。`SRand`に当たります。
    ///
    /// 同じ初期値を設定すると、同じ乱数列になります。設定しなければ、初期化のたびに異なる乱数列になります。
    pub fn srand(&self, seed: u32) {
        self.enter().system.random.borrow_mut().srand(seed);
    }

    /// 32ビットの乱数を、加工せずに返します。`GetMersenneTwisterRand`に当たります。
    pub fn mersenne_twister_rand(&self) -> u32 {
        self.enter()
            .system
            .random
            .borrow_mut()
            .mersenne_twister_rand()
    }

    /// 初期値を乱数で決めて、独立した乱数列を作ります。引数を省略した`CreateRandHandle`に当たります。
    ///
    /// 初期値を指定するときは[`RandHandle::new`]を使います。
    pub fn create_rand_handle(&self) -> RandHandle {
        RandHandle::new(self.rand(0x7fff_ffff))
    }
}
