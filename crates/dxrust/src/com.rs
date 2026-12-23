//! COMの初期化と寿命。

use std::{marker::PhantomData, rc::Rc};

use windows::Win32::{
    Foundation::RPC_E_CHANGED_MODE,
    System::Com::{
        COINIT,
        COINIT_APARTMENTTHREADED,
        COINIT_MULTITHREADED,
        CoInitializeEx,
        CoUninitialize,
    },
};

use crate::error::OsError;

/// COMを使える状態を保つ値。
///
/// `Dx`と、COMオブジェクトを持つハンドルが`Rc`で共有する。最後の1つが破棄されたときに終了処理をする。
/// `!Send`なので、必ず初期化したスレッドで終了する。
#[derive(Debug)]
pub(crate) struct Com {
    _not_send: PhantomData<*const ()>,
}

impl Com {
    /// 呼び出したスレッドでCOMを初期化する。
    ///
    /// 原典と同じくシングルスレッドアパートメント(STA)を使う。スレッドがすでにSTAなら`S_FALSE`が返り、
    /// 参照数だけが増える。すでにマルチスレッドアパートメント(MTA)なら`RPC_E_CHANGED_MODE`が返るため、
    /// 既存のMTAに参加する。どちらの場合も、`CoUninitialize`と1対1で対応する。
    pub(crate) fn initialize() -> Result<Rc<Self>, OsError> {
        match Self::enter(COINIT_APARTMENTTHREADED) {
            Err(error) if error.code() == RPC_E_CHANGED_MODE.0 => Self::enter(COINIT_MULTITHREADED),
            result => result,
        }
    }

    /// 音の出力など、ウィンドウを持たないスレッドで、マルチスレッドアパートメントに参加する。
    pub(crate) fn initialize_multithreaded() -> Result<Rc<Self>, OsError> {
        Self::enter(COINIT_MULTITHREADED)
    }

    fn enter(mode: COINIT) -> Result<Rc<Self>, OsError> {
        // SAFETY: 予約済みの引数はNoneで、成功時は`Drop`で同じスレッドから1回だけ終了する。
        let result = unsafe { CoInitializeEx(None, mode) };
        if result.is_err() {
            return Err(OsError::new("CoInitializeEx", result));
        }
        Ok(Rc::new(Self {
            _not_send: PhantomData,
        }))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: `enter`の成功と1対1で対応し、`!Send`なので同じスレッドで呼ばれる。
        // COMオブジェクトを持つ値は、この値を保持し、先にオブジェクトを解放する。
        unsafe { CoUninitialize() };
    }
}
