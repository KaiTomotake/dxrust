//! フレームの検索と、フレームとメッシュの大きさと初期状態。

use std::ops::Range;

use dxrust_core::math::Vector;

use super::{MeshCulling, ModelData, TriangleList};

impl ModelData {
    /// 名前が`name`のフレームのうち、最初のものの番号を返します。
    pub fn search_frame(&self, name: &str) -> Option<usize> {
        self.frames.iter().position(|frame| frame.name == name)
    }

    /// `parent`番目のフレームの子孫のうち、名前が`name`の最初のものの番号を返します。
    ///
    /// `parent`が`None`なら、最上位のフレームだけから探します。
    ///
    /// # Panics
    ///
    /// `parent`番目のフレームがないとき。
    pub fn search_frame_child(&self, parent: Option<usize>, name: &str) -> Option<usize> {
        let is_match = |&index: &usize| self.frames[index].name == name;
        match parent {
            Some(parent) => {
                let descendants = parent + 1..parent + 1 + self.frames[parent].total_child_num;
                { descendants }.find(is_match)
            }
            None => self.top_frames().find(is_match),
        }
    }

    /// `meshes`の範囲のメッシュの、トライアングルリスト。
    fn triangle_lists_of(&self, meshes: Range<usize>) -> impl Iterator<Item = &TriangleList> {
        self.meshes[meshes]
            .iter()
            .flat_map(|mesh| &self.triangle_lists[mesh.triangle_lists.clone()])
    }

    fn vertex_num(&self, meshes: Range<usize>) -> usize {
        self.triangle_lists_of(meshes)
            .map(|list| list.mesh_vertices.len())
            .sum()
    }

    fn triangle_num(&self, meshes: Range<usize>) -> usize {
        self.triangle_lists_of(meshes)
            .map(|list| list.indices.len() / 3)
            .sum()
    }

    fn bounds(&self, meshes: Range<usize>) -> Option<(Vector, Vector)> {
        self.triangle_lists_of(meshes)
            .flat_map(|list| {
                let mesh = &self.meshes[list.mesh];
                let positions = &self.frames[mesh.frame].positions;
                (list.mesh_vertices.iter()).map(|&vertex| {
                    let vertex = &mesh.vertices[vertex as usize];
                    positions[vertex.position as usize].position
                })
            })
            .map(|position| (position, position))
            .reduce(|(min, max), (position, _)| {
                (
                    map_components(min, position, f32::min),
                    map_components(max, position, f32::max),
                )
            })
    }

    /// `frame`番目のフレームのメッシュを描くときの、頂点の数を返します。
    ///
    /// 複数のトライアングルリストが使う頂点は、それぞれで数えます。
    ///
    /// # Panics
    ///
    /// `frame`番目のフレームがないとき。
    pub fn frame_vertex_num(&self, frame: usize) -> usize {
        self.vertex_num(self.frames[frame].meshes.clone())
    }

    /// `mesh`番目のメッシュだけの、[`Self::frame_vertex_num`]と同じ数を返します。
    ///
    /// # Panics
    ///
    /// `mesh`番目のメッシュがないとき。
    pub fn mesh_vertex_num(&self, mesh: usize) -> usize {
        self.vertex_num(mesh..mesh + 1)
    }

    /// `frame`番目のフレームのメッシュの、三角形の数を返します。
    ///
    /// # Panics
    ///
    /// `frame`番目のフレームがないとき。
    pub fn frame_triangle_num(&self, frame: usize) -> usize {
        self.triangle_num(self.frames[frame].meshes.clone())
    }

    /// `mesh`番目のメッシュの、三角形の数を返します。
    ///
    /// # Panics
    ///
    /// `mesh`番目のメッシュがないとき。
    pub fn mesh_triangle_num(&self, mesh: usize) -> usize {
        self.triangle_num(mesh..mesh + 1)
    }

    /// `frame`番目のフレームのメッシュの頂点の、フレームの座標での各成分の最小値と最大値を、順に返します。
    ///
    /// 頂点がなければ`None`を返します。どの面も使わない頂点は含みません。
    ///
    /// # Panics
    ///
    /// `frame`番目のフレームがないとき。
    pub fn frame_bounds(&self, frame: usize) -> Option<(Vector, Vector)> {
        self.bounds(self.frames[frame].meshes.clone())
    }

    /// `mesh`番目のメッシュだけの、[`Self::frame_bounds`]と同じ値を返します。
    ///
    /// # Panics
    ///
    /// `mesh`番目のメッシュがないとき。
    pub fn mesh_bounds(&self, mesh: usize) -> Option<(Vector, Vector)> {
        self.bounds(mesh..mesh + 1)
    }

    /// `frame`番目のフレームを、初期状態で表示するかを設定します。
    ///
    /// # Panics
    ///
    /// `frame`番目のフレームがないとき。
    pub fn set_frame_visible(&mut self, frame: usize, visible: bool) {
        self.frames[frame].visible = visible;
    }

    /// `mesh`番目のメッシュを、初期状態で表示するかを設定します。
    ///
    /// # Panics
    ///
    /// `mesh`番目のメッシュがないとき。
    pub fn set_mesh_visible(&mut self, mesh: usize, visible: bool) {
        self.meshes[mesh].visible = visible;
    }

    /// `mesh`番目のメッシュの、描かない面の向きを設定します。
    ///
    /// # Panics
    ///
    /// `mesh`番目のメッシュがないとき。
    pub fn set_mesh_back_culling(&mut self, mesh: usize, back_culling: MeshCulling) {
        self.meshes[mesh].back_culling = back_culling;
    }

    /// `mesh`番目のメッシュで、材質の代わりに頂点のディフューズカラーを使うかを設定します。
    ///
    /// # Panics
    ///
    /// `mesh`番目のメッシュがないとき。
    pub fn set_mesh_use_vertex_diffuse_color(&mut self, mesh: usize, use_vertex_color: bool) {
        self.meshes[mesh].use_vertex_diffuse_color = use_vertex_color;
    }

    /// `mesh`番目のメッシュで、材質の代わりに頂点のスペキュラカラーを使うかを設定します。
    ///
    /// # Panics
    ///
    /// `mesh`番目のメッシュがないとき。
    pub fn set_mesh_use_vertex_specular_color(&mut self, mesh: usize, use_vertex_color: bool) {
        self.meshes[mesh].use_vertex_specular_color = use_vertex_color;
    }
}

/// 成分ごとに`f`を使う。
fn map_components(a: Vector, b: Vector, f: fn(f32, f32) -> f32) -> Vector {
    Vector::new(f(a.x, b.x), f(a.y, b.y), f(a.z, b.z))
}
