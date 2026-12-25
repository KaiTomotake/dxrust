//! 画像の1つの面のミップマップと、シェーダーが同時に描く複数の描画先。

use dxrust_core::Error as CoreError;
use windows::Win32::Graphics::Direct3D11::{ID3D11RenderTargetView, ID3D11Texture2D};

use super::{Graphics, graph::Graph, render_target::not_screen, screen::Screen};
use crate::{Dx, Error, GraphicsError, app::Inner};

/// 同時に描画先にできる画像の数の、すべての機能レベルでの上限。
const MAX_TARGET_NUM: usize = 8;

/// 描画先にする、画像の1つの面の、1つのミップマップです。
///
/// [`Dx::set_draw_screen`]と[`Dx::set_render_target_to_shader`]に渡します。画像から変換すると、最初の面の、
/// 最も大きいミップマップになります。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{GraphOptions, GraphSurface, ScreenOptions};
///
/// let options = GraphOptions {
///     draw_valid: Some(ScreenOptions::default()),
///     cube_map: true,
///     ..Default::default()
/// };
/// let cube = dx.make_graph_with_options(256, 256, &options)?;
/// for surface in 0..6 {
///     let target = GraphSurface { surface, ..(&cube).into() };
///     dx.set_draw_screen(target)?;
///     dx.clear_draw_screen()?;
///     // ここで、それぞれの向きの景色を描きます。
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct GraphSurface {
    /// 描画先にできる画像。
    pub graph: Graph,
    /// 面の番号。キューブマップでは0から5、ほかの画像では0です。
    ///
    /// キューブマップでは、順に、X軸の正と負、Y軸の正と負、Z軸の正と負の向きの面です。
    pub surface: u32,
    /// ミップマップの番号。0が最も大きく、1つ増えるごとに幅と高さが半分になります。
    pub mip_level: u32,
}

impl From<Graph> for GraphSurface {
    fn from(graph: Graph) -> Self {
        Self {
            graph,
            surface: 0,
            mip_level: 0,
        }
    }
}

impl From<&Graph> for GraphSurface {
    fn from(graph: &Graph) -> Self {
        graph.clone().into()
    }
}

impl GraphSurface {
    /// 描画先としての資源を作る。`name`は、描画先にできないときのエラーに使う引数の名前。
    pub(super) fn screen(
        &self,
        inner: &Inner,
        graphics: &Graphics,
        name: &'static str,
    ) -> Result<Screen, Error> {
        let screen = self.graph.screen(inner)?.ok_or_else(|| not_screen(name))?;
        if self.surface >= screen.surface_num() {
            return Err(CoreError::invalid_argument(name, "画像にない面の番号です").into());
        }
        if self.mip_level >= screen.mip_map_count() {
            let reason = "画像にないミップマップの番号です";
            return Err(CoreError::invalid_argument(name, reason).into());
        }
        Ok(screen.surface(&graphics.device, self.surface, self.mip_level)?)
    }

    /// 小さいミップマップなら、画像のミップマップを自動で作り直さないようにする。
    pub(super) fn keep_mip_maps(&self, screen: &Screen) {
        if self.mip_level > 0 {
            screen.keep_mip_maps();
        }
    }
}

/// 2つ目以降の描画先。
struct ShaderTarget {
    screen: Screen,
    /// `screen`の画像。設定している間は残す。
    surface: GraphSurface,
}

impl ShaderTarget {
    fn new(inner: &Inner, graphics: &Graphics, surface: GraphSurface) -> Result<Self, Error> {
        Ok(Self {
            screen: surface.screen(inner, graphics, "target")?,
            surface,
        })
    }
}

/// 2つ目以降の描画先の一覧。最初の要素が、描画先の番号の1に当たる。
#[derive(Default)]
pub(super) struct ShaderTargets([Option<ShaderTarget>; MAX_TARGET_NUM - 1]);

/// 2つ目以降の描画先にする、画像の面。
pub(super) type TargetSurfaces = [Option<GraphSurface>; MAX_TARGET_NUM - 1];

impl ShaderTargets {
    /// `surfaces`の資源を作る。
    pub(super) fn new(
        inner: &Inner,
        graphics: &Graphics,
        surfaces: &TargetSurfaces,
    ) -> Result<Self, Error> {
        let mut targets = Self::default();
        for (target, surface) in targets.0.iter_mut().zip(surfaces) {
            if let Some(surface) = surface {
                *target = Some(ShaderTarget::new(inner, graphics, surface.clone())?);
            }
        }
        Ok(targets)
    }

    pub(super) fn into_surfaces(self) -> TargetSurfaces {
        self.0.map(|target| target.map(|target| target.surface))
    }

    fn screens(&self) -> impl Iterator<Item = &Screen> {
        self.0.iter().flatten().map(|target| &target.screen)
    }

    /// `texture`を使う描画先があるか。
    pub(super) fn contains(&self, texture: &ID3D11Texture2D) -> bool {
        self.screens().any(|screen| screen.texture == *texture)
    }
}

impl Graphics {
    /// 2つ目以降の描画先を、番号の順に返す。
    pub(super) fn shader_target_screens(&self) -> Vec<Screen> {
        self.shader_targets.borrow().screens().cloned().collect()
    }

    /// シェーダーが同時に描く、すべての描画先のビューを返す。設定していない番号は`None`にする。
    ///
    /// Direct3D 11は、同時に使えない組み合わせを、エラーを返さずに拒む。そのため、先に調べる。
    pub(super) fn shader_target_views(
        &self,
        main: &Screen,
    ) -> Result<Vec<Option<ID3D11RenderTargetView>>, GraphicsError> {
        let targets = self.shader_targets.borrow();
        let mut used = vec![main];
        for screen in targets.screens() {
            if !used.iter().all(|other| other.can_draw_with(screen)) {
                return Err(GraphicsError::RenderTargetMismatch);
            }
            used.push(screen);
        }
        let mut views = vec![Some(main.target_view.clone())];
        views.extend(targets.0.iter().map(|target| {
            let target = target.as_ref()?;
            Some(target.screen.target_view.clone())
        }));
        // 機能レベルの上限を超える番号は、設定できないため、必ず末尾の`None`になる。
        while let Some(None) = views.last() {
            views.pop();
        }
        Ok(views)
    }
}

/// シェーダーの描画先の関数です。
impl Dx {
    /// 利用者のシェーダーで描くときの、`index`番目の描画先を設定します。`SetRenderTargetToShader`に当たります。
    ///
    /// ピクセルシェーダーの`SV_Target0`から`SV_Target7`の出力が、同じ番号の描画先に書き込まれます。`None`なら、
    /// その番号の描画先を外します。
    ///
    /// 番号の0は、[`Dx::set_draw_screen`]の描画先です。`Some`を渡すと、[`Dx::set_draw_screen`]を呼んだときと同じ
    /// 結果になります。画面を描画先にするときは、[`Dx::set_draw_screen`]を使ってください。
    ///
    /// 番号の1以降の描画先は、次のように扱います。
    ///
    /// - 利用者のシェーダーを使わない描画では、変わりません。
    /// - [`Dx::clear_draw_screen`]と[`Dx::clear_draw_screen_rect`]は、すべての描画先を塗りつぶします。
    /// - [`Dx::set_draw_screen`]を呼んでも、画面の大きさを変えても残ります。
    /// - 描く範囲、カメラ、Zバッファは、番号の0の描画先に合わせます。
    /// - 設定している間は、[`Dx::draw_graph`]などで描けません。先に外してください。
    /// - 設定した画像の[`Graph`]をすべて破棄しても、設定を変えるまで画像は残ります。
    ///
    /// 同時に使う描画先は、大きさとマルチサンプルの設定が同じで、別々の面かミップマップでなければなりません。
    /// 違うときは、描くときに[`GraphicsError::RenderTargetMismatch`]になります。
    /// 機能レベル9.3では、1画素のバイト数も同じにしてください。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let color = dx.make_screen(640, 480, false)?;
    /// let normal = dx.make_screen(640, 480, true)?;
    /// dx.set_draw_screen(&color)?;
    /// dx.set_render_target_to_shader(1, Some(normal.into()))?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 失敗したときは、設定を変えません。
    ///
    /// - `index`が[`Dx::multi_draw_screen_num`]以上のときと、0に`None`を渡したとき: [`CoreError::InvalidArgument`]
    /// - 描画先にできない画像か、画像にない面かミップマップのとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    /// - 描画を使わない設定のとき、先に呼んだ描画に失敗したとき、描画先のビューを作れないとき: [`Error::Graphics`]
    /// - `index`が0のとき: [`Dx::set_draw_screen`]と同じエラー
    pub fn set_render_target_to_shader(
        &self,
        index: usize,
        target: Option<GraphSurface>,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        if index >= graphics.device.feature_level.multi_draw_screen_num() as usize {
            let reason = "同時に描画先にできる数より小さくしてください";
            return Err(CoreError::invalid_argument("index", reason).into());
        }
        let Some(index) = index.checked_sub(1) else {
            let target = target.ok_or(CoreError::invalid_argument(
                "target",
                "番号の0の描画先は、外せません",
            ))?;
            return self.set_draw_screen(target);
        };
        let target = target
            .map(|surface| ShaderTarget::new(inner, &graphics, surface))
            .transpose()?;
        // 外す描画先の内容を、画像として使えるようにする。新しい描画先のミップマップを、作り直さなくなる前にも必要である。
        graphics.resolve_target()?;
        if let Some(target) = &target {
            target.surface.keep_mip_maps(&target.screen);
        }
        let old = std::mem::replace(&mut graphics.shader_targets.borrow_mut().0[index], target);
        drop(old);
        Ok(())
    }
}
