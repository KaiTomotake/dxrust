//! モデルの三角形のリストごとの、頂点バッファと索引バッファ。

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_VERTEX_BUFFER, ID3D11Buffer};

use super::{
    super::{
        batch::{Geometry, SkinVertex, Topology, Vertex, create_buffer_with_data},
        device::{Device, FeatureLevel},
        vertex_buffer::create_indices,
    },
    layout::{ModelVertexLayout, SkinInput},
    list::{ListData, ListVertex, Point},
};
use crate::GraphicsError;

/// モデルのデータから作る、GPUのバッファ。最初に描くときに作る。
#[derive(Default)]
pub(crate) struct ModelBuffers {
    lists: RefCell<HashMap<usize, Rc<ListBuffers>>>,
    /// 頂点のデータを変えた回数。
    generation: Cell<u64>,
}

impl ModelBuffers {
    /// 頂点のデータを変えた後に、作り直させる。
    pub(crate) fn clear(&self) {
        self.lists.borrow_mut().clear();
        self.generation.set(self.generation.get() + 1);
    }

    /// 頂点のデータを変えるたびに変わる値。同じ頂点から作ったほかのバッファも古くなったかを調べるのに使う。
    pub(crate) const fn generation(&self) -> u64 {
        self.generation.get()
    }

    /// `index`番目の三角形のリスト`list`のバッファを返す。三角形がなければ`None`。
    pub(super) fn get(
        &self,
        device: &Device,
        index: usize,
        list: ListData<'_>,
    ) -> Result<Option<Rc<ListBuffers>>, GraphicsError> {
        if let Some(buffers) = self.lists.borrow().get(&index) {
            return Ok(Some(Rc::clone(buffers)));
        }
        if list.triangles.indices.is_empty() {
            return Ok(None);
        }
        let buffers = Rc::new(ListBuffers::new(device, list)?);
        self.lists.borrow_mut().insert(index, Rc::clone(&buffers));
        Ok(Some(buffers))
    }
}

/// 1つの三角形のリストのバッファ。
pub(super) struct ListBuffers {
    pub(super) library: ListGeometry,
    /// 頂点の座標の絶対値の最大。有限でない座標があれば、無限大。
    pub(super) extent: f32,
    /// 利用者のシェーダーで描く並び。接線と従法線を、含めないものと含めるものの順。最初に使うときに作る。
    user: [OnceCell<UserGeometry>; 2],
    /// `MapVertex`の頂点バッファ。最初に使うときに作る。
    maps: OnceCell<ID3D11Buffer>,
}

/// 三角形のリストの並び。
pub(super) struct ListGeometry {
    pub(super) surface: Geometry,
    /// 輪郭線を描く三角形だけの並び。なければ`None`。
    pub(super) outline: Option<Geometry>,
}

/// 利用者のシェーダーで描く並び。
pub(super) struct UserGeometry {
    pub(super) geometry: ListGeometry,
    pub(super) layout: ModelVertexLayout,
}

impl ListBuffers {
    fn new(device: &Device, list: ListData<'_>) -> Result<Self, GraphicsError> {
        let extent = list
            .vertices()
            .flat_map(|vertex| vertex.point().position)
            .fold(0.0_f32, |extent, value| {
                if value.is_finite() {
                    extent.max(value.abs())
                } else {
                    f32::INFINITY
                }
            });
        let mut library =
            ListGeometry::library(device, list, list.vertices().map(|vertex| vertex.point()))?;
        let mut skins = Vec::new();
        for skin in list.vertices().filter_map(|vertex| vertex.skin()) {
            skin.append_to(&mut skins);
        }
        if !skins.is_empty() && device.feature_level >= FeatureLevel::Level10_0 {
            library.set_skin(&create_buffer_with_data(
                device,
                &skins,
                D3D11_BIND_VERTEX_BUFFER,
            )?);
        }
        Ok(Self {
            library,
            extent,
            user: Default::default(),
            maps: OnceCell::new(),
        })
    }

    /// 作ってあれば、利用者のシェーダーで描く並びを返す。
    pub(super) fn made_user(&self, layout: ModelVertexLayout) -> Option<&ListGeometry> {
        let user = self.user[usize::from(layout.bump)].get();
        user.map(|user| &user.geometry)
    }

    /// 利用者のシェーダーで描く並びを返す。`bump`なら、接線と従法線を含める。
    pub(super) fn user(
        &self,
        device: &Device,
        list: ListData<'_>,
        bump: bool,
    ) -> Result<&UserGeometry, GraphicsError> {
        let cell = &self.user[usize::from(bump)];
        if let Some(user) = cell.get() {
            return Ok(user);
        }
        let points = list.vertices().map(|vertex| vertex.point());
        let skin = list.skin_input();
        let user = UserGeometry::new(device, list, ModelVertexLayout { bump, skin }, points)?;
        Ok(cell.get_or_init(|| user))
    }

    /// 材質の2枚目以降の画像を使うときの頂点バッファを返す。
    pub(super) fn maps(
        &self,
        device: &Device,
        list: ListData<'_>,
    ) -> Result<&ID3D11Buffer, GraphicsError> {
        if let Some(maps) = self.maps.get() {
            return Ok(maps);
        }
        let points = list.vertices().map(|vertex| vertex.point());
        let maps = create_map_vertices(device, list, points)?;
        Ok(self.maps.get_or_init(|| maps))
    }
}

impl ListGeometry {
    /// ライブラリのシェーダーで描く並びを作る。`points`は、頂点の座標と向き。
    pub(super) fn library(
        device: &Device,
        list: ListData<'_>,
        points: impl Iterator<Item = Point>,
    ) -> Result<Self, GraphicsError> {
        let mut bytes = Vec::new();
        for (vertex, point) in list.vertices().zip(points) {
            vertex.append_library(&point, &mut bytes);
        }
        Self::new(device, list, &bytes, size_of::<Vertex>())
    }

    /// 頂点の座標と向きだけを`points`に替えた並びを作る。索引バッファは共有する。
    pub(super) fn moved(
        &self,
        device: &Device,
        list: ListData<'_>,
        points: impl Iterator<Item = Point>,
    ) -> Result<Self, GraphicsError> {
        let mut bytes = Vec::new();
        for (vertex, point) in list.vertices().zip(points) {
            vertex.append_library(&point, &mut bytes);
        }
        let vertices = create_buffer_with_data(device, &bytes, D3D11_BIND_VERTEX_BUFFER)?;
        let replace = |geometry: &Geometry| Geometry {
            vertices: Some((vertices.clone(), size_of::<Vertex>() as u32)),
            skin: None,
            indices: geometry.indices.clone(),
            ..*geometry
        };
        Ok(Self {
            surface: replace(&self.surface),
            outline: self.outline.as_ref().map(replace),
        })
    }

    fn new(
        device: &Device,
        list: ListData<'_>,
        bytes: &[u8],
        stride: usize,
    ) -> Result<Self, GraphicsError> {
        let vertices = create_buffer_with_data(device, bytes, D3D11_BIND_VERTEX_BUFFER)?;
        let geometry = |indices: &[u32]| -> Result<Geometry, GraphicsError> {
            Ok(Geometry {
                vertices: Some((vertices.clone(), stride as u32)),
                skin: None,
                indices: Some(create_indices(device, indices)?),
                primitive_topology: Topology::Triangles.to_d3d11(),
                topology: Topology::Triangles,
                // 索引バッファは4GiBより小さいので、番号の数は`u32`に収まる。
                num: indices.len() as u32,
                start: 0,
                base_vertex: 0,
            })
        };
        let indices: Vec<_> = list.indices().collect();
        let outline = list.outline_indices();
        Ok(Self {
            surface: geometry(&indices)?,
            outline: if outline.is_empty() {
                None
            } else {
                Some(geometry(&outline)?)
            },
        })
    }

    fn set_skin(&mut self, skin: &ID3D11Buffer) {
        for geometry in [Some(&mut self.surface), self.outline.as_mut()]
            .into_iter()
            .flatten()
        {
            geometry.skin = Some(skin.clone());
        }
    }
}

/// `MapVertex`の頂点バッファを作る。`points`は、頂点の座標と向き。
pub(super) fn create_map_vertices(
    device: &Device,
    list: ListData<'_>,
    points: impl Iterator<Item = Point>,
) -> Result<ID3D11Buffer, GraphicsError> {
    let mut bytes = Vec::new();
    for (vertex, point) in list.vertices().zip(points) {
        vertex.map_vertex(&point).append_to(&mut bytes);
    }
    create_buffer_with_data(device, &bytes, D3D11_BIND_VERTEX_BUFFER)
}

impl UserGeometry {
    /// `points`は、頂点の座標と向き。
    pub(super) fn new(
        device: &Device,
        list: ListData<'_>,
        layout: ModelVertexLayout,
        points: impl Iterator<Item = Point>,
    ) -> Result<Self, GraphicsError> {
        let mut bytes = Vec::new();
        for (vertex, point) in list.vertices().zip(points) {
            let skin = skin_of(&vertex, layout.skin);
            layout.append_to(&vertex.shader_vertex(&point), &skin, &mut bytes);
        }
        Ok(Self {
            geometry: ListGeometry::new(device, list, &bytes, layout.stride())?,
            layout,
        })
    }
}

fn skin_of(vertex: &ListVertex<'_>, input: SkinInput) -> SkinVertex {
    match input {
        SkinInput::None => SkinVertex::default(),
        SkinInput::Bones4 | SkinInput::Bones8 => vertex.skin().unwrap_or_default(),
    }
}
