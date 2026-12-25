//! dxrust自身の試験のための機能です。利用者向けではなく、互換性を保証しません。
//!
//! 公開APIから見えない状態を、`tests/`の試験で確かめるために使います。

mod joypad;
mod music;
mod sound;
mod text_input;

use std::{cell::Cell, rc::Rc};

use dxrust_model::ModelData;
use windows::{
    Win32::{
        Foundation::{E_FAIL, LRESULT},
        Graphics::{
            Direct3D11::{
                D3D11_BIND_VERTEX_BUFFER,
                D3D11_BUFFER_DESC,
                D3D11_CPU_ACCESS_READ,
                D3D11_MAP_READ,
                D3D11_MAPPED_SUBRESOURCE,
                D3D11_SAMPLER_DESC,
                D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_DEFAULT,
                D3D11_USAGE_STAGING,
                ID3D11Buffer,
                ID3D11Texture2D,
            },
            Dxgi::{
                Common::{
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_FORMAT_B8G8R8X8_UNORM,
                    DXGI_FORMAT_BC1_UNORM,
                    DXGI_FORMAT_D16_UNORM,
                    DXGI_FORMAT_D24_UNORM_S8_UINT,
                    DXGI_FORMAT_D32_FLOAT,
                    DXGI_FORMAT_R8G8B8A8_UNORM,
                    DXGI_FORMAT_R16_FLOAT,
                    DXGI_FORMAT_R16_TYPELESS,
                    DXGI_FORMAT_R24G8_TYPELESS,
                    DXGI_FORMAT_R32_TYPELESS,
                },
                IDXGIDevice1,
                IDXGISwapChain1,
            },
        },
        UI::Input::Touch::TOUCHINPUT,
    },
    core::Interface as _,
};

pub use self::{
    joypad::{JoypadApi, use_joypad_api},
    music::{ManualMidiOutput, music_sound, use_missing_midi_device},
    sound::{
        ManualSoundOutput,
        player_count,
        sound_count,
        use_missing_sound_device,
        wait_stream_sound,
    },
    text_input::{
        ImeComposition,
        draw_ime_mode,
        receive_ime_composition,
        set_cursor_brink_elapsed,
        set_ime_composition,
        set_tsf_candidates,
        uses_tsf,
    },
};
use crate::{
    BaseImage,
    ChannelFormat,
    ChannelType,
    Dx,
    Error,
    FeatureLevel,
    Font,
    Graph,
    GraphicsError,
    Model,
    Movie,
    MultiSample,
    Rect,
    ShadowMap,
    TextureFormat,
    ZBufferBitDepth,
    app::Inner,
    error::{OsResultExt as _, required},
    graphics::{
        Composition,
        Geometry,
        Graphics,
        Screen,
        ShaderDraw,
        Topology,
        compile_all_shaders,
    },
    handle::{Handle, HandleType, Resource},
    window::Message,
};

/// 受け取ったメッセージの番号と`wparam`を渡す関数。
pub type MessageHook = Rc<dyn Fn(u32, usize)>;

/// 読み戻した画像。画素は左上から右へ、上から下へ並び、R、G、B、Aの順です。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

impl Image {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        assert!(x < self.width && y < self.height, "({x}, {y})は画像の外");
        self.pixels[(y * self.width + x) as usize]
    }
}

/// グラフィックスデバイスが失われたことにします。作り直すまで、描画と表示が`code`で失敗します。
///
/// Direct3D 11には、デバイスを失わせる公開された関数がないためのものです。
pub fn lose_device(dx: &Dx, code: windows::core::HRESULT) -> Result<(), Error> {
    dx.enter().graphics.get()?.device.lost.set(Some(code));
    Ok(())
}

/// グラフィックスデバイスの作り直しを、`count`回失敗させます。
///
/// `handle_num`が`None`なら、デバイスを作れないことにします。`Some`なら、デバイスと、その数のハンドルの資源を作った後で失敗させます。
pub fn fail_device_rebuilds(dx: &Dx, count: u32, handle_num: Option<usize>) {
    let recovery = &dx.enter().graphics.recovery;
    recovery.failures.set((count, handle_num));
}

/// 裏画面を読み戻します。画像を描画先にしているときも、裏画面を読みます。
pub fn read_back_screen(dx: &Dx) -> Result<Image, Error> {
    let graphics = dx.enter().graphics.get()?;
    Ok(read_back(&graphics, &graphics.main_screen()?.texture, 0)?)
}

/// モデルのデータを返します。
pub fn model_data(dx: &Dx, model: &Model) -> Result<ModelData, Error> {
    model.data(dx.enter())
}

/// モデルのテクスチャに使う画像を、テクスチャの番号の順に返します。
pub fn model_textures(dx: &Dx, model: &Model) -> Result<Vec<Option<Graph>>, Error> {
    model.graphs(dx.enter())
}

/// 現在の描画先と一緒に使うZバッファの、`rect`の内側のZ値を`depth`(手前が0、奥が1)にします。描画先の内側だけを変えます。
pub fn fill_z_buffer(dx: &Dx, rect: Rect, depth: f32) -> Result<(), Error> {
    let graphics = dx.enter().graphics.get()?;
    Ok(graphics.fill_target(rect, None, depth)?)
}

/// 現在の描画先と一緒に使うZバッファを読み戻します。Zバッファがなければ`None`を返します。
///
/// 整数の形式では整数の値を、32ビットの形式では`f32`のビット列を、左上から右へ、上から下へ並べます。
pub fn read_back_z_buffer(dx: &Dx) -> Result<Option<Vec<u32>>, Error> {
    let graphics = dx.enter().graphics.get()?;
    graphics.render_vertex()?;
    let Some(z_buffer) = graphics.z_buffer() else {
        return Ok(None);
    };
    let desc = texture_desc(&z_buffer.texture);
    let (byte, mask) = match desc.Format {
        DXGI_FORMAT_D16_UNORM | DXGI_FORMAT_R16_TYPELESS => (2, u32::MAX),
        DXGI_FORMAT_D24_UNORM_S8_UINT | DXGI_FORMAT_R24G8_TYPELESS => (4, 0xFF_FFFF),
        DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_TYPELESS => (4, u32::MAX),
        format => panic!("{format:?}は読み戻せない"),
    };
    let data = read_back_rows(
        &graphics,
        &z_buffer.texture,
        0,
        desc.Width as usize * byte,
        desc.Height as usize,
    )?;
    let value = |bytes: &[u8]| {
        let mut value = [0; 4];
        value[..byte].copy_from_slice(bytes);
        u32::from_le_bytes(value) & mask
    };
    Ok(Some(data.chunks_exact(byte).map(value).collect()))
}

/// 現在の描画先と一緒に使うZバッファの、設定したビット数と、実際のサンプル数と品質を返します。
///
/// Zバッファがなければ`None`を返します。読み戻せないマルチサンプルのZバッファでも使えます。
pub fn z_buffer_settings(dx: &Dx) -> Result<Option<(ZBufferBitDepth, MultiSample)>, Error> {
    let graphics = dx.enter().graphics.get()?;
    Ok(graphics.z_buffer().map(|z_buffer| {
        let sample = texture_desc(&z_buffer.texture).SampleDesc;
        let multi_sample = MultiSample {
            samples: sample.Count,
            quality: sample.Quality,
        };
        (z_buffer.bit_depth(), multi_sample)
    }))
}

/// 現在の描画先の、実際のサンプル数と品質を返します。
pub fn draw_screen_multi_sample(dx: &Dx) -> Result<MultiSample, Error> {
    let graphics = dx.enter().graphics.get()?;
    let (samples, quality) = graphics.screen()?.sample();
    Ok(MultiSample { samples, quality })
}

/// 1つの成分が8ビットの画像の、`mip_map`番目のミップマップを読み戻します。
pub fn read_back_graph(dx: &Dx, graph: &Graph, mip_map: u32) -> Result<Image, Error> {
    let inner = dx.enter();
    let graphics = inner.graphics.get()?;
    graphics.resolve_target()?;
    Ok(read_back(&graphics, &graph.texture(inner)?.0, mip_map)?)
}

/// シャドウマップの深度を、左上から右へ、上から下へ並べて返します。
pub fn read_back_shadow_map(dx: &Dx, shadow_map: &ShadowMap) -> Result<Vec<f32>, Error> {
    let inner = dx.enter();
    let graphics = inner.graphics.get()?;
    graphics.resolve_target()?;
    let texture = &shadow_map.texture(inner)?;
    let desc = texture_desc(texture);
    assert_eq!(desc.Format, DXGI_FORMAT_R16_FLOAT);
    let (width, height) = (desc.Width as usize, desc.Height as usize);
    let data = read_back_rows(&graphics, texture, 0, width * 2, height)?;
    let format = ChannelFormat::new(1, ChannelType::F16)?;
    let image = BaseImage::from_raw(desc.Width, desc.Height, format.into(), width * 2, data)?;
    let pixels = (0..desc.Height).flat_map(|y| (0..desc.Width).map(move |x| (x, y)));
    pixels
        .map(|(x, y)| Ok(image.get_pixel_f(x as i32, y as i32)?.r))
        .collect()
}

/// 影の計算のために、シャドウマップが描画の処理に残っているかを返します。
pub fn holds_shadow_map(dx: &Dx) -> Result<bool, Error> {
    Ok(dx.enter().graphics.get()?.holds_shadow_map())
}

/// 画像の`surface`番目の面の、`mip_map`番目のミップマップを、テクスチャの形式のまま読み戻します。
pub fn read_back_graph_surface(
    dx: &Dx,
    graph: &Graph,
    surface: u32,
    mip_map: u32,
) -> Result<BaseImage, Error> {
    let inner = dx.enter();
    let graphics = inner.graphics.get()?;
    graphics.resolve_target()?;
    let (texture, format) = &graph.texture(inner)?;
    let TextureFormat::Normal(color_data) = format else {
        panic!("{format:?}は読み戻せない");
    };
    let desc = texture_desc(texture);
    let (width, height) = (
        (desc.Width >> mip_map).max(1),
        (desc.Height >> mip_map).max(1),
    );
    assert!(surface < desc.ArraySize && mip_map < desc.MipLevels);
    let row_byte = width as usize * color_data.pixel_byte();
    let subresource = surface * desc.MipLevels + mip_map;
    let data = read_back_rows(&graphics, texture, subresource, row_byte, height as usize)?;
    Ok(BaseImage::from_raw(
        width,
        height,
        *color_data,
        row_byte,
        data,
    )?)
}

/// 圧縮形式の画像の`surface`番目の面の、`mip_map`番目のミップマップのデータを読み戻します。
pub fn read_back_compressed_graph(
    dx: &Dx,
    graph: &Graph,
    surface: u32,
    mip_map: u32,
) -> Result<Vec<u8>, Error> {
    let inner = dx.enter();
    let graphics = inner.graphics.get()?;
    let (texture, _) = &graph.texture(inner)?;
    let desc = texture_desc(texture);
    let block_byte = match desc.Format {
        DXGI_FORMAT_BC1_UNORM => 8,
        format => panic!("{format:?}は読み戻せない"),
    };
    assert!(surface < desc.ArraySize && mip_map < desc.MipLevels);
    let blocks = |size: u32| (size >> mip_map).max(1).div_ceil(4) as usize;
    let row_byte = blocks(desc.Width) * block_byte;
    Ok(read_back_rows(
        &graphics,
        texture,
        surface * desc.MipLevels + mip_map,
        row_byte,
        blocks(desc.Height),
    )?)
}

/// 描画の後に設定されているサンプラーの、`D3D11_FILTER`の値と`MaxAnisotropy`を返します。
pub fn bound_sampler(dx: &Dx) -> Result<(i32, u32), Error> {
    let graphics = dx.enter().graphics.get()?;
    graphics.render_vertex()?;
    let mut samplers = [None];
    let mut desc = D3D11_SAMPLER_DESC::default();
    // SAFETY: 状態の取得だけで、`samplers`と`desc`は書き込み可能である。
    unsafe {
        graphics
            .device
            .context
            .PSGetSamplers(0, Some(&mut samplers));
        let [sampler] = samplers;
        required(sampler, "PSGetSamplers")
            .map_err(GraphicsError::from)?
            .GetDesc(&mut desc);
    }
    Ok((desc.Filter.0, desc.MaxAnisotropy))
}

/// 設定した利用者のシェーダーで、頂点のデータを渡さずに、三角形のリストとして`vertex_num`個の頂点を描きます。
///
/// `three_d`なら、3D描画用のZバッファの設定を使います。
pub fn draw_with_user_shader(dx: &Dx, vertex_num: u32, three_d: bool) -> Result<(), Error> {
    let geometry = Geometry::without_vertices(Topology::Triangles, vertex_num);
    let draw = ShaderDraw {
        geometry: &geometry,
        layout: None,
        texture: None,
    };
    dx.enter()
        .draw_with_user_shader(&draw, three_d, ("vertex_num", &|| 0.0))
}

/// 裏画面を、`width`×`height`のウィンドウに表示するときの画像にします。
pub fn compose(dx: &Dx, width: u32, height: u32, window_mode: bool) -> Result<Image, Error> {
    let inner = dx.enter();
    let graphics = inner.graphics.get()?;
    let target = Screen::plain(&graphics.device, width, height)?;
    let screen = graphics.main_screen()?;
    let view = Composition {
        image: window_mode.then(|| screen.size()),
        ..inner.composition((width, height))
    };
    graphics.compose(&screen, &target, &view, &inner.graphics.background_color())?;
    Ok(read_back(&graphics, &target.texture, 0)?)
}

thread_local! {
    static DISPLAY_MODE_FAILURES: Cell<u32> = const { Cell::new(0) };
    static DISPLAY_RESTORE_FAILURES: Cell<u32> = const { Cell::new(0) };
    static PLACEMENT_FAILURES: Cell<u32> = const { Cell::new(0) };
}

/// このスレッドで次にウィンドウの大きさと位置を変えるときから、`count`回だけ失敗させます。
pub fn fail_placements(count: u32) {
    PLACEMENT_FAILURES.set(count);
}

/// [`fail_placements`]で決めた回数だけ`Error`を返す。
pub(crate) fn check_placement() -> Result<(), crate::OsError> {
    if PLACEMENT_FAILURES.replace(PLACEMENT_FAILURES.get().saturating_sub(1)) > 0 {
        return Err(crate::OsError::new("SetWindowPos", E_FAIL));
    }
    Ok(())
}

/// このスレッドで次に画面モードを変えるときから、`count`回だけ失敗させます。元に戻す処理は失敗させません。
pub fn fail_display_mode_changes(count: u32) {
    DISPLAY_MODE_FAILURES.set(count);
}

/// このスレッドで次に元の画面モードに戻すときから、`count`回だけ失敗させます。
pub fn fail_display_mode_restores(count: u32) {
    DISPLAY_RESTORE_FAILURES.set(count);
}

/// 画面モードの変更を失敗させるなら`true`を返す。`restore`は、元に戻す処理か。
pub(crate) fn take_display_mode_failure(restore: bool) -> bool {
    let failures = if restore {
        &DISPLAY_RESTORE_FAILURES
    } else {
        &DISPLAY_MODE_FAILURES
    };
    failures.replace(failures.get().saturating_sub(1)) > 0
}

/// 指定した機能レベルで使うすべてのシェーダーを、その機能レベル向けにコンパイルします。
pub fn compile_shaders(level: FeatureLevel) -> Result<(), Error> {
    Ok(compile_all_shaders(level)?)
}

/// スワップチェインとデバイスの実際の状態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Presentation {
    /// 次に表示するバッファの内容。
    pub image: Image,
    /// これまでに表示した回数。
    pub present_count: u32,
    /// `DXGI_SWAP_EFFECT`の値。
    pub swap_effect: i32,
    /// デバイスの作成に使った`D3D11_CREATE_DEVICE_FLAG`の値。
    pub creation_flags: u32,
    /// 先に進められる画面の数。
    pub maximum_frame_latency: u32,
}

/// スワップチェインとデバイスの状態を調べます。
///
/// バッファは2枚あるため、表示した画像を調べるときは、[`SwapEffect::Sequential`](crate::SwapEffect)で
/// 同じ内容を2回表示しておきます。
pub fn presentation(dx: &Dx) -> Result<Presentation, Error> {
    let graphics = dx.enter().graphics.get()?;
    Ok(inspect(&graphics, graphics.swap_chain())?)
}

/// [`Dx::set_screen_flip_target_window`]で設定したウィンドウに、次に表示するバッファの内容を返します。設定していなければ`None`です。
pub fn flip_target_presentation(dx: &Dx) -> Result<Option<Presentation>, Error> {
    let graphics = dx.enter().graphics.get()?;
    let Some(swap_chain) = graphics.flip_target_swap_chain() else {
        return Ok(None);
    };
    Ok(Some(inspect(&graphics, &swap_chain)?))
}

fn inspect(
    graphics: &Graphics,
    swap_chain: &IDXGISwapChain1,
) -> Result<Presentation, GraphicsError> {
    let device = &graphics.device.device;
    // SAFETY: どれも状態の取得だけで、取得したオブジェクトの参照数は`windows`クレートが管理する。
    unsafe {
        let texture: ID3D11Texture2D = swap_chain.GetBuffer(0).os("GetBuffer")?;
        let dxgi_device: IDXGIDevice1 = device.cast().os("IDXGIDevice1の取得")?;
        Ok(Presentation {
            image: read_back(graphics, &texture, 0)?,
            present_count: swap_chain.GetLastPresentCount().os("GetLastPresentCount")?,
            swap_effect: swap_chain.GetDesc1().os("GetDesc1")?.SwapEffect.0,
            creation_flags: device.GetCreationFlags(),
            maximum_frame_latency: dxgi_device
                .GetMaximumFrameLatency()
                .os("GetMaximumFrameLatency")?,
        })
    }
}

fn texture_desc(texture: &ID3D11Texture2D) -> D3D11_TEXTURE2D_DESC {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: `desc`は書き込み可能である。
    unsafe { texture.GetDesc(&mut desc) };
    desc
}

/// `texture`の`mip_map`番目のミップマップを読み戻す。形式は、1画素が4バイトのRGBA、BGRA、BGRXに限る。
///
/// アルファのないBGRXでは、シェーダーで読むときと同じく、アルファを255とする。
fn read_back(
    graphics: &Graphics,
    texture: &ID3D11Texture2D,
    mip_map: u32,
) -> Result<Image, GraphicsError> {
    let desc = texture_desc(texture);
    let (bgra, opaque) = match desc.Format {
        DXGI_FORMAT_R8G8B8A8_UNORM => (false, false),
        DXGI_FORMAT_B8G8R8A8_UNORM => (true, false),
        DXGI_FORMAT_B8G8R8X8_UNORM => (true, true),
        format => panic!("{format:?}は読み戻せない"),
    };
    let (width, height) = (
        (desc.Width >> mip_map).max(1),
        (desc.Height >> mip_map).max(1),
    );
    let data = read_back_rows(
        graphics,
        texture,
        mip_map,
        width as usize * 4,
        height as usize,
    )?;
    let (pixels, _) = data.as_chunks::<4>();
    let mut pixels = pixels.to_vec();
    if bgra {
        for pixel in &mut pixels {
            pixel.swap(0, 2);
        }
    }
    if opaque {
        for pixel in &mut pixels {
            pixel[3] = 255;
        }
    }
    Ok(Image {
        width,
        height,
        pixels,
    })
}

/// `texture`の`subresource`番目のサブリソースを、余白を除いた`row_byte`バイトの行(圧縮形式ではブロックの行)を
/// `row_num`個つなげて返す。`row_byte`と`row_num`は、テクスチャの大きさと形式に合わせる。
fn read_back_rows(
    graphics: &Graphics,
    texture: &ID3D11Texture2D,
    subresource: u32,
    row_byte: usize,
    row_num: usize,
) -> Result<Vec<u8>, GraphicsError> {
    let mut desc = texture_desc(texture);
    assert!(subresource < desc.ArraySize * desc.MipLevels);
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    desc.MiscFlags = 0;

    let device = &graphics.device;
    let mut staging = None;
    // SAFETY: `desc`は有効で、`staging`は書き込み可能である。
    unsafe {
        device
            .device
            .CreateTexture2D(&desc, None, Some(&mut staging))
    }
    .os("CreateTexture2D")?;
    let staging = required(staging, "CreateTexture2D")?;

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    let mut data = Vec::with_capacity(row_byte * row_num);
    // SAFETY: 2つのテクスチャは、同じデバイスで作った、同じ大きさと形式である。
    // `Map`が成功してから`Unmap`まで、`pData`から`RowPitch`ごとに各行を読める。
    unsafe {
        device.context.CopyResource(&staging, texture);
        device
            .context
            .Map(&staging, subresource, D3D11_MAP_READ, 0, Some(&mut mapped))
            .os("Map")?;
        assert!(row_byte <= mapped.RowPitch as usize);
        for y in 0..row_num {
            let row = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
            data.extend_from_slice(std::slice::from_raw_parts(row, row_byte));
        }
        device.context.Unmap(&staging, subresource);
    }
    Ok(data)
}

/// ウィンドウが受け取るメッセージごとに呼ぶ関数を設定します。
pub fn set_message_hook(dx: &Dx, hook: impl Fn(u32, usize) + 'static) {
    *dx.enter().message_hook.borrow_mut() = Some(Rc::new(hook));
}

pub(crate) use self::joypad::joypad_api;

pub(crate) fn handle_message(inner: &Inner, message: &Message) -> Option<LRESULT> {
    if inner.panics.is_pending() {
        return None;
    }
    // 呼び出す前に借用を手放す。
    let hook = inner.message_hook.borrow().clone();
    if let Some(hook) = hook {
        hook(message.id, message.wparam.0);
    }
    None
}

impl Resource for ProbeResource {
    const HANDLE_TYPE: Option<HandleType> = None;

    fn dump_info(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        Ok(())
    }
}

/// `WM_TOUCH`で`inputs`が届いたときと同じ処理をします。
///
/// タッチパネルがなくても試験できるように、OSから情報を取得する部分だけを省きます。
pub fn record_touch(dx: &Dx, inputs: &[TOUCHINPUT]) {
    dx.enter().record_touch(inputs);
}

struct ProbeResource {
    buffer: ID3D11Buffer,
    dropped: Rc<Cell<u32>>,
}

impl Drop for ProbeResource {
    fn drop(&mut self) {
        self.dropped.set(self.dropped.get() + 1);
    }
}

/// ハンドルの寿命と所有者の照合を確かめるためのハンドル。
#[derive(Clone)]
pub struct Probe(Handle<ProbeResource>);

impl Probe {
    /// `size`バイトのバッファを持つハンドルを作ります。解放されると`dropped`が1増えます。
    pub fn new(dx: &Dx, size: u32, dropped: Rc<Cell<u32>>) -> Result<Self, Error> {
        let inner = dx.enter();
        let graphics = inner.graphics.get()?;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut buffer = None;
        // SAFETY: `desc`は有効で、`buffer`は書き込み可能である。
        unsafe {
            graphics
                .device
                .device
                .CreateBuffer(&desc, None, Some(&mut buffer))
        }
        .os("CreateBuffer")
        .map_err(GraphicsError::from)?;
        let buffer = required(buffer, "CreateBuffer").map_err(GraphicsError::from)?;
        Ok(Self(Handle::new(inner, ProbeResource { buffer, dropped })))
    }

    /// バッファの大きさを返します。
    pub fn size(&self, dx: &Dx) -> Result<u32, Error> {
        let resource = self.0.get(dx.enter())?;
        let mut desc = D3D11_BUFFER_DESC::default();
        // SAFETY: `desc`は書き込み可能である。
        unsafe { resource.buffer.GetDesc(&mut desc) };
        Ok(desc.ByteWidth)
    }
}

/// キャッシュにある文字の数と、`text`の文字ごとに、キャッシュにあるかを返します。
pub fn font_cache(dx: &Dx, font: &Font, text: &str) -> Result<(usize, Vec<bool>), Error> {
    font.cached(dx.enter(), text)
}

/// 動画の再生位置を進める時計を、`clock`(マイクロ秒)で止めます。`None`なら、OSの時計に戻します。
pub fn set_movie_clock(dx: &Dx, clock: Option<u64>) {
    dx.enter().movie.clock.set(clock);
}

/// 動画の映像の復号を、`read`に替えます。
///
/// `read`は、表示するフレームの番号と、直前に位置を合わせ直したかを受け取り、動画と同じ大きさの画像を返します。画像が変わらなければ`None`を返します。
pub fn replace_movie_decoder(
    movie: &Movie,
    read: impl FnMut(u64, bool) -> Option<BaseImage> + 'static,
) {
    movie.replace_decoder(Box::new(read));
}
