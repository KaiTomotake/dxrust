//! フレームの検索と、フレームが持つメッシュの情報。

use dxrust_core::math::Vector;

use super::{ModelData, TriangleList};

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

    /// `frame`番目のフレームのメッシュの、トライアングルリスト。
    fn frame_triangle_lists(&self, frame: usize) -> impl Iterator<Item = &TriangleList> {
        self.meshes[self.frames[frame].meshes.clone()]
            .iter()
            .flat_map(|mesh| &self.triangle_lists[mesh.triangle_lists.clone()])
    }

    /// `frame`番目のフレームのメッシュを描くときの、頂点の数を返します。
    ///
    /// 複数のトライアングルリストが使う頂点は、それぞれで数えます。
    ///
    /// # Panics
    ///
    /// `frame`番目のフレームがないとき。
    pub fn frame_vertex_num(&self, frame: usize) -> usize {
        self.frame_triangle_lists(frame)
            .map(|list| list.mesh_vertices.len())
            .sum()
    }

    /// `frame`番目のフレームのメッシュの、三角形の数を返します。
    ///
    /// # Panics
    ///
    /// `frame`番目のフレームがないとき。
    pub fn frame_triangle_num(&self, frame: usize) -> usize {
        self.frame_triangle_lists(frame)
            .map(|list| list.indices.len() / 3)
            .sum()
    }

    /// `frame`番目のフレームのメッシュの頂点の、フレームの座標での各成分の最小値と最大値を、順に返します。
    ///
    /// 頂点がなければ`None`を返します。どの面も使わない頂点は含みません。
    ///
    /// # Panics
    ///
    /// `frame`番目のフレームがないとき。
    pub fn frame_bounds(&self, frame: usize) -> Option<(Vector, Vector)> {
        let positions = &self.frames[frame].positions;
        self.frame_triangle_lists(frame)
            .flat_map(|list| {
                let vertices = &self.meshes[list.mesh].vertices;
                (list.mesh_vertices.iter()).map(|&vertex| &vertices[vertex as usize])
            })
            .map(|vertex| positions[vertex.position as usize].position)
            .map(|position| (position, position))
            .reduce(|(min, max), (position, _)| {
                (
                    map_components(min, position, f32::min),
                    map_components(max, position, f32::max),
                )
            })
    }

    /// `frame`番目のフレームを、初期状態で表示するかを設定します。
    ///
    /// # Panics
    ///
    /// `frame`番目のフレームがないとき。
    pub fn set_frame_visible(&mut self, frame: usize, visible: bool) {
        self.frames[frame].visible = visible;
    }
}

/// 成分ごとに`f`を使う。
fn map_components(a: Vector, b: Vector, f: fn(f32, f32) -> f32) -> Vector {
    Vector::new(f(a.x, b.x), f(a.y, b.y), f(a.z, b.z))
}
