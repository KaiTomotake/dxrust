//! 利用者が使うDirect3D 11との連携。

use dxrust_core::{Error as CoreError, ImageError, TextureFormat};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE,
    D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT,
    ID3D11DepthStencilView,
    ID3D11Device,
    ID3D11DeviceContext,
    ID3D11RenderTargetView,
    ID3D11Texture2D,
};

use super::{
    Graph,
    Transparency,
    graph::{GraphTexture, image_error, texture_format},
    render_target::not_screen,
    screen::Screen,
};
#[cfg(doc)]
use crate::DrawScreen;
use crate::{Dx, Error, GraphicsError, app::Inner, error::required};

/// 描画先にする、利用者が作ったDirect3D 11のビューです。[`DrawScreen::External`]に入れます。
///
/// 描画先にできる条件は、[`Dx::set_draw_screen_id3d11_render_target_view`]にあります。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalScreen {
    /// 描くビュー。
    pub render_target_view: ID3D11RenderTargetView,
    /// Zバッファ。`None`なら、画面と大きさとマルチサンプルの設定が同じときだけ、画面のZバッファを使います。
    pub depth_stencil_view: Option<ID3D11DepthStencilView>,
}

fn invalid_texture(reason: &'static str) -> Error {
    CoreError::invalid_argument("texture", reason).into()
}

/// アルファを不透明度として使う形式か。
fn has_alpha(format: TextureFormat) -> bool {
    match format {
        TextureFormat::Normal(color_data) => color_data.has_alpha(),
        TextureFormat::Compressed(_) => true,
    }
}

impl Inner {
    /// 描いた内容を反映した後の、`graph`の描画先としての資源を返す。
    fn drawn_graph_screen(&self, graph: &Graph) -> Result<Screen, Error> {
        let screen = graph.screen(self)?.ok_or_else(|| not_screen("graph"))?;
        self.graphics.get()?.resolve_target()?;
        Ok(screen)
    }
}

/// Direct3D 11のオブジェクトを受け渡しする関数です。DxLibの機能と、自作のDirect3D 11の処理を組み合わせるときに使います。
///
/// 型は、[`windows`](crate::windows)クレートのものです。得たオブジェクトは参照を1つ持ち、破棄すると参照を手放します。
///
/// 得たオブジェクトを使う処理は、次のことに注意してください。
///
/// - [`Dx`]と同じスレッドで使ってください。デバイスコンテキストは、同時に2つのスレッドから使えません。
/// - 自作の描画と、ライブラリの描画の順番をそろえるため、自作の描画の前に、[`Dx::direct3d11_device_context`]を呼んでください。
///   それまでにライブラリの関数で描いたものを、先に描きます。
/// - 自作の処理が終わったら、[`Dx::refresh_dxlib_direct3d_setting`]を呼んでください。
/// - デバイスが失われると、使えなくなります。[`Dx::set_graphics_device_lost_callback_function`]の関数で手放し、
///   [`Dx::set_graphics_device_restore_callback_function`]の関数で得直してください。
/// - オブジェクトを手放さないと、終了した後も、デバイスが残ります。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// let context = dx.direct3d11_device_context()?;
/// let view = dx.direct3d11_back_buffer_render_target_view()?;
/// // SAFETY: ビューとコンテキストは、同じデバイスのものである。
/// unsafe { context.ClearRenderTargetView(&view, &[0.0, 0.5, 1.0, 1.0]) };
/// dx.refresh_dxlib_direct3d_setting()?;
/// dx.screen_flip()?;
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// ライブラリが使っているDirect3D 11のデバイスを返します。`GetUseDirect3D11Device`に当たります。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときは[`GraphicsError::Disabled`]、デバイスを作り直せていないときは[`GraphicsError::DeviceLost`]を返します。
    #[doc(alias = "GetUseDirect3D11Device")]
    pub fn direct3d11_device(&self) -> Result<ID3D11Device, Error> {
        Ok(self.enter().graphics.get()?.device.device.clone())
    }

    /// ライブラリが使っているDirect3D 11のデバイスコンテキストを返します。`GetUseDirect3D11DeviceContext`に当たります。
    ///
    /// 先に、それまでにライブラリの関数で描いたものを、すべて描きます。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときと、先に呼んだ描画に失敗したときは[`Error::Graphics`]を返します。
    #[doc(alias = "GetUseDirect3D11DeviceContext")]
    pub fn direct3d11_device_context(&self) -> Result<ID3D11DeviceContext, Error> {
        let graphics = self.enter().graphics.get()?;
        graphics.render_vertex()?;
        Ok(graphics.device.context.clone().into())
    }

    /// 裏画面のテクスチャを返します。`GetUseDirect3D11BackBufferTexture2D`に当たります。
    ///
    /// 描いたものを反映したテクスチャです。画面にマルチサンプルを使う設定なら、マルチサンプルのテクスチャです。
    /// 画面の大きさを変えると、別のテクスチャになります。スワップチェインのバッファではありません。
    ///
    /// # Errors
    ///
    /// [`Dx::direct3d11_device_context`]と同じです。
    #[doc(alias = "GetUseDirect3D11BackBufferTexture2D")]
    pub fn direct3d11_back_buffer_texture2d(&self) -> Result<ID3D11Texture2D, Error> {
        let screen = self.enter().graphics.get()?.main_screen()?;
        Ok(screen.target_texture().clone())
    }

    /// 裏画面に描くためのビューを返します。`GetUseDirect3D11BackBufferRenderTargetView`に当たります。
    ///
    /// [`Dx::direct3d11_back_buffer_texture2d`]のテクスチャのビューです。
    ///
    /// # Errors
    ///
    /// [`Dx::direct3d11_device_context`]と同じです。
    #[doc(alias = "GetUseDirect3D11BackBufferRenderTargetView")]
    pub fn direct3d11_back_buffer_render_target_view(
        &self,
    ) -> Result<ID3D11RenderTargetView, Error> {
        Ok(self.enter().graphics.get()?.main_screen()?.target_view)
    }

    /// 画面のZバッファのテクスチャを返します。`GetUseDirect3D11DepthStencilTexture2D`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::direct3d11_device_context`]と同じです。
    #[doc(alias = "GetUseDirect3D11DepthStencilTexture2D")]
    pub fn direct3d11_depth_stencil_texture2d(&self) -> Result<ID3D11Texture2D, Error> {
        let screen = self.enter().graphics.get()?.main_screen()?;
        // 画面は、必ずZバッファを持つ。
        let z_buffer =
            required(screen.z_buffer(), "CreateTexture2D").map_err(GraphicsError::from)?;
        Ok(z_buffer.texture)
    }

    /// Direct3D 11のテクスチャから画像を作ります。`CreateGraphFromID3D11Texture2D`に当たります。
    ///
    /// 内容は複製せず、`texture`の参照を持ちます。どちらで変えた内容も、もう一方に反映されます。画像を破棄しても、
    /// `texture`の参照が残っていれば、テクスチャは残ります。
    ///
    /// `texture`は、次の条件を満たさなければなりません。最も大きいミップマップだけを使います。
    ///
    /// - [`Dx::direct3d11_device`]のデバイスで作った、`D3D11_USAGE_DEFAULT`のもの
    /// - `D3D11_BIND_SHADER_RESOURCE`を設定したもの
    /// - 配列、キューブマップ、マルチサンプルでないもの
    /// - 形式が、[`Dx::create_graph`]などで作る画像に使うものか、同じ種類のもの。`_SRGB`と`_TYPELESS`は、
    ///   `DXGI_FORMAT_BC7_UNORM_SRGB`のほかは使えません
    ///
    /// アルファを持つ形式なら、透過を有効にして描くと、アルファを不透明度として使います。
    /// 描画先にはできません。描画先にするには、[`Dx::set_draw_screen_id3d11_render_target_view`]を使います。
    ///
    /// デバイスを作り直した後は、同じ大きさと形式の、すべての成分が0の、新しいテクスチャになります。
    /// `texture`は、前のデバイスのものなので使いません。[`Dx::set_graphics_device_restore_callback_function`]の関数で作り直してください。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, texture: &dxrust::windows::Win32::Graphics::Direct3D11::ID3D11Texture2D) -> Result<(), dxrust::Error> {
    /// let graph = dx.create_graph_from_id3d11_texture2d(texture)?;
    /// dx.draw_graph(0, 0, &graph, true)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - 別のデバイスで作ったテクスチャのとき: [`GraphicsError::DeviceMismatch`]
    /// - 形式を扱えないとき: [`ImageError::UnsupportedFormat`]
    /// - そのほかの条件を満たさないとき: [`CoreError::InvalidArgument`]
    /// - 描画を使わない設定のときと、ビューを作れないとき: [`Error::Graphics`]
    #[doc(alias = "CreateGraphFromID3D11Texture2D")]
    pub fn create_graph_from_id3d11_texture2d(
        &self,
        texture: &ID3D11Texture2D,
    ) -> Result<Graph, Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        graphics.device.check_owner(texture)?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `desc`は書き込み可能である。
        unsafe { texture.GetDesc(&mut desc) };
        let format = texture_format(desc.Format)
            .ok_or_else(|| image_error(ImageError::UnsupportedFormat))?;
        if desc.ArraySize != 1 {
            return Err(invalid_texture("配列とキューブマップは使えません"));
        }
        if desc.SampleDesc.Count != 1 {
            return Err(invalid_texture("マルチサンプルのテクスチャは使えません"));
        }
        if desc.Usage != D3D11_USAGE_DEFAULT {
            return Err(invalid_texture("`D3D11_USAGE_DEFAULT`で作ってください"));
        }
        if desc.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 == 0 {
            return Err(invalid_texture(
                "`D3D11_BIND_SHADER_RESOURCE`を設定してください",
            ));
        }
        let texture = GraphTexture::from_d3d11(
            &graphics,
            texture,
            format,
            (desc.Width, desc.Height),
            has_alpha(format).then_some(Transparency::AlphaChannel),
        )?;
        Ok(Graph::from_texture(inner, texture, None))
    }

    /// 画像のテクスチャを返します。`GetGraphID3D11Texture2D`に当たります。
    ///
    /// 描いたものを反映したテクスチャです。画像の大きさより大きいことがあります。[`Dx::derivation_graph`]などで作った画像では、
    /// 元の画像と同じテクスチャです。使っている部分は、[`Dx::graph_use_base_graph_area`]で得られます。
    ///
    /// マルチサンプルを使う描画先の画像では、サンプルをまとめた後のテクスチャです。変えても、描画先の内容は変わりません。
    ///
    /// # Errors
    ///
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    /// - 描画を使わない設定のときと、先に呼んだ描画に失敗したとき: [`Error::Graphics`]
    #[doc(alias = "GetGraphID3D11Texture2D")]
    pub fn graph_id3d11_texture2d(&self, graph: &Graph) -> Result<ID3D11Texture2D, Error> {
        let inner = self.enter();
        let resource = graph.get(inner)?;
        inner.graphics.get()?.resolve_target()?;
        Ok(resource.texture.gpu()?.texture.clone())
    }

    /// 描画先にできる画像に描くためのビューを返します。`GetGraphID3D11RenderTargetView`に当たります。
    ///
    /// 最初の面の、最も大きいミップマップのビューです。マルチサンプルを使う画像では、マルチサンプルのテクスチャのビューです。
    /// 自作の処理で描いた内容は、次に[`Dx::set_draw_screen`]でこの画像を描画先にし、ほかの描画先に替えたときに、
    /// 画像のほかのミップマップとマルチサンプルをまとめた内容に反映されます。
    ///
    /// # Errors
    ///
    /// - 描画先にできない画像のとき: [`CoreError::InvalidArgument`]
    /// - そのほかは、[`Dx::graph_id3d11_texture2d`]と同じです。
    #[doc(alias = "GetGraphID3D11RenderTargetView")]
    pub fn graph_id3d11_render_target_view(
        &self,
        graph: &Graph,
    ) -> Result<ID3D11RenderTargetView, Error> {
        Ok(self.enter().drawn_graph_screen(graph)?.target_view)
    }

    /// 描画先にできる画像の、専用のZバッファのビューを返します。`GetGraphID3D11DepthStencilView`に当たります。
    ///
    /// 専用のZバッファがなければ、`None`を返します。
    ///
    /// # Errors
    ///
    /// [`Dx::graph_id3d11_render_target_view`]と同じです。
    #[doc(alias = "GetGraphID3D11DepthStencilView")]
    pub fn graph_id3d11_depth_stencil_view(
        &self,
        graph: &Graph,
    ) -> Result<Option<ID3D11DepthStencilView>, Error> {
        let screen = self.enter().drawn_graph_screen(graph)?;
        Ok(screen.z_buffer().map(|z_buffer| z_buffer.view))
    }

    /// Direct3D 11のビューを描画先にします。`SetDrawScreen_ID3D11RenderTargetView`に当たります。
    ///
    /// [`DrawScreen::External`]を[`Dx::set_draw_screen`]に渡すことと同じです。描く範囲とカメラも、同じように戻します。
    /// 元に戻すには、[`Dx::set_draw_screen`]でほかの描画先を設定します。
    ///
    /// `render_target_view`は、次の条件を満たさなければなりません。
    ///
    /// - [`Dx::direct3d11_device`]のデバイスで作った、2次元のテクスチャのもの。配列では、1つの要素だけのビュー(マルチサンプルの配列は使えません)
    /// - 形式が、ブレンドに対応しているもの。[`Dx::get_draw_screen_base_image`]などで内容を読むには、
    ///   [`Dx::create_graph_from_id3d11_texture2d`]で使える形式でなければなりません
    ///
    /// `depth_stencil_view`は、大きさとマルチサンプルの設定が`render_target_view`と同じで、読み取り専用でないものに限ります。
    /// `None`なら、同じ条件を満たすときだけ、画面のZバッファを使います。満たさなければ、Zバッファを使わずに描きます。
    ///
    /// 小さいミップマップは作り直しません。デバイスを作り直すと、描画先は裏画面に戻ります。
    ///
    /// # Errors
    ///
    /// - 別のデバイスで作ったビューのとき: [`GraphicsError::DeviceMismatch`]
    /// - 形式を扱えないとき: [`ImageError::UnsupportedFormat`]
    /// - そのほかの条件を満たさないとき: [`CoreError::InvalidArgument`]
    /// - そのほかは、[`Dx::set_draw_screen`]と同じです。
    #[doc(alias = "SetDrawScreen_ID3D11RenderTargetView")]
    pub fn set_draw_screen_id3d11_render_target_view(
        &self,
        render_target_view: &ID3D11RenderTargetView,
        depth_stencil_view: Option<&ID3D11DepthStencilView>,
    ) -> Result<(), Error> {
        self.set_draw_screen(ExternalScreen {
            render_target_view: render_target_view.clone(),
            depth_stencil_view: depth_stencil_view.cloned(),
        })
    }

    /// 自作の処理で変えたDirect3D 11の設定を、ライブラリの描画に影響しないように戻します。
    /// `RefreshDxLibDirect3DSetting`に当たります。
    ///
    /// ライブラリが作ったデバイスコンテキストを使って描いた後に呼びます。結び付けたシェーダー、描画先、テクスチャ、
    /// 述語([`SetPredication`](windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext::SetPredication))なども、すべて外します。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときは[`GraphicsError::Disabled`]、デバイスを作り直せていないときは[`GraphicsError::DeviceLost`]を返します。
    #[doc(alias = "RefreshDxLibDirect3DSetting")]
    pub fn refresh_dxlib_direct3d_setting(&self) -> Result<(), Error> {
        let graphics = self.enter().graphics.get()?;
        // SAFETY: 引数はなく、コンテキストは有効である。外した状態は、描くたびに設定し直す。
        unsafe { graphics.context().ClearState() };
        Ok(())
    }
}
