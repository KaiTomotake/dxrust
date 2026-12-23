//! 資源を持つハンドルの共通処理。
//!
//! 公開する型は、資源ごとに`pub struct Graph(Handle<GraphResource>);`のように包む。

use std::rc::Rc;

use crate::{Error, app::Inner, com::Com, instance::InstanceId};

/// 参照カウント式のハンドル。最後の値が破棄されると、資源を解放する。
///
/// `Rc`を持つため`Send`でも`Sync`でもない。`Dx`より後に破棄してもよい。
#[cfg_attr(
    not(feature = "testing"),
    expect(dead_code, reason = "最初に資源を持つ作業単位が使い始める")
)]
pub(crate) struct Handle<T> {
    shared: Rc<Shared<T>>,
}

#[cfg_attr(
    not(feature = "testing"),
    expect(dead_code, reason = "最初に資源を持つ作業単位が使い始める")
)]
struct Shared<T> {
    // フィールドは宣言順に破棄される。COMオブジェクトを、COMの終了より先に解放する。
    resource: T,
    _com: Rc<Com>,
    owner: InstanceId,
}

#[cfg_attr(
    not(feature = "testing"),
    expect(dead_code, reason = "最初に資源を持つ作業単位が使い始める")
)]
impl<T> Handle<T> {
    /// `inner`が所有者となるハンドルを作る。
    pub(crate) fn new(inner: &Inner, resource: T) -> Self {
        Self {
            shared: Rc::new(Shared {
                resource,
                _com: inner.com(),
                owner: inner.id(),
            }),
        }
    }

    /// 資源を返す。`inner`が作ったハンドルでなければ`Error`を返す。
    pub(crate) fn get(&self, inner: &Inner) -> Result<&T, Error> {
        if self.shared.owner == inner.id() {
            Ok(&self.shared.resource)
        } else {
            Err(Error::HandleOwnerMismatch)
        }
    }
}

impl<T> Clone for Handle<T> {
    fn clone(&self) -> Self {
        Self {
            shared: Rc::clone(&self.shared),
        }
    }
}
