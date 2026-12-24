//! 3Dの図形の頂点の計算。
//!
//! 立方体のほかは、軸を通る断面の線を、軸の周りに回して作る。

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use dxrust_core::{Error as CoreError, math::VectorD};

/// 図形の頂点と、使う順序。
///
/// 塗りつぶすなら三角形ごとに3つずつ、線で描くなら線分ごとに2つずつ、頂点の番号を並べる。
/// 左手座標系で外側から見ると、三角形の頂点は時計回りに並ぶ。
#[derive(Debug, Default)]
pub(super) struct Mesh {
    pub(super) positions: Vec<VectorD>,
    pub(super) indices: Vec<usize>,
}

/// 軸の向きと、軸に垂直な2つの向き。`u × axis = v`になる。
#[derive(Debug, Clone, Copy)]
struct Frame {
    origin: VectorD,
    axis: VectorD,
    u: VectorD,
    v: VectorD,
}

/// 断面の線の点。
#[derive(Debug, Clone, Copy)]
struct Section {
    /// 軸の向きの位置。
    height: f64,
    /// 軸からの距離。
    radius: f64,
}

const fn section(height: f64, radius: f64) -> Section {
    Section { height, radius }
}

/// `div_num`のときに、軸の周りに置く頂点の数。原典と同じ。
fn around(div_num: u8) -> usize {
    usize::from(div_num) + 4
}

/// 断面の線の点から作る頂点。
#[derive(Debug, Clone, Copy)]
enum Ring {
    /// 軸の上の1点。
    Pole(usize),
    /// 最初の頂点の番号。`num`個の頂点が、軸の周りに並ぶ。
    Circle { start: usize, num: usize },
}

impl Ring {
    /// 軸の周りの`i`番目の頂点の番号。
    fn index(self, i: usize) -> usize {
        match self {
            Self::Pole(index) => index,
            Self::Circle { start, num } => start + i % num,
        }
    }
}

impl Mesh {
    /// `pos1`と`pos2`を向かい合う頂点とする、辺が軸に平行な直方体。
    pub(super) fn cube(pos1: VectorD, pos2: VectorD, fill: bool) -> Self {
        let low = VectorD::new(pos1.x.min(pos2.x), pos1.y.min(pos2.y), pos1.z.min(pos2.z));
        let high = VectorD::new(pos1.x.max(pos2.x), pos1.y.max(pos2.y), pos1.z.max(pos2.z));
        // 番号の1の位の2進数でX、2の位でY、4の位でZを選ぶ。
        let positions = (0..8)
            .map(|i| {
                let select = |bit, low, high| if i & bit == 0 { low } else { high };
                VectorD::new(
                    select(1, low.x, high.x),
                    select(2, low.y, high.y),
                    select(4, low.z, high.z),
                )
            })
            .collect();
        let indices = if fill {
            // 面ごとに、外側から見た左上、右上、左下、右下。
            [
                [2, 3, 0, 1],
                [7, 6, 5, 4],
                [6, 2, 4, 0],
                [3, 7, 1, 5],
                [6, 7, 2, 3],
                [0, 1, 4, 5],
            ]
            .into_iter()
            .flat_map(|[a, b, c, d]| [a, b, c, d, c, b])
            .collect()
        } else {
            [1, 2, 4]
                .into_iter()
                .flat_map(|bit| {
                    (0..8)
                        .filter(move |i| i & bit == 0)
                        .map(move |i| [i, i | bit])
                })
                .flatten()
                .collect()
        };
        Self { positions, indices }
    }

    /// 球。上下の頂点の間に、`div_num + 1`個の輪を置く。
    pub(super) fn sphere(center: VectorD, radius: f64, div_num: u8, fill: bool) -> Self {
        let frame = Frame {
            origin: center,
            ..UPRIGHT
        };
        let ring_num = usize::from(div_num) + 1;
        let sections: Vec<_> = (0..=ring_num + 1)
            .map(|i| match i {
                0 => section(radius, 0.0),
                i if i == ring_num + 1 => section(-radius, 0.0),
                i => {
                    let (sin, cos) = (FRAC_PI_2 - PI / (ring_num + 1) as f64 * i as f64).sin_cos();
                    section(sin * radius, cos * radius)
                }
            })
            .collect();
        Self::lathe(frame, &sections, false, around(div_num), fill)
    }

    /// 両端を半球にした円柱。`pos1`と`pos2`は、半球の中心。
    pub(super) fn capsule(
        pos1: VectorD,
        pos2: VectorD,
        radius: f64,
        div_num: u8,
        fill: bool,
    ) -> Result<Self, CoreError> {
        // 長さが0なら、球になる。
        let (frame, length) = match Frame::between("pos1, pos2", pos1, pos2)? {
            // 頂点の位置が原典と同じになるように、軸の周りに90度回す。
            Some((frame, length)) => (
                Frame {
                    u: -frame.v,
                    v: frame.u,
                    ..frame
                },
                length,
            ),
            None => (
                Frame {
                    origin: pos1,
                    ..UPRIGHT
                },
                0.0,
            ),
        };
        let ring_num = usize::from(div_num) + 2;
        let half: Vec<_> = (1..=ring_num)
            .map(|i| {
                if i == ring_num {
                    return (0.0, radius);
                }
                let (sin, cos) = (FRAC_PI_2 - FRAC_PI_2 / ring_num as f64 * i as f64).sin_cos();
                (sin * radius, cos * radius)
            })
            .collect();
        let sections: Vec<_> = [section(length + radius, 0.0)]
            .into_iter()
            .chain(
                half.iter()
                    .map(|&(height, radius)| section(length + height, radius)),
            )
            .chain(
                half.iter()
                    .rev()
                    .map(|&(height, radius)| section(-height, radius)),
            )
            .chain([section(-radius, 0.0)])
            .collect();
        Ok(Self::lathe(frame, &sections, false, around(div_num), fill))
    }

    /// 円柱。`pos1`と`pos2`は、両端の円の中心。長さが0なら、何も描かない。
    pub(super) fn cylinder(
        pos1: VectorD,
        pos2: VectorD,
        radius: f64,
        div_num: u8,
        fill: bool,
    ) -> Result<Self, CoreError> {
        Self::between("pos1, pos2", pos1, pos2, div_num, fill, false, |length| {
            let side = [section(length, radius), section(0.0, radius)];
            if fill {
                vec![section(length, 0.0), side[0], side[1], section(0.0, 0.0)]
            } else {
                side.to_vec()
            }
        })
    }

    /// 厚みのある管。`inner`と`outer`は、内側と外側の半径。長さが0なら、何も描かない。
    pub(super) fn tube(
        pos1: VectorD,
        pos2: VectorD,
        (inner, outer): (f64, f64),
        div_num: u8,
        fill: bool,
    ) -> Result<Self, CoreError> {
        Self::between("pos1, pos2", pos1, pos2, div_num, fill, true, |length| {
            vec![
                section(length, outer),
                section(0.0, outer),
                section(0.0, inner),
                section(length, inner),
            ]
        })
    }

    /// 円錐。長さが0なら、何も描かない。
    pub(super) fn cone(
        top: VectorD,
        bottom: VectorD,
        radius: f64,
        div_num: u8,
        fill: bool,
    ) -> Result<Self, CoreError> {
        Self::between("top, bottom", top, bottom, div_num, fill, false, |length| {
            let mut sections = vec![section(length, 0.0), section(0.0, radius)];
            if fill {
                sections.push(section(0.0, 0.0));
            }
            sections
        })
    }

    /// `pos2`から`pos1`への軸の周りに、`sections`が返す断面の線を回した図形。
    fn between(
        name: &'static str,
        pos1: VectorD,
        pos2: VectorD,
        div_num: u8,
        fill: bool,
        closed: bool,
        sections: impl FnOnce(f64) -> Vec<Section>,
    ) -> Result<Self, CoreError> {
        let Some((frame, length)) = Frame::between(name, pos2, pos1)? else {
            return Ok(Self::default());
        };
        Ok(Self::lathe(
            frame,
            &sections(length),
            closed,
            around(div_num),
            fill,
        ))
    }

    /// 断面の線を軸の周りに回して、図形を作る。
    ///
    /// `sections`は、軸の向きを上にしたとき、図形の内側が進む向きの右側になるように並べる。
    /// `closed`なら、最後の点と最初の点も結ぶ。`num`は、軸の周りに置く頂点の数。
    fn lathe(frame: Frame, sections: &[Section], closed: bool, num: usize, fill: bool) -> Self {
        let mut mesh = Self::default();
        let rings: Vec<_> = sections
            .iter()
            .map(|&section| mesh.add_ring(&frame, section, num))
            .collect();
        let next = rings.iter().skip(1).chain(closed.then_some(&rings[0]));
        for (&upper, &lower) in rings.iter().zip(next) {
            for i in 0..num {
                let [a, b, c, d] = [
                    upper.index(i),
                    upper.index(i + 1),
                    lower.index(i),
                    lower.index(i + 1),
                ];
                if !fill {
                    // 軸の上の線は、1回だけ描く。
                    if i == 0 || a != b || c != d {
                        mesh.indices.extend([a, c]);
                    }
                    continue;
                }
                // 頂点が軸の上で重なる三角形は、面積がない。
                if a != b {
                    mesh.indices.extend([a, b, c]);
                }
                if c != d {
                    mesh.indices.extend([d, c, b]);
                }
            }
        }
        if !fill {
            for ring in rings {
                if let Ring::Circle { .. } = ring {
                    mesh.indices
                        .extend((0..num).flat_map(|i| [ring.index(i), ring.index(i + 1)]));
                }
            }
        }
        mesh
    }

    fn add_ring(&mut self, frame: &Frame, section: Section, num: usize) -> Ring {
        let Section { height, radius } = section;
        let center = frame.origin + frame.axis * height;
        let start = self.positions.len();
        if radius == 0.0 {
            self.positions.push(center);
            return Ring::Pole(start);
        }
        self.positions.extend((0..num).map(|i| {
            let (sin, cos) = (TAU / num as f64 * i as f64).sin_cos();
            center + (frame.u * cos + frame.v * sin) * radius
        }));
        Ring::Circle { start, num }
    }
}

/// Y軸を軸とする`Frame`。
const UPRIGHT: Frame = Frame {
    origin: VectorD::new(0.0, 0.0, 0.0),
    axis: VectorD::new(0.0, 1.0, 0.0),
    u: VectorD::new(1.0, 0.0, 0.0),
    v: VectorD::new(0.0, 0.0, 1.0),
};

impl Frame {
    /// `start`から`end`への向きを軸とするものと、長さ。長さが0なら`None`。`name`は、2点の引数の名前。
    fn between(
        name: &'static str,
        start: VectorD,
        end: VectorD,
    ) -> Result<Option<(Self, f64)>, CoreError> {
        let difference = end - start;
        let length = difference.size();
        if !length.is_finite() {
            return Err(CoreError::invalid_argument(
                name,
                "2点の間の長さが、有限の値になるようにしてください",
            ));
        }
        let Some(axis) = difference.normalize() else {
            return Ok(None);
        };
        // 軸がX軸と平行に近ければ、代わりにZ軸を使う。
        let x_axis = VectorD::new(1.0, 0.0, 0.0).cross(axis);
        let side = if x_axis.square_size() < 1e-9 {
            VectorD::new(0.0, 0.0, 1.0).cross(axis)
        } else {
            x_axis
        };
        // 軸はどちらかの向きと平行ではないので、必ず正規化できる。
        let Some(u) = side.normalize() else {
            return Ok(None);
        };
        Ok(Some((
            Self {
                origin: start,
                axis,
                u,
                v: u.cross(axis),
            },
            length,
        )))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const POS1: VectorD = VectorD::new(3.0, -2.0, 5.0);
    const POS2: VectorD = VectorD::new(-1.0, 4.0, 2.0);

    /// 図形の内側と外側を分ける式。内側で負になる。
    type Distance = Box<dyn Fn(VectorD) -> f64>;

    /// `POS1`を0、`POS2`を長さとする軸の位置と、軸からの距離。
    fn along_axis(position: VectorD) -> (f64, f64, f64) {
        let axis = POS2 - POS1;
        let length = axis.size();
        let height = (position - POS1).dot(axis) / length;
        (
            height,
            (position - POS1 - axis * (height / length)).size(),
            length,
        )
    }

    fn solids(div_num: u8, fill: bool) -> Vec<(&'static str, Mesh, Distance)> {
        vec![
            (
                "cube",
                Mesh::cube(POS1, POS2, fill),
                Box::new(|position| {
                    let center = (POS1 + POS2) * 0.5;
                    let half = (POS1 - POS2) * 0.5;
                    let (position, half) = (position - center, half);
                    (position.x.abs() - half.x.abs())
                        .max(position.y.abs() - half.y.abs())
                        .max(position.z.abs() - half.z.abs())
                }),
            ),
            (
                "sphere",
                Mesh::sphere(POS1, 2.0, div_num, fill),
                Box::new(|position| (position - POS1).size() - 2.0),
            ),
            (
                "capsule",
                Mesh::capsule(POS1, POS2, 2.0, div_num, fill).unwrap(),
                Box::new(|position| {
                    let (height, radius, length) = along_axis(position);
                    let height = height - height.clamp(0.0, length);
                    height.hypot(radius) - 2.0
                }),
            ),
            (
                "cylinder",
                Mesh::cylinder(POS1, POS2, 2.0, div_num, fill).unwrap(),
                Box::new(|position| {
                    let (height, radius, length) = along_axis(position);
                    (radius - 2.0).max(-height).max(height - length)
                }),
            ),
            (
                "tube",
                Mesh::tube(POS1, POS2, (0.5, 2.0), div_num, fill).unwrap(),
                Box::new(|position| {
                    let (height, radius, length) = along_axis(position);
                    (radius - 2.0)
                        .max(0.5 - radius)
                        .max(-height)
                        .max(height - length)
                }),
            ),
            (
                "cone",
                Mesh::cone(POS1, POS2, 2.0, div_num, fill).unwrap(),
                Box::new(|position| {
                    let (height, radius, length) = along_axis(position);
                    (radius - 2.0 * height / length)
                        .max(-height)
                        .max(height - length)
                }),
            ),
        ]
    }

    #[test]
    fn 頂点は図形の表面にある() {
        for div_num in [0, 1, 7] {
            for fill in [false, true] {
                for (name, mesh, distance) in solids(div_num, fill) {
                    for &position in &mesh.positions {
                        let distance = distance(position);
                        // 塗りつぶすときの、円の中心も表面にある。
                        assert!(
                            distance.abs() < 1e-9,
                            "{name} {fill} {position:?} {distance}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn 頂点の数は原典と同じ数の分割から決まる() {
        // 名前、線の数、三角形の数。原典の索引の数から計算した。
        let expected = |div_num: usize| {
            let (around, rings) = (div_num + 4, div_num + 1);
            let half = div_num + 2;
            [
                ("cube", 12, 12),
                (
                    "sphere",
                    around * (rings + 1) + around * rings,
                    around * rings * 2,
                ),
                (
                    "capsule",
                    around * (half * 2 + 1) + around * half * 2,
                    around * half * 4,
                ),
                // 原典は、端の円を`around - 2`個の三角形で塗る。中心から分けるため、`around`個になる。
                ("cylinder", around * 3, around * 4),
                ("tube", around * 8, around * 8),
                ("cone", around * 2, around * 2),
            ]
        };
        for div_num in [0_u8, 1, 7, u8::MAX] {
            let lines = solids(div_num, false);
            let triangles = solids(div_num, true);
            for ((expected, lines), triangles) in expected(div_num.into())
                .into_iter()
                .zip(lines)
                .zip(triangles)
            {
                assert_eq!((lines.0, triangles.0), (expected.0, expected.0));
                assert_eq!(lines.1.indices.len(), expected.1 * 2, "{}", expected.0);
                assert_eq!(triangles.1.indices.len(), expected.2 * 3, "{}", expected.0);
            }
        }
    }

    #[test]
    fn 塗りつぶす面は隙間なく閉じて外側を向く() {
        for div_num in [0, 5] {
            for (name, mesh, distance) in solids(div_num, true) {
                // 閉じた面では、どの辺も、逆向きに1回ずつ使われる。
                let mut edges = HashMap::new();
                for triangle in mesh.indices.chunks(3) {
                    let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
                    for edge in [(a, b), (b, c), (c, a)] {
                        *edges.entry(edge).or_insert(0) += 1;
                    }
                    let [a, b, c] = [a, b, c].map(|i| mesh.positions[i]);
                    let normal = (b - a).cross(c - a).normalize().unwrap();
                    let center = (a + b + c) * (1.0 / 3.0);
                    assert!(
                        distance(center + normal * 0.01) > distance(center - normal * 0.01),
                        "{name} {center:?} {normal:?}"
                    );
                }
                for (&(a, b), &count) in &edges {
                    assert_eq!((count, edges.get(&(b, a))), (1, Some(&1)), "{name} {a}-{b}");
                }
            }
        }
    }

    #[test]
    fn 線は重複せず頂点をすべて使う() {
        for (name, mesh, _) in solids(3, false) {
            let mut edges = HashMap::new();
            let mut used = vec![false; mesh.positions.len()];
            for line in mesh.indices.chunks(2) {
                let [a, b] = [line[0], line[1]];
                assert_ne!(a, b, "{name}");
                *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
                used[a] = true;
                used[b] = true;
            }
            assert!(edges.values().all(|&count| count == 1), "{name}");
            assert!(used.into_iter().all(|used| used), "{name}");
        }
    }

    fn assert_near(actual: VectorD, expected: VectorD) {
        assert!(
            (actual - expected).size() < 1e-12,
            "{actual:?} {expected:?}"
        );
    }

    #[test]
    fn 輪の最初の頂点と並ぶ向きは原典と同じ() {
        let v = VectorD::new;
        let half = 0.5_f64.sqrt();
        // 球は、上から順に、X軸からZ軸へ回る。`DivNum`が0なら、赤道の1つの輪になる。
        let sphere = Mesh::sphere(v(1.0, 2.0, 3.0), 2.0, 0, true);
        for (actual, expected) in sphere.positions.iter().zip([
            v(1.0, 4.0, 3.0),
            v(3.0, 2.0, 3.0),
            v(1.0, 2.0, 5.0),
            v(-1.0, 2.0, 3.0),
            v(1.0, 2.0, 1.0),
            v(1.0, 0.0, 3.0),
        ]) {
            assert_near(*actual, expected);
        }
        // カプセルは、`pos2`の側から始まる。軸がY軸なら、X軸からZ軸へ回る。`DivNum`が0なら、半球ごとに2つの輪になる。
        let capsule = Mesh::capsule(v(0.0, 0.0, 0.0), v(0.0, 3.0, 0.0), 1.0, 0, false).unwrap();
        assert_near(capsule.positions[0], v(0.0, 4.0, 0.0));
        for (index, height, radius) in [
            (1, 3.0 + half, half),
            (5, 3.0, 1.0),
            (9, 0.0, 1.0),
            (13, -half, half),
        ] {
            assert_near(capsule.positions[index], v(radius, height, 0.0));
            assert_near(capsule.positions[index + 1], v(0.0, height, radius));
        }
        assert_near(capsule.positions[17], v(0.0, -1.0, 0.0));
        // 円柱は、`pos1`の側から始まり、`(1, 0, 0) × (pos1 - pos2)`の向きが最初になる。
        let cylinder = Mesh::cylinder(v(0.0, 0.0, 5.0), v(0.0, 0.0, 0.0), 1.0, 0, false).unwrap();
        assert_near(cylinder.positions[0], v(0.0, -1.0, 5.0));
        assert_near(cylinder.positions[1], v(-1.0, 0.0, 5.0));
        assert_near(cylinder.positions[4], v(0.0, -1.0, 0.0));
        // 軸がX軸と平行なら、`(0, 0, 1) × (pos1 - pos2)`の向きが最初になる。
        let cylinder = Mesh::cylinder(v(5.0, 0.0, 0.0), v(0.0, 0.0, 0.0), 1.0, 0, false).unwrap();
        assert_near(cylinder.positions[0], v(5.0, 1.0, 0.0));
    }

    #[test]
    fn 長さが0の軸ではカプセルは球になりほかは描かない() {
        let capsule = Mesh::capsule(POS1, POS1, 2.0, 3, true).unwrap();
        assert!(
            capsule
                .positions
                .iter()
                .all(|&position| ((position - POS1).size() - 2.0).abs() < 1e-12)
        );
        for mesh in [
            Mesh::cylinder(POS1, POS1, 2.0, 3, true),
            Mesh::tube(POS1, POS1, (1.0, 2.0), 3, true),
            Mesh::cone(POS1, POS1, 2.0, 3, true),
        ] {
            assert!(mesh.unwrap().indices.is_empty());
        }
    }

    #[test]
    fn 長さが表せない軸はエラーになる() {
        let far = VectorD::new(1e308, 1e308, 1e308);
        for (mesh, expected) in [
            (Mesh::capsule(far, -far, 1.0, 0, true), "pos1, pos2"),
            (Mesh::cylinder(far, -far, 1.0, 0, true), "pos1, pos2"),
            (Mesh::tube(far, -far, (1.0, 2.0), 0, true), "pos1, pos2"),
            (Mesh::cone(far, -far, 1.0, 0, true), "top, bottom"),
        ] {
            assert!(
                matches!(mesh, Err(CoreError::InvalidArgument { name, .. }) if name == expected)
            );
        }
    }

    #[test]
    fn 内側の半径が0の管は軸の線を1回だけ描く() {
        let mesh = Mesh::tube(POS1, POS2, (0.0, 2.0), 3, false).unwrap();
        let on_axis = |index: usize| mesh.positions[index] == POS1 || mesh.positions[index] == POS2;
        let lines = mesh
            .indices
            .chunks(2)
            .filter(|line| on_axis(line[0]) && on_axis(line[1]));
        assert_eq!(lines.count(), 1);
        // 外側の側面の線、両端の半径の線、外側の2つの輪が、7本ずつ。
        assert_eq!(mesh.indices.len(), (1 + 7 * 5) * 2);
    }
}
