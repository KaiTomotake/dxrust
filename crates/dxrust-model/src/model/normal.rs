use std::collections::HashMap;

use dxrust_core::math::{Vector, VectorD};

use super::{Frame, Mesh};

/// 三角形の法線を求める。面積が0なら`None`を返す。
fn face_normal(positions: [Vector; 3]) -> Option<VectorD> {
    let [a, b, c] = positions.map(VectorD::from);
    (b - a).cross(c - a).normalize()
}

/// 面の頂点の位置を得る。
fn corner_positions(positions: &[Vector], face: &[u32; 3]) -> [Vector; 3] {
    face.map(|position| positions[position as usize])
}

fn normalize_or_zero(vector: VectorD) -> Vector {
    vector.normalize().unwrap_or_default().to_f32()
}

/// 法線の番号ごとに、その番号を使う面の法線を平均して、法線を作る。
///
/// 法線が記録されていないMV1に使う。滑らかにする範囲は、法線の番号の付け方で決まる。
pub(crate) fn make_simple_normals(frame: &mut Frame, meshes: &[Mesh]) {
    let mut sums = vec![VectorD::default(); frame.normals.len()];
    let meshes = &meshes[frame.meshes.clone()];
    for mesh in meshes {
        for face in &mesh.faces {
            let corners = face.vertices.map(|vertex| mesh.vertices[vertex as usize]);
            let positions =
                corners.map(|corner| frame.positions[corner.position as usize].position);
            if let Some(normal) = face_normal(positions) {
                for corner in corners {
                    sums[corner.normal as usize] += normal;
                }
            }
        }
    }
    for (normal, sum) in frame.normals.iter_mut().zip(sums) {
        normal.normal = normalize_or_zero(sum);
    }
    make_tangents(frame, meshes);
}

/// テクスチャ座標の向きから、接線と従法線を作る。`meshes`は、このフレームのメッシュ。
pub(crate) fn make_tangents(frame: &mut Frame, meshes: &[Mesh]) {
    let mut sums = vec![[VectorD::default(); 2]; frame.normals.len()];
    for mesh in meshes.iter().filter(|mesh| mesh.uv_set_num > 0) {
        for face in &mesh.faces {
            let corners = face.vertices.map(|vertex| mesh.vertices[vertex as usize]);
            let positions =
                corners.map(|corner| frame.positions[corner.position as usize].position);
            let uvs = face
                .vertices
                .map(|vertex| mesh.vertex_uvs(vertex as usize)[0]);
            let Some([tangent, binormal]) = face_tangents(positions, uvs) else {
                continue;
            };
            for corner in corners {
                let sum = &mut sums[corner.normal as usize];
                sum[0] += tangent;
                sum[1] += binormal;
            }
        }
    }
    for (normal, sum) in frame.normals.iter_mut().zip(sums) {
        [normal.tangent, normal.binormal] = orthonormal_tangents(sum, normal.normal);
    }
    frame.has_tangent_binormal = true;
}

/// 三角形の、テクスチャの座標のUとVが増える向きを返します。長さは、座標が1だけ増える間に進む距離です。
///
/// `uvs`は、頂点ごとのテクスチャの座標です。テクスチャの座標の面積が0なら、向きが決まらないので`None`を返します。
/// 有限でない値があるときも`None`です。
pub fn face_tangents(positions: [Vector; 3], uvs: [[f32; 2]; 3]) -> Option<[VectorD; 2]> {
    let [a, b, c] = positions.map(VectorD::from);
    let [uv_a, uv_b, uv_c] = uvs.map(|uv| uv.map(f64::from));
    let [u1, v1] = [uv_b[0] - uv_a[0], uv_b[1] - uv_a[1]];
    let [u2, v2] = [uv_c[0] - uv_a[0], uv_c[1] - uv_a[1]];
    let area = u1 * v2 - v1 * u2;
    if area == 0.0 {
        return None;
    }
    let tangent = ((b - a) * v2 - (c - a) * v1) * area.recip();
    let binormal = ((c - a) * u1 - (b - a) * u2) * area.recip();
    let is_finite = |VectorD { x, y, z }: VectorD| x.is_finite() && y.is_finite() && z.is_finite();
    (is_finite(tangent) && is_finite(binormal)).then_some([tangent, binormal])
}

/// [`face_tangents`]の結果を足した`sum`から、長さが1で、互いに垂直な、接線と従法線を作ります。
///
/// 向きが決まらなければ、`normal`に垂直な2つの向きを返します。
pub fn orthonormal_tangents([tangent, binormal]: [VectorD; 2], normal: Vector) -> [Vector; 2] {
    let axis = tangent.normalize().and_then(|tangent| {
        let front = tangent.cross(binormal).normalize()?;
        Some([tangent, front.cross(tangent)])
    });
    axis.unwrap_or_else(|| any_tangents(normal.into()))
        .map(VectorD::to_f32)
}

/// 向きが決まらない頂点のために、法線に垂直な2つの軸を選ぶ。
fn any_tangents(normal: VectorD) -> [VectorD; 2] {
    let normal = normal.normalize().unwrap_or(VectorD::new(0.0, 0.0, -1.0));
    // 法線と平行でない軸を選ぶ。
    let axis = if normal.x.abs() < 0.9 {
        VectorD::new(1.0, 0.0, 0.0)
    } else {
        VectorD::new(0.0, 1.0, 0.0)
    };
    let tangent = (axis - normal * normal.dot(axis))
        .normalize()
        .unwrap_or_default();
    [tangent, normal.cross(tangent)]
}

/// 面の角ごとの法線を作る。
///
/// 位置の番号を共有する辺でつながり、面の成す角が`smoothing_angle`以下の面の間を滑らかにする。
/// `faces`は、面の頂点の位置の番号。法線と、面の角ごとの法線の番号を返す。
pub(crate) fn smooth_normals(
    positions: &[Vector],
    faces: &[[u32; 3]],
    smoothing_angle: f32,
) -> (Vec<Vector>, Vec<[u32; 3]>) {
    let min_cos = f64::from(smoothing_angle).cos();
    let face_normals: Vec<_> = faces
        .iter()
        .map(|face| face_normal(corner_positions(positions, face)))
        .collect();

    // 角の番号は、面の番号 * 3 + 面の中での番号。
    let mut groups = Groups::new(faces.len() * 3);
    for edges in shared_edges(faces) {
        connect_faces(&edges, &face_normals, min_cos, &mut groups);
    }

    let mut sums = vec![VectorD::default(); faces.len() * 3];
    // 面積が0の面には向きがない。その角には、同じ位置を使うほかの面の法線を使う。
    let mut position_groups = HashMap::new();
    for (index, (face, normal)) in faces.iter().zip(&face_normals).enumerate() {
        let Some(normal) = normal else { continue };
        for (corner, &position) in face.iter().enumerate() {
            let group = groups.find(index * 3 + corner);
            sums[group] += *normal;
            position_groups.entry(position).or_insert(group);
        }
    }

    let mut normals = Vec::new();
    let mut numbers = HashMap::new();
    let corners = (0..faces.len())
        .map(|index| {
            std::array::from_fn(|corner| {
                let group = match face_normals[index] {
                    Some(_) => Some(groups.find(index * 3 + corner)),
                    None => position_groups.get(&faces[index][corner]).copied(),
                };
                *numbers.entry(group).or_insert_with(|| {
                    normals.push(
                        group.map_or_else(Vector::default, |group| normalize_or_zero(sums[group])),
                    );
                    normals.len() as u32 - 1
                })
            })
        })
        .collect();
    (normals, corners)
}

/// 面の辺。
#[derive(Clone, Copy)]
struct Edge {
    face: usize,
    /// 番号が小さい方の位置にある、面の中での角の番号。
    low: usize,
    /// 番号が大きい方の位置にある、面の中での角の番号。
    high: usize,
}

impl Edge {
    /// 番号が小さい位置から大きい位置へ向かうか。
    fn is_ascending(self) -> bool {
        self.high == (self.low + 1) % 3
    }
}

/// 2つ以上の面が共有する辺を、最初の面の順に返す。
fn shared_edges(faces: &[[u32; 3]]) -> Vec<Vec<Edge>> {
    let mut edges: Vec<([u32; 2], Edge)> = Vec::with_capacity(faces.len() * 3);
    for (face, corners) in faces.iter().enumerate() {
        for start in 0..3 {
            let end = (start + 1) % 3;
            let (low, high) = if corners[start] <= corners[end] {
                (start, end)
            } else {
                (end, start)
            };
            if corners[low] != corners[high] {
                edges.push(([corners[low], corners[high]], Edge { face, low, high }));
            }
        }
    }
    // 安定な並べ替えなので、同じ辺の中では面の順が保たれる。
    edges.sort_by_key(|(key, _)| *key);
    edges
        .chunk_by(|(left, _), (right, _)| left == right)
        .filter(|edges| edges.len() > 1)
        .map(|edges| edges.iter().map(|(_, edge)| *edge).collect())
        .collect()
}

/// 1つの辺を共有する面を比べるときに、1度に調べる面の数。
///
/// 多数の面が1つの辺を共有するデータで、時間がかかりすぎるのを防ぐ。
const MAX_CANDIDATE_NUM: usize = 64;

/// 2つの面の向きがちょうど逆とみなす、角度のコサイン。
const OPPOSITE_COS: f64 = -1.0 + 1e-9;

/// 1つの辺を共有する面のうち、表裏の向きがそろい、角度が範囲内の2つずつをつなぐ。
///
/// 3つ以上の面が共有するときは、向きが最も近い組から順につなぐ。
/// 裏表に重なる、向きがちょうど逆の面は、平均すると法線がなくなるので、つながない。
fn connect_faces(
    edges: &[Edge],
    face_normals: &[Option<VectorD>],
    min_cos: f64,
    groups: &mut Groups,
) {
    let (ascending, descending): (Vec<Edge>, Vec<Edge>) =
        edges.iter().copied().partition(|edge| edge.is_ascending());
    let blocks = ascending
        .chunks(MAX_CANDIDATE_NUM)
        .zip(descending.chunks(MAX_CANDIDATE_NUM));
    for (ascending, descending) in blocks {
        let mut pairs = Vec::new();
        for left in ascending {
            for right in descending {
                let [Some(left_normal), Some(right_normal)] =
                    [left, right].map(|edge| face_normals[edge.face])
                else {
                    continue;
                };
                let cos = left_normal.dot(right_normal);
                // 計算の誤差で、角度がちょうど上限の面を外さないようにする。
                if cos >= min_cos - 1e-6 && cos > OPPOSITE_COS {
                    pairs.push((cos, *left, *right));
                }
            }
        }
        // 同じ近さなら、先に並ぶ面を選ぶ。
        pairs.sort_by(|(left_cos, a, b), (right_cos, c, d)| {
            let faces = |a: &Edge, b: &Edge| [a.face.min(b.face), a.face.max(b.face)];
            right_cos
                .total_cmp(left_cos)
                .then_with(|| faces(a, b).cmp(&faces(c, d)))
        });
        let mut connected = Vec::new();
        for (_, left, right) in pairs {
            if connected.contains(&left.face) || connected.contains(&right.face) {
                continue;
            }
            connected.extend([left.face, right.face]);
            groups.join(left.face * 3 + left.low, right.face * 3 + right.low);
            groups.join(left.face * 3 + left.high, right.face * 3 + right.high);
        }
    }
}

/// つながった要素のまとまり。
struct Groups {
    parents: Vec<usize>,
}

impl Groups {
    fn new(len: usize) -> Self {
        Self {
            parents: (0..len).collect(),
        }
    }

    /// まとまりを代表する要素を返す。
    fn find(&mut self, mut index: usize) -> usize {
        while self.parents[index] != index {
            self.parents[index] = self.parents[self.parents[index]];
            index = self.parents[index];
        }
        index
    }

    fn join(&mut self, left: usize, right: usize) {
        let [left, right] = [self.find(left), self.find(right)];
        self.parents[left.max(right)] = left.min(right);
    }
}
