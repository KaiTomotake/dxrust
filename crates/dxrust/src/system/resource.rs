//! 実行ファイルやDLLに埋め込まれたリソース。

use windows::{
    Win32::{
        Foundation::{HMODULE, SetLastError, WIN32_ERROR},
        System::LibraryLoader::{FindResourceW, LoadResource, LockResource, SizeofResource},
    },
    core::PCWSTR,
};

use crate::{
    Dx,
    Error,
    OsError,
    SystemError,
    app::Inner,
    error::OsResultExt as _,
    window::{instance, wide},
};

/// リソースの名前か種類です。
///
/// 番号の場合は`GetResourceIDString`、`MAKEINTRESOURCE`と`RT_RCDATA`などの定数に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceId<'a> {
    /// 番号。
    Id(u16),
    /// 文字列。大文字と小文字は区別されません。`#101`のように`#`で始まる数字は、番号とみなされます。
    Name(&'a str),
}

impl From<u16> for ResourceId<'_> {
    fn from(id: u16) -> Self {
        Self::Id(id)
    }
}

impl<'a> From<&'a str> for ResourceId<'a> {
    fn from(name: &'a str) -> Self {
        Self::Name(name)
    }
}

/// Win32に渡す形にしたリソースの名前か種類。
enum WideId {
    Id(u16),
    Name(Vec<u16>),
}

impl WideId {
    fn new(argument: &'static str, id: ResourceId<'_>) -> Result<Self, Error> {
        Ok(match id {
            ResourceId::Id(id) => Self::Id(id),
            ResourceId::Name(name) => Self::Name(wide(argument, name)?),
        })
    }

    /// 文字列の場合は、`self`が生きている間だけ有効である。
    fn as_pcwstr(&self) -> PCWSTR {
        match self {
            // `MAKEINTRESOURCEW`と同じ、上位が0のポインター。
            Self::Id(id) => PCWSTR(std::ptr::without_provenance(usize::from(*id))),
            Self::Name(name) => PCWSTR(name.as_ptr()),
        }
    }
}

impl Inner {
    /// 設定したモジュールと、Win32に渡す形にした`name`で、`read`を呼ぶ。
    pub(crate) fn with_resource<T>(
        &self,
        name: ResourceId<'_>,
        read: impl FnOnce(HMODULE, PCWSTR) -> T,
    ) -> Result<T, Error> {
        let name = WideId::new("name", name)?;
        Ok(read(self.resource_module()?, name.as_pcwstr()))
    }

    fn resource_module(&self) -> Result<HMODULE, Error> {
        Ok(match self.system.resource_module.get() {
            Some(module) => module,
            None => instance()?.into(),
        })
    }

    fn resource_info(&self, name: ResourceId<'_>, kind: ResourceId<'_>) -> Result<&[u8], Error> {
        let name = WideId::new("name", name)?;
        let kind = WideId::new("kind", kind)?;
        Ok(find(self.resource_module()?, &name, &kind).map_err(SystemError::from)?)
    }
}

/// リソースを探す。`'a`は、モジュールが読み込まれている期間を超えてはならない。
fn find<'a>(module: HMODULE, name: &WideId, kind: &WideId) -> Result<&'a [u8], OsError> {
    // SAFETY: モジュールは、実行ファイルか、`set_resource_module`の条件を満たすものである。
    // 名前と種類は、番号か、呼び出しの間有効な終端付きの文字列である。
    let resource = unsafe { FindResourceW(Some(module), name.as_pcwstr(), kind.as_pcwstr()) };
    if resource.is_invalid() {
        return Err(OsError::last("FindResourceW"));
    }
    // SAFETY: `resource`は、同じモジュールから見つけたものである。
    let size = unsafe {
        // 空のリソースと失敗を区別するため、先にエラーを消す。
        SetLastError(WIN32_ERROR(0));
        SizeofResource(Some(module), resource)
    };
    if size == 0 {
        let error = OsError::last("SizeofResource");
        return if error.code() == 0 {
            Ok(&[])
        } else {
            Err(error)
        };
    }
    // SAFETY: 同上。返るのはモジュール内の位置で、解放は不要。
    let data = unsafe {
        let loaded = LoadResource(Some(module), resource).os("LoadResource")?;
        LockResource(loaded)
    };
    if data.is_null() {
        return Err(OsError::last("LockResource"));
    }
    // SAFETY: リソースは、モジュールが読み込まれている間、`size`バイトの読み取り専用のデータとして残る。
    Ok(unsafe { std::slice::from_raw_parts(data.cast(), size as usize) })
}

/// リソースの関数です。
impl Dx {
    /// 埋め込まれたリソースの内容を返します。`GetResourceInfo`に当たります。
    ///
    /// 名前と種類には、番号か文字列を渡します。[`Dx::set_resource_module`]で設定していなければ、
    /// 実行ファイルから探します。
    ///
    /// # Errors
    ///
    /// - リソースがないときと、読めないときは[`Error::System`]。
    /// - 名前か種類がヌル文字を含むときは[`Error::Core`]。
    ///
    /// ```no_run
    /// # fn load(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let stage = dx.resource_info("STAGE1", "MAP")?;
    /// // RT_RCDATAは10
    /// let title = dx.resource_info(101, 10)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn resource_info<'a>(
        &self,
        name: impl Into<ResourceId<'a>>,
        kind: impl Into<ResourceId<'a>>,
    ) -> Result<&[u8], Error> {
        self.enter().resource_info(name.into(), kind.into())
    }

    /// リソースを読むモジュールを設定します。`SetResourceModule`に当たります。
    ///
    /// `None`にすると、既定値の実行ファイルに戻ります。
    ///
    /// # Safety
    ///
    /// `module`は、読み込まれているモジュールの有効なハンドルでなければなりません。`Dx`が破棄されるまで、
    /// モジュールを解放せず、リソースの内容を書き換えないでください。また、データとして読み込んだファイルでは、
    /// リソースの表が正しく、内容がファイルの中に収まっていなければなりません。
    pub unsafe fn set_resource_module(&self, module: Option<HMODULE>) {
        self.enter().system.resource_module.set(module);
    }
}
