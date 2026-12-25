//! 資源を持つハンドルの共通処理。
//!
//! 公開する型は、資源ごとに`pub struct Graph(Handle<GraphResource>);`のように包む。

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fmt,
    rc::{Rc, Weak},
};

use crate::{
    Dx,
    Error,
    app::Inner,
    com::Com,
    graphics::{Graphics, Restoring},
    instance::InstanceId,
};

/// ハンドルの種類です。[`Dx::handle_num`]と[`Dx::dump_handle_info`]に渡します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HandleType {
    /// 画像([`Graph`](crate::Graph))。
    #[doc(alias = "DX_HANDLETYPE_GRAPH")]
    Graph,
    /// フォント([`Font`](crate::Font))。
    ///
    /// 既定のフォントも、作られていれば数えます。
    #[doc(alias = "DX_HANDLETYPE_FONT")]
    Font,
    /// 3Dモデル([`Model`](crate::Model))。
    #[doc(alias = "DX_HANDLETYPE_MODEL")]
    Model,
    /// 動画([`Movie`](crate::Movie))。
    ///
    /// フレームが入る画像は、[`Graph`](Self::Graph)としても数えます。
    #[doc(alias = "DX_HANDLETYPE_MOVIE")]
    Movie,
    /// 音([`Sound`](crate::Sound))。
    #[doc(alias = "DX_HANDLETYPE_SOUND")]
    Sound,
    /// 曲([`Music`](crate::Music))。
    ///
    /// MIDI以外のファイルから作った曲は、[`Sound`](Self::Sound)としても数えます。
    #[doc(alias = "DX_HANDLETYPE_MUSIC")]
    Music,
    /// 標本を追加しながら再生するプレイヤー([`SoftSoundPlayer`](crate::SoftSoundPlayer))。
    ///
    /// 原典では、標本を操作できる音も同じ種類として数えます。[`SoftSound`](crate::SoftSound)は
    /// ハンドルではないため、数えません。
    #[doc(alias = "DX_HANDLETYPE_SOFTSOUND")]
    SoftSoundPlayer,
    /// 利用者のシェーダー([`VertexShader`](crate::VertexShader)、[`GeometryShader`](crate::GeometryShader)、
    /// [`PixelShader`](crate::PixelShader))。
    #[doc(alias = "DX_HANDLETYPE_SHADER")]
    Shader,
    /// シェーダーに値を渡す定数バッファ([`ShaderConstantBuffer`](crate::ShaderConstantBuffer))。
    #[doc(alias = "DX_HANDLETYPE_SHADER_CONSTANT_BUFFER")]
    ShaderConstantBuffer,
    /// 頂点バッファ([`VertexBuffer`](crate::VertexBuffer))。
    #[doc(alias = "DX_HANDLETYPE_VERTEX_BUFFER")]
    VertexBuffer,
    /// 索引バッファ([`IndexBuffer`](crate::IndexBuffer))。
    #[doc(alias = "DX_HANDLETYPE_INDEX_BUFFER")]
    IndexBuffer,
    /// ライト([`Light`](crate::Light))。
    ///
    /// 初めからある既定のライトは数えません。
    #[doc(alias = "DX_HANDLETYPE_LIGHT")]
    Light,
    /// 通信([`NetWork`](crate::NetWork)と[`UdpSocket`](crate::UdpSocket))。
    ///
    /// 相手から接続され、まだ[`Dx::new_accept_net_work`]で受け取っていない接続も数えます。
    /// 接続の受け付けは数えません。
    #[doc(alias = "DX_HANDLETYPE_NETWORK")]
    Network,
    /// 文字列の入力欄([`KeyInputHandle`](crate::KeyInputHandle))。
    #[doc(alias = "DX_HANDLETYPE_KEYINPUT")]
    KeyInput,
    /// シャドウマップ([`ShadowMap`](crate::ShadowMap))。
    #[doc(alias = "DX_HANDLETYPE_SHADOWMAP")]
    ShadowMap,
}

/// ハンドルが持つ資源。
pub(crate) trait Resource: 'static {
    /// ハンドルの種類。`None`なら、数えない。
    const HANDLE_TYPE: Option<HandleType>;

    /// ログに出す情報を書く。
    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;

    /// デバイスが失われたときに、捨てたか。捨てたハンドルは、数えない。
    fn is_deleted(&self) -> bool {
        false
    }

    /// グラフィックスデバイスを作り直す前に、デバイスに属するものを手放す。2回以上続けて呼ばれることがある。
    fn release_device(&self) {}

    /// 手放したものを、`graphics`のデバイスで作り直す。内容は、すぐに戻せるものだけを戻す。
    fn restore_device(&self, _graphics: &Graphics) -> Result<(), Error> {
        Ok(())
    }

    /// すべてのハンドルに`restore_device`を呼んだ後で、残りの内容を戻す。利用者のコードを呼ぶことがある。
    fn restore_contents(&self, _restoring: &Restoring<'_>) -> Result<(), Error> {
        Ok(())
    }
}

/// 作られているハンドルの一覧。ハンドルは`Dx`より後に破棄されることがあるため、共有する。
#[derive(Default)]
pub(crate) struct HandleList {
    next_id: Cell<u64>,
    /// キーは、作った順に増える番号。
    entries: RefCell<BTreeMap<u64, HandleInfo>>,
}

struct HandleInfo {
    handle_type: HandleType,
    resource: Weak<dyn AnyResource>,
}

/// `HandleList`の1つの項目。破棄すると、一覧から取り除く。
struct HandleEntry {
    list: Rc<HandleList>,
    id: u64,
}

impl HandleEntry {
    fn new(list: &Rc<HandleList>, info: HandleInfo) -> Self {
        let id = list.next_id.get();
        list.next_id.set(id + 1);
        list.entries.borrow_mut().insert(id, info);
        Self {
            list: Rc::clone(list),
            id,
        }
    }
}

impl Drop for HandleEntry {
    fn drop(&mut self) {
        self.list.entries.borrow_mut().remove(&self.id);
    }
}

/// 型によらずに扱う資源。関数は、[`Resource`]と同じ。
pub(crate) trait AnyResource {
    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result;
    fn is_deleted(&self) -> bool;
    fn release_device(&self);
    fn restore_device(&self, graphics: &Graphics) -> Result<(), Error>;
    fn restore_contents(&self, restoring: &Restoring<'_>) -> Result<(), Error>;
}

impl<T: Resource> AnyResource for Shared<T> {
    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.resource.dump_info(f)
    }

    fn is_deleted(&self) -> bool {
        self.resource.is_deleted()
    }

    fn release_device(&self) {
        self.resource.release_device();
    }

    fn restore_device(&self, graphics: &Graphics) -> Result<(), Error> {
        self.resource.restore_device(graphics)
    }

    fn restore_contents(&self, restoring: &Restoring<'_>) -> Result<(), Error> {
        self.resource.restore_contents(restoring)
    }
}

impl HandleList {
    /// すべてのハンドルの資源を、作った順に返す。処理の間は、一覧の借用を残さない。
    pub(crate) fn resources(&self) -> Vec<Rc<dyn AnyResource>> {
        let entries = self.entries.borrow();
        entries
            .values()
            .filter_map(|info| info.resource.upgrade())
            .collect()
    }
}

struct Dump<'a>(&'a dyn AnyResource);

impl fmt::Display for Dump<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.dump_info(f)
    }
}

/// 参照カウント式のハンドル。最後の値が破棄されると、資源を解放する。
///
/// `Rc`を持つため`Send`でも`Sync`でもない。`Dx`より後に破棄してもよい。
pub(crate) struct Handle<T> {
    shared: Rc<Shared<T>>,
}

struct Shared<T> {
    // フィールドは宣言順に破棄される。COMオブジェクトを、COMの終了より先に解放する。
    resource: T,
    _entry: Option<HandleEntry>,
    _com: Rc<Com>,
    owner: InstanceId,
}

impl<T: Resource> Handle<T> {
    /// `inner`が所有者となるハンドルを作る。
    pub(crate) fn new(inner: &Inner, resource: T) -> Self {
        Self::with_type(inner, resource, T::HANDLE_TYPE)
    }

    /// 利用者が作ったものではないため、`handle_num`などで数えないハンドルを作る。
    pub(crate) fn new_builtin(inner: &Inner, resource: T) -> Self {
        Self::with_type(inner, resource, None)
    }

    fn with_type(inner: &Inner, resource: T, handle_type: Option<HandleType>) -> Self {
        Self {
            shared: Rc::new_cyclic(|shared: &Weak<Shared<T>>| Shared {
                resource,
                _entry: handle_type.map(|handle_type| {
                    let resource = shared.clone();
                    HandleEntry::new(
                        &inner.handles,
                        HandleInfo {
                            handle_type,
                            resource,
                        },
                    )
                }),
                _com: inner.com(),
                owner: inner.id(),
            }),
        }
    }

    /// `get`で所有者を確かめたハンドルの資源を返す。
    pub(crate) fn resource(&self) -> &T {
        &self.shared.resource
    }

    /// 資源を返す。`inner`が作ったハンドルでなければ`Error`を返す。
    pub(crate) fn get(&self, inner: &Inner) -> Result<&T, Error> {
        if self.shared.owner == inner.id() {
            Ok(&self.shared.resource)
        } else {
            Err(Error::HandleOwnerMismatch)
        }
    }

    /// 同じ資源のハンドルか。
    pub(crate) fn same_resource(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.shared, &other.shared)
    }

    /// 資源を共有する、ほかのハンドルがないか。
    pub(crate) fn is_unique(&self) -> bool {
        Rc::strong_count(&self.shared) == 1
    }

    /// 資源の解放を妨げずに、後からハンドルを得られる値を作る。
    pub(crate) fn downgrade(&self) -> WeakHandle<T> {
        WeakHandle {
            shared: Rc::downgrade(&self.shared),
        }
    }
}

/// 資源を持たないハンドル。
pub(crate) struct WeakHandle<T> {
    shared: Weak<Shared<T>>,
}

impl<T> WeakHandle<T> {
    /// ハンドルを返す。資源が解放されていれば`None`。
    pub(crate) fn upgrade(&self) -> Option<Handle<T>> {
        let shared = self.shared.upgrade()?;
        Some(Handle { shared })
    }
}

impl<T> Clone for Handle<T> {
    fn clone(&self) -> Self {
        Self {
            shared: Rc::clone(&self.shared),
        }
    }
}

/// ハンドルを調べる関数です。
impl Dx {
    /// 作られているハンドルの数を返します。`GetHandleNum`に当たります。
    ///
    /// 複製したハンドルは、合わせて1つと数えます。
    pub fn handle_num(&self, handle_type: HandleType) -> usize {
        let entries = self.enter().handles.entries.borrow();
        entries
            .values()
            .filter(|info| info.handle_type == handle_type)
            .filter(|info| {
                let resource = info.resource.upgrade();
                resource.is_some_and(|resource| !resource.is_deleted())
            })
            .count()
    }

    /// 作られているハンドルの情報と数を、作った順にログに出力します。`DumpHandleInfo`に当たります。
    ///
    /// ハンドルが残り続けていないかを調べるときに使います。
    /// ライブラリ自身のログとして出力するため、[`Dx::set_out_application_system_log_valid_flag`]で
    /// 止めているときは出力しません。
    ///
    /// # Errors
    ///
    /// ログに出力できないとき、[`Error::Log`]を返します。
    pub fn dump_handle_info(&self, handle_type: HandleType) -> Result<(), Error> {
        let inner = self.enter();
        // 出力する間は、一覧の借用を残さない。
        let resources: Vec<_> = inner
            .handles
            .entries
            .borrow()
            .iter()
            .filter(|(_, info)| info.handle_type == handle_type)
            .filter_map(|(id, info)| Some((*id, info.resource.upgrade()?)))
            .filter(|(_, resource)| !resource.is_deleted())
            .collect();
        for (id, resource) in &resources {
            inner
                .log
                .add_system(format_args!("{handle_type:?} {id}: {}", Dump(&**resource)))?;
        }
        let count = resources.len();
        inner
            .log
            .add_system(format_args!("{handle_type:?}の合計: {count}"))?;
        Ok(())
    }
}
