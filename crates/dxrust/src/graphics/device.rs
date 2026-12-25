//! グラフィックスアダプターの選択と、Direct3D 11デバイスの作成。

use std::cell::RefCell;

use dxrust_core::Error as CoreError;
use windows::{
    Win32::{
        Foundation::{HMODULE, LUID},
        Graphics::{
            Direct3D::{
                D3D_DRIVER_TYPE,
                D3D_DRIVER_TYPE_UNKNOWN,
                D3D_DRIVER_TYPE_WARP,
                D3D_FEATURE_LEVEL,
                D3D_FEATURE_LEVEL_9_1,
                D3D_FEATURE_LEVEL_9_2,
                D3D_FEATURE_LEVEL_9_3,
                D3D_FEATURE_LEVEL_10_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_11_1,
            },
            Direct3D11::{
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                D3D11_CREATE_DEVICE_FLAG,
                D3D11_SDK_VERSION,
                D3D11CreateDevice,
                ID3D11Device,
                ID3D11DeviceChild,
                ID3D11DeviceContext1,
            },
            Dxgi::{
                CreateDXGIFactory1,
                DXGI_ERROR_DEVICE_REMOVED,
                DXGI_ERROR_NOT_FOUND,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                IDXGIAdapter,
                IDXGIDevice1,
                IDXGIFactory2,
                IDXGIFactory6,
                IDXGIOutput,
            },
            Gdi::HMONITOR,
        },
    },
    core::Interface as _,
};

use super::graph::GraphSupport;
use crate::{
    Error,
    GraphicsError,
    Rect,
    error::{OsError, OsResultExt as _, required},
};

/// Direct3D 11の機能レベルです。DxLibの`DX_DIRECT3D_11_FEATURE_LEVEL_…`に当たります。
///
/// 高いレベルほど大きい値として比較できます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FeatureLevel {
    /// 機能レベル9.1。
    Level9_1,
    /// 機能レベル9.2。
    Level9_2,
    /// 機能レベル9.3。
    Level9_3,
    /// 機能レベル10.0。
    Level10_0,
    /// 機能レベル10.1。
    Level10_1,
    /// 機能レベル11.0。
    Level11_0,
    /// 機能レベル11.1。
    Level11_1,
}

impl FeatureLevel {
    /// Zバッファのテクスチャを複製先に使える、最低の機能レベル。
    pub(super) const Z_BUFFER_COPY: Self = Self::Level10_1;

    /// 高い順に並べた、すべての機能レベル。
    const DESCENDING: [Self; 7] = [
        Self::Level11_1,
        Self::Level11_0,
        Self::Level10_1,
        Self::Level10_0,
        Self::Level9_3,
        Self::Level9_2,
        Self::Level9_1,
    ];

    fn to_d3d(self) -> D3D_FEATURE_LEVEL {
        match self {
            Self::Level9_1 => D3D_FEATURE_LEVEL_9_1,
            Self::Level9_2 => D3D_FEATURE_LEVEL_9_2,
            Self::Level9_3 => D3D_FEATURE_LEVEL_9_3,
            Self::Level10_0 => D3D_FEATURE_LEVEL_10_0,
            Self::Level10_1 => D3D_FEATURE_LEVEL_10_1,
            Self::Level11_0 => D3D_FEATURE_LEVEL_11_0,
            Self::Level11_1 => D3D_FEATURE_LEVEL_11_1,
        }
    }

    fn from_d3d(level: D3D_FEATURE_LEVEL) -> Option<Self> {
        Self::DESCENDING
            .into_iter()
            .find(|candidate| candidate.to_d3d() == level)
    }

    /// 同時に描画先にできる画像の数。原典と同じ。
    pub(super) fn multi_draw_screen_num(self) -> u32 {
        match self {
            Self::Level9_1 | Self::Level9_2 => 1,
            Self::Level9_3 => 4,
            Self::Level10_0 | Self::Level10_1 | Self::Level11_0 | Self::Level11_1 => 8,
        }
    }

    /// Zバッファのテクスチャを、別のZバッファに複製できるか。`CopyResource`の仕様による。
    pub(super) fn can_copy_z_buffer(self) -> bool {
        self >= Self::Z_BUFFER_COPY
    }

    /// `self`以上の機能レベルを、高い順に返す。
    fn at_least(self) -> Vec<D3D_FEATURE_LEVEL> {
        Self::DESCENDING
            .into_iter()
            .filter(|level| *level >= self)
            .map(Self::to_d3d)
            .collect()
    }
}

/// グラフィックスアダプターを区別する値です。Windowsの`LUID`に当たります。
///
/// 値は、OSを再起動するまでの間だけ有効です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AdapterLuid {
    /// 下位32ビット。
    pub low_part: u32,
    /// 上位32ビット。
    pub high_part: i32,
}

impl From<LUID> for AdapterLuid {
    fn from(luid: LUID) -> Self {
        Self {
            low_part: luid.LowPart,
            high_part: luid.HighPart,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum AdapterSelector {
    Index(u32),
    Luid(AdapterLuid),
}

#[derive(Debug, Clone, Default)]
pub(super) struct DeviceConfig {
    pub(super) min_feature_level: Option<FeatureLevel>,
    pub(super) warp: bool,
    pub(super) adapter: Option<AdapterSelector>,
    pub(super) bgra: bool,
    pub(super) reversed_z: bool,
}

/// 参照されなくなった資源を、すぐに解放させる。Direct3D 11は、ふつうは解放を遅らせる。
pub(super) fn release_unused(context: &ID3D11DeviceContext1) {
    // SAFETY: 引数はなく、コンテキストは有効である。外した状態は、描くたびに設定し直す。
    unsafe {
        context.ClearState();
        context.Flush();
    }
}

impl DeviceConfig {
    pub(super) fn validate(&self) -> Result<(), Error> {
        if self.warp && self.adapter.is_some() {
            return Err(CoreError::invalid_argument(
                "use_direct3d11_warp_driver",
                "アダプターの指定と同時には使えません",
            )
            .into());
        }
        Ok(())
    }

    /// 最低の機能レベル。既定値は原典と同じ。
    fn min_feature_level(&self) -> FeatureLevel {
        self.min_feature_level.unwrap_or(if self.warp {
            FeatureLevel::Level10_0
        } else {
            FeatureLevel::Level11_0
        })
    }
}

/// デバイスを作り直すときに入れ替える、デバイスに属するもの。
pub(super) struct DeviceCell<T>(RefCell<Option<T>>);

impl<T> From<T> for DeviceCell<T> {
    fn from(value: T) -> Self {
        Self(RefCell::new(Some(value)))
    }
}

impl<T: Clone> DeviceCell<T> {
    /// 借用を残さないように、複製を返す。手放している間は、`Error`を返す。
    pub(super) fn get(&self) -> Result<T, GraphicsError> {
        (self.0.borrow().clone()).ok_or(GraphicsError::DeviceLost(OsError::new(
            "デバイスの作り直し",
            DXGI_ERROR_DEVICE_REMOVED,
        )))
    }

    pub(super) fn set(&self, value: T) {
        self.0.replace(Some(value));
    }

    pub(super) fn clear(&self) {
        self.0.replace(None);
    }
}

/// Direct3D 11のデバイスと、その作成に使ったもの。
pub(crate) struct Device {
    pub(crate) device: ID3D11Device,
    pub(crate) context: ID3D11DeviceContext1,
    /// デバイスのアダプターを列挙したファクトリー。スワップチェインの作成に使う。
    pub(super) factory: IDXGIFactory2,
    pub(crate) feature_level: FeatureLevel,
    pub(crate) graph_support: GraphSupport,
    pub(super) luid: AdapterLuid,
    pub(crate) warp: bool,
    pub(super) bgra: bool,
    /// Zバッファに、手前が1、奥が0の値を書き込むか。
    pub(super) reversed_z: bool,
    /// 試験で、失われたことにしたときのエラーコード。
    #[cfg(feature = "testing")]
    pub(crate) lost: std::cell::Cell<Option<windows::core::HRESULT>>,
}

impl Device {
    /// 失われたデバイスで失敗する関数を呼ぶ前に呼ぶ。試験で失われたことにしていれば、その関数の代わりに失敗させる。
    ///
    /// デバイスを本当に失わせる公開APIがないため、復旧の試験に使う。
    #[inline]
    pub(super) fn check(&self, operation: &'static str) -> Result<(), OsError> {
        #[cfg(feature = "testing")]
        if let Some(code) = self.lost.get() {
            return Err(OsError::new(operation, code));
        }
        let _ = operation;
        Ok(())
    }

    /// デバイスが失われていれば`Error`を返す。描画も表示もしていない間に失われたことを調べるために使う。
    pub(super) fn check_removed(&self) -> Result<(), GraphicsError> {
        const OPERATION: &str = "ID3D11Device::GetDeviceRemovedReason";
        self.check(OPERATION)?;
        // SAFETY: 引数はなく、デバイスは有効である。
        unsafe { self.device.GetDeviceRemovedReason() }
            .map_err(|error| GraphicsError::DeviceLost(OsError::new(OPERATION, error.code())))
    }

    /// `child`が、別のデバイスで作られていれば`Error`を返す。
    pub(super) fn check_owner(&self, child: &ID3D11DeviceChild) -> Result<(), GraphicsError> {
        // SAFETY: 引数はなく、`child`は有効である。
        let device = unsafe { child.GetDevice() }.os("ID3D11DeviceChild::GetDevice")?;
        if device == self.device {
            Ok(())
        } else {
            Err(GraphicsError::DeviceMismatch)
        }
    }

    /// 手前が0、奥が1のZ値を、Zバッファの値にする。
    pub(super) fn depth(&self, z: f32) -> f32 {
        if self.reversed_z { 1.0 - z } else { z }
    }

    /// `window`は、画面座標でのウィンドウの矩形。アダプターの自動選択に使う。
    pub(super) fn new(config: &DeviceConfig, window: Rect) -> Result<Self, GraphicsError> {
        if config.warp {
            return Self::create(config, None);
        }
        let adapters = enumerate_adapters()?;
        match config.adapter {
            Some(selector) => {
                let adapter = select_adapter(&adapters, selector)?;
                Self::create(config, Some(adapter))
            }
            None => {
                let mut areas = Vec::with_capacity(adapters.len());
                for adapter in &adapters {
                    areas.push(output_areas(adapter)?);
                }
                let chosen = adapters.get(choose_adapter(&areas, window));
                let created = match chosen {
                    Some(adapter) => Self::create(config, Some(adapter)),
                    None => Err(GraphicsError::AdapterNotFound),
                };
                // 使えるアダプターがなければWARPを使う。WARPも使えなければ、最初の原因を返す。
                or_fallback(created, || Self::create(config, None))
            }
        }
    }

    /// `adapter`が`None`ならWARPを使う。
    fn create(
        config: &DeviceConfig,
        adapter: Option<&IDXGIAdapter>,
    ) -> Result<Self, GraphicsError> {
        let use_warp = adapter.is_none();
        let driver_type: D3D_DRIVER_TYPE = if use_warp {
            D3D_DRIVER_TYPE_WARP
        } else {
            D3D_DRIVER_TYPE_UNKNOWN
        };
        // 原典は`D3D11_CREATE_DEVICE_SINGLETHREADED`を指定するが、`windows`クレートのCOMの型は
        // 別のスレッドで解放できるため、安全のために指定しない。
        let flags = if config.bgra {
            D3D11_CREATE_DEVICE_BGRA_SUPPORT
        } else {
            D3D11_CREATE_DEVICE_FLAG(0)
        };
        let levels = config.min_feature_level().at_least();
        let mut device = None;
        let mut level = D3D_FEATURE_LEVEL::default();
        let mut context = None;
        // SAFETY: アダプターとドライバーの種類の組み合わせは正しく、出力先は書き込み可能である。
        unsafe {
            D3D11CreateDevice(
                adapter,
                driver_type,
                HMODULE::default(),
                flags,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut level),
                Some(&mut context),
            )
        }
        .os("D3D11CreateDevice")?;
        let device: ID3D11Device = required(device, "D3D11CreateDevice")?;
        let context = required(context, "D3D11CreateDevice")?
            .cast()
            .os("ID3D11DeviceContext1の取得")?;
        let feature_level = required(FeatureLevel::from_d3d(level), "D3D11CreateDevice")?;

        let dxgi_device: IDXGIDevice1 = device.cast().os("IDXGIDevice1の取得")?;
        // SAFETY: 引数は数値だけか、なしである。取得したオブジェクトの参照数は`windows`クレートが管理する。
        let (factory, luid, warp) = unsafe {
            // 入力の遅れを減らすため、先に進める画面を1つに制限する。
            dxgi_device
                .SetMaximumFrameLatency(1)
                .os("SetMaximumFrameLatency")?;
            let adapter = dxgi_device.GetAdapter().os("IDXGIDevice::GetAdapter")?;
            let factory = adapter.GetParent().os("IDXGIAdapter::GetParent")?;
            let desc = adapter.GetDesc().os("IDXGIAdapter::GetDesc")?;
            // GPUのない環境では、WARPで動くアダプターが列挙され、自動でも選ばれる。
            let warp = use_warp || is_warp_adapter(desc.VendorId, desc.DeviceId);
            (factory, desc.AdapterLuid.into(), warp)
        };
        let graph_support = GraphSupport::new(&device, feature_level);
        Ok(Self {
            device,
            context,
            factory,
            feature_level,
            graph_support,
            luid,
            warp,
            bgra: config.bgra,
            reversed_z: config.reversed_z,
            #[cfg(feature = "testing")]
            lost: std::cell::Cell::default(),
        })
    }

    /// すべてのアダプターから、`monitor`に対応する出力を探す。
    pub(super) fn find_output(
        &self,
        monitor: HMONITOR,
    ) -> Result<Option<IDXGIOutput>, GraphicsError> {
        for adapter in enumerate_adapters()? {
            for output in outputs(&adapter)? {
                // SAFETY: 引数はなく、有効な出力から取得する。
                let desc = unsafe { output.GetDesc() }.os("IDXGIOutput::GetDesc")?;
                if desc.Monitor == monitor {
                    return Ok(Some(output));
                }
            }
        }
        Ok(None)
    }
}

/// WARPで動く「Microsoft Basic Render Driver」かを調べる。値はDXGIの文書で定められている。
fn is_warp_adapter(vendor_id: u32, device_id: u32) -> bool {
    (vendor_id, device_id) == (0x1414, 0x8C)
}

/// `first`が失敗していれば`fallback`を試す。両方が失敗したら、最初の原因を返す。
fn or_fallback<T, E>(first: Result<T, E>, fallback: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
    first.or_else(|error| fallback().map_err(|_| error))
}

/// アダプターを、原典と同じく性能の高い順に列挙する。
///
/// 順序を指定できない古いWindows 10では、OSの既定の順になる。
fn enumerate_adapters() -> Result<Vec<IDXGIAdapter>, GraphicsError> {
    // SAFETY: 引数はなく、COMの初期化も必要としない。
    let factory: IDXGIFactory2 = unsafe { CreateDXGIFactory1() }.os("CreateDXGIFactory1")?;
    let by_preference = factory.cast::<IDXGIFactory6>().ok();
    // SAFETY: 番号が範囲外なら`DXGI_ERROR_NOT_FOUND`が返る。
    collect("IDXGIFactory::EnumAdapters", |index| unsafe {
        match &by_preference {
            Some(factory) => {
                factory.EnumAdapterByGpuPreference(index, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            }
            None => factory.EnumAdapters(index),
        }
    })
}

fn outputs(adapter: &IDXGIAdapter) -> Result<Vec<IDXGIOutput>, GraphicsError> {
    // SAFETY: 番号が範囲外なら`DXGI_ERROR_NOT_FOUND`が返る。
    collect("IDXGIAdapter::EnumOutputs", |index| unsafe {
        adapter.EnumOutputs(index)
    })
}

/// `DXGI_ERROR_NOT_FOUND`が返るまで、番号を増やしながら集める。
fn collect<T>(
    operation: &'static str,
    mut get: impl FnMut(u32) -> windows::core::Result<T>,
) -> Result<Vec<T>, GraphicsError> {
    let mut items = Vec::new();
    for index in 0.. {
        match get(index) {
            Ok(item) => items.push(item),
            Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(error) => return Err(OsError::new(operation, error.code()).into()),
        }
    }
    Ok(items)
}

/// アダプターがデスクトップを表示している領域を返す。
fn output_areas(adapter: &IDXGIAdapter) -> Result<Vec<Rect>, GraphicsError> {
    let mut areas = Vec::new();
    for output in outputs(adapter)? {
        // SAFETY: 引数はなく、有効な出力から取得する。
        let desc = unsafe { output.GetDesc() }.os("IDXGIOutput::GetDesc")?;
        if desc.AttachedToDesktop.as_bool() {
            let area = desc.DesktopCoordinates;
            areas.push(Rect::new(area.left, area.top, area.right, area.bottom));
        }
    }
    Ok(areas)
}

fn select_adapter(
    adapters: &[IDXGIAdapter],
    selector: AdapterSelector,
) -> Result<&IDXGIAdapter, GraphicsError> {
    match selector {
        AdapterSelector::Index(index) => {
            return adapters
                .get(index as usize)
                .ok_or(GraphicsError::AdapterNotFound);
        }
        AdapterSelector::Luid(luid) => {
            for adapter in adapters {
                // SAFETY: 引数はなく、有効なアダプターから取得する。
                let desc = unsafe { adapter.GetDesc() }.os("IDXGIAdapter::GetDesc")?;
                if AdapterLuid::from(desc.AdapterLuid) == luid {
                    return Ok(adapter);
                }
            }
        }
    }
    Err(GraphicsError::AdapterNotFound)
}

/// ウィンドウの表示に適したアダプターの番号を返す。`areas`は、アダプターごとの出力の領域。
///
/// ウィンドウの全体を1つの出力に収められる最初のアダプターを選ぶ。なければ、
/// すべての出力を囲む矩形とウィンドウの重なりが最も広いものを選び、どれとも重ならなければ先頭にする。
/// 原典の意図に合わせたもので、最後の出力の重なりだけを使う原典の不具合は踏襲しない。
fn choose_adapter(areas: &[Vec<Rect>], window: Rect) -> usize {
    if let Some(index) = areas
        .iter()
        .position(|outputs| outputs.iter().any(|output| output.contains_rect(window)))
    {
        return index;
    }
    let mut best = (0, 0);
    for (index, outputs) in areas.iter().enumerate() {
        let bounds = outputs.iter().copied().reduce(|a, b| {
            Rect::new(
                a.left.min(b.left),
                a.top.min(b.top),
                a.right.max(b.right),
                a.bottom.max(b.bottom),
            )
        });
        let overlap = bounds
            .and_then(|bounds| bounds.intersect(window))
            .map_or(0, |rect| u64::from(rect.width()) * u64::from(rect.height()));
        if overlap > best.1 {
            best = (index, overlap);
        }
    }
    best.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: Rect = Rect::new(0, 0, 100, 100);
    const RIGHT: Rect = Rect::new(100, 0, 200, 100);

    #[test]
    fn 機能レベルの値は原典の定数と一致する() {
        // DxLib.hの`DX_DIRECT3D_11_FEATURE_LEVEL_…`。
        let expected = [0xb100, 0xb000, 0xa100, 0xa000, 0x9300, 0x9200, 0x9100];
        let actual = FeatureLevel::DESCENDING.map(|level| level.to_d3d().0);
        assert_eq!(actual, expected);
        for level in FeatureLevel::DESCENDING {
            assert_eq!(FeatureLevel::from_d3d(level.to_d3d()), Some(level));
        }
        assert_eq!(FeatureLevel::from_d3d(D3D_FEATURE_LEVEL(0xc000)), None);
    }

    #[test]
    fn 機能レベルごとにできることを決める() {
        let nums = FeatureLevel::DESCENDING.map(FeatureLevel::multi_draw_screen_num);
        assert_eq!(nums, [8, 8, 8, 8, 4, 1, 1]);
        let copies = FeatureLevel::DESCENDING.map(FeatureLevel::can_copy_z_buffer);
        assert_eq!(copies, [true, true, true, false, false, false, false]);
    }

    #[test]
    fn 最低の機能レベル以上を高い順に要求する() {
        let values = |level: FeatureLevel| -> Vec<i32> {
            level.at_least().into_iter().map(|level| level.0).collect()
        };
        assert_eq!(values(FeatureLevel::Level11_1), [0xb100]);
        assert_eq!(values(FeatureLevel::Level10_1), [0xb100, 0xb000, 0xa100]);
        assert_eq!(values(FeatureLevel::Level9_1).len(), 7);
    }

    #[test]
    fn 最低の機能レベルの既定値() {
        let mut config = DeviceConfig::default();
        assert_eq!(config.min_feature_level(), FeatureLevel::Level11_0);
        config.warp = true;
        assert_eq!(config.min_feature_level(), FeatureLevel::Level10_0);
        config.min_feature_level = Some(FeatureLevel::Level11_1);
        assert_eq!(config.min_feature_level(), FeatureLevel::Level11_1);
    }

    #[test]
    fn ウィンドウの全体を表示できる最初のアダプターを選ぶ() {
        let inside_right = Rect::new(110, 10, 190, 90);
        assert_eq!(choose_adapter(&[vec![LEFT], vec![RIGHT]], inside_right), 1);
        assert_eq!(
            choose_adapter(&[vec![LEFT, RIGHT], vec![RIGHT]], inside_right),
            0
        );
        assert_eq!(choose_adapter(&[vec![], vec![RIGHT]], inside_right), 1);
    }

    #[test]
    fn 全体を表示できなければ重なりの広いアダプターを選ぶ() {
        // LEFTと30、RIGHTと50だけ重なる。
        let window = Rect::new(70, 0, 150, 100);
        assert_eq!(choose_adapter(&[vec![LEFT], vec![RIGHT]], window), 1);
        // 2つの出力にまたがっていても、囲む矩形の重なりで比べる。
        assert_eq!(choose_adapter(&[vec![RIGHT], vec![LEFT, RIGHT]], window), 1);
        // 重なりが同じなら先のものを選ぶ。
        let even = Rect::new(50, 0, 150, 100);
        assert_eq!(choose_adapter(&[vec![LEFT], vec![RIGHT]], even), 0);
    }

    #[test]
    fn どこにも表示されなければ先頭を選ぶ() {
        let outside = Rect::new(500, 500, 600, 600);
        assert_eq!(choose_adapter(&[vec![LEFT], vec![RIGHT]], outside), 0);
        assert_eq!(choose_adapter(&[], outside), 0);
    }

    #[test]
    fn warpのアダプターを見分ける() {
        assert!(is_warp_adapter(0x1414, 0x8C));
        assert!(!is_warp_adapter(0x1414, 0x8D));
        assert!(!is_warp_adapter(0x10DE, 0x8C));
    }

    #[test]
    fn 使えるアダプターがなければ代わりを使う() {
        assert_eq!(or_fallback(Ok::<_, &str>(1), || panic!("不要")), Ok(1));
        assert_eq!(or_fallback(Err("最初"), || Ok(2)), Ok(2));
        assert_eq!(
            or_fallback::<i32, _>(Err("最初"), || Err("次")),
            Err("最初")
        );
    }

    #[test]
    fn warpとアダプターは同時に指定できない() {
        let config = DeviceConfig {
            warp: true,
            adapter: Some(AdapterSelector::Index(0)),
            ..Default::default()
        };
        assert!(matches!(config.validate(), Err(Error::Core(_))));
        assert_eq!(DeviceConfig::default().validate(), Ok(()));
    }
}
