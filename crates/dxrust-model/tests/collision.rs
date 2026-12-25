//! 三角形との当たり判定の試験です。
//!
//! 結果を、1つずつすべての三角形を判定した結果(総当たり)と照合する。座標などは、手で計算できる配置でも確かめる。

use std::f32::consts::FRAC_1_SQRT_2;

use dxrust_core::{
    geometry::{
        Capsule,
        Segment,
        Sphere,
        Triangle,
        hit_check_capsule_triangle,
        hit_check_line_triangle,
        hit_check_sphere_triangle,
        hit_check_triangle_triangle,
        segment_point_min_length,
    },
    math::{Vector, VectorD},
};
use dxrust_model::*;

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// `(材質の番号, 頂点の座標)`の三角形だけを持つモデル。
fn model(triangles: &[(usize, [Vector; 3])]) -> ModelData {
    let mesh = SourceMesh {
        positions: (triangles.iter().flat_map(|(_, positions)| positions))
            .map(|&position| position.into())
            .collect(),
        normals: vec![f(0.0, 0.0, -1.0)],
        faces: (triangles.iter().enumerate())
            .map(|(index, &(material, _))| SourceFace {
                material,
                corners: (0..3)
                    .map(|corner| SourceCorner {
                        position: index * 3 + corner,
                        ..Default::default()
                    })
                    .collect(),
            })
            .collect(),
        ..Default::default()
    };
    let source = SourceModel {
        frames: vec![
            SourceFrame::default(),
            SourceFrame {
                parent: Some(0),
                meshes: vec![mesh],
                ..Default::default()
            },
        ],
        materials: vec![Material::default(); 3],
        ..Default::default()
    };
    source.build(&LoadModelOptions::default()).unwrap()
}

fn reference(triangles: &[[Vector; 3]]) -> ReferenceMesh {
    let triangles: Vec<_> = triangles.iter().map(|&positions| (0, positions)).collect();
    let mesh = model(&triangles)
        .reference_mesh(ModelPart::All, true, None)
        .unwrap();
    assert_eq!(mesh.polygons().len(), triangles.len());
    mesh
}

fn collision(triangles: &[[Vector; 3]]) -> Collision {
    Collision::new(reference(triangles)).unwrap()
}

/// 決まった順に値を返す乱数。
struct Random(u64);

impl Random {
    /// `min`以上`max`未満の値。
    fn range(&mut self, min: f32, max: f32) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        min + (max - min) * ((self.0 >> 40) as f32 / (1_u64 << 24) as f32)
    }

    fn vector(&mut self, size: f32) -> Vector {
        let mut value = || self.range(-size, size);
        f(value(), value(), value())
    }

    /// 1辺が`area`の2倍の立方体の中にある、大きさが`size`程度の三角形。
    fn triangle(&mut self, area: f32, size: f32) -> [Vector; 3] {
        let center = self.vector(area);
        [(); 3].map(|()| center + self.vector(size))
    }
}

/// 総当たりで当たった三角形の番号。
fn brute_force(mesh: &ReferenceMesh, is_hit: impl Fn(Triangle) -> bool) -> Vec<usize> {
    (mesh.polygons().iter().enumerate())
        .filter(|(_, polygon)| {
            let positions = mesh.polygon_positions(polygon);
            is_hit(Triangle { positions })
        })
        .map(|(index, _)| index)
        .collect()
}

fn indices(hits: &[ModelCollHit]) -> Vec<usize> {
    hits.iter().map(|hit| hit.poly.polygon).collect()
}

/// 当たった座標が、重みの表す三角形の上の点であることを確かめる。
#[track_caller]
fn check_weights(hit: &ModelCollHit, tolerance: f64) {
    let mut position = VectorD::new(0.0, 0.0, 0.0);
    for (corner, weight) in hit.poly.positions.iter().zip(hit.weights) {
        assert!((0.0..=1.0).contains(&weight), "{hit:?}");
        position += VectorD::from(*corner) * f64::from(weight);
    }
    assert!((hit.weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);
    let difference = (position - VectorD::from(hit.position)).size();
    assert!(difference < tolerance, "{difference} {hit:?}");
}

/// いろいろな位置と大きさの図形で、総当たりの結果と照合し、当たった三角形の数の合計を図形ごとに返す。
fn check_all(collision: &Collision, area: f32, offset: Vector, random: &mut Random) -> [usize; 4] {
    let mesh = collision.mesh();
    let tolerance = f64::from(area + offset.size()) * 1e-5;
    let mut counts = [0; 4];
    for round in 0..150 {
        // 長い線分と短い線分、1つの軸に沿った線分を混ぜる。
        let mut direction = random.vector(area * if round % 2 == 0 { 2.0 } else { 0.3 });
        match round % 5 {
            0 => direction = f(direction.x, 0.0, 0.0),
            1 => direction = f(0.0, direction.y, 0.0),
            2 => direction = f(0.0, 0.0, direction.z),
            _ => {}
        }
        // 半分は、どれかの三角形の近くを通す。残りは、全体の外側も含む位置から始める。
        let start = if round % 4 < 2 {
            let polygon = &mesh.polygons()[round * 7 % mesh.polygons().len()];
            let [a, b, c] = mesh.polygon_positions(polygon);
            a * 0.5 + b * 0.25 + c * 0.25 - direction * random.range(0.0, 1.2)
        } else {
            random.vector(area * 1.2) + offset
        };
        let line = Segment::new(start, start + direction);
        let radius = random.range(0.0, area * if round % 3 == 0 { 0.5 } else { 0.1 });

        let hits = collision.check_line(line);
        let hit_position = |triangle| hit_check_line_triangle(line, triangle);
        let expected = brute_force(mesh, |triangle| hit_position(triangle).is_some());
        assert_eq!(indices(&hits), expected, "{line:?}");
        counts[0] += hits.len();
        let distance = |position: Vector| (position - line.start).size();
        for hit in &hits {
            let position = hit_position(Triangle {
                positions: hit.poly.positions,
            });
            let difference = (hit.position - position.unwrap()).size();
            assert!(f64::from(difference) < tolerance);
            check_weights(hit, tolerance);
        }
        let nearest = collision.check_line_nearest(line);
        assert_eq!(nearest.is_some(), !hits.is_empty());
        if let Some(nearest) = nearest {
            assert!(hits.contains(&nearest));
            for hit in &hits {
                let difference = distance(nearest.position) - distance(hit.position);
                assert!(f64::from(difference) <= tolerance);
            }
        }

        let sphere = Sphere::new(start, radius);
        let hits = collision.check_sphere(sphere);
        let expected = brute_force(mesh, |triangle| hit_check_sphere_triangle(sphere, triangle));
        assert_eq!(indices(&hits), expected, "{sphere:?}");
        counts[1] += hits.len();
        for hit in &hits {
            check_weights(hit, tolerance);
            assert!(f64::from((hit.position - start).size()) <= f64::from(radius) + tolerance);
        }

        let capsule = Capsule {
            segment: line,
            radius,
        };
        let hits = collision.check_capsule(capsule);
        let expected = brute_force(mesh, |triangle| {
            hit_check_capsule_triangle(capsule, triangle)
        });
        assert_eq!(indices(&hits), expected, "{capsule:?}");
        counts[2] += hits.len();
        for hit in &hits {
            check_weights(hit, tolerance);
            let distance = segment_point_min_length(line, hit.position);
            assert!(f64::from(distance) <= f64::from(radius) + tolerance);
        }

        let triangle = Triangle {
            positions: [line.start, line.end, line.start + random.vector(area)],
        };
        let polys = collision.check_triangle(triangle);
        let actual: Vec<_> = polys.iter().map(|poly| poly.polygon).collect();
        let expected = brute_force(mesh, |other| hit_check_triangle_triangle(triangle, other));
        assert_eq!(actual, expected, "{triangle:?}");
        counts[3] += polys.len();
    }
    counts
}

#[test]
fn すべての図形で総当たりと同じ結果になる() {
    let mut random = Random(0x1234_5678_9abc_def1);
    // 三角形の数は、木の末端1つに入る数と、分かれる数の境界を含める。
    for (num, area, size, offset) in [
        (1, 1.0, 1.0, f(0.0, 0.0, 0.0)),
        (4, 1.0, 1.0, f(0.0, 0.0, 0.0)),
        (5, 1.0, 1.0, f(0.0, 0.0, 0.0)),
        (9, 100.0, 80.0, f(0.0, 0.0, 0.0)),
        (300, 10.0, 2.0, f(0.0, 0.0, 0.0)),
        (300, 1000.0, 200.0, f(-3000.0, 5000.0, 1000.0)),
        (1000, 0.01, 0.001, f(0.0, 0.0, 0.0)),
    ] {
        let triangles: Vec<_> = (0..num)
            .map(|_| {
                random
                    .triangle(area, size)
                    .map(|position| position + offset)
            })
            .collect();
        let counts = check_all(&collision(&triangles), area, offset, &mut random);
        assert!(counts.iter().all(|&count| count > 5), "{num}: {counts:?}");
    }
}

#[test]
fn 平らな地形でも総当たりと同じ結果になる() {
    // 1つの座標がすべて同じ三角形では、囲む直方体の厚みがなくなる。
    for axis in 0..3 {
        let place = |a: i32, b: i32| {
            let (a, b) = (a as f32 * 3.0 - 30.0, b as f32 * 3.0 - 30.0);
            match axis {
                0 => f(7.0, a, b),
                1 => f(a, 7.0, b),
                _ => f(a, b, 7.0),
            }
        };
        let mut triangles = Vec::new();
        for (a, b) in (0..20).flat_map(|a| (0..20).map(move |b| (a, b))) {
            triangles.push([place(a, b), place(a + 1, b), place(a, b + 1)]);
            triangles.push([place(a + 1, b + 1), place(a, b + 1), place(a + 1, b)]);
        }
        let mut random = Random(77 + axis);
        let counts = check_all(&collision(&triangles), 30.0, f(0.0, 0.0, 0.0), &mut random);
        assert!(counts.iter().all(|&count| count > 100), "{counts:?}");

        // 地形の上の辺、頂点、面の内側を通る線分と、面の上で終わる線分。
        let collision = collision(&triangles);
        let normal = [f(1.0, 0.0, 0.0), f(0.0, 1.0, 0.0), f(0.0, 0.0, 1.0)][axis as usize];
        for (position, num) in [
            (place(5, 5), 6),
            (place(0, 0), 1),
            ((place(5, 5) + place(6, 5)) * 0.5, 2),
            ((place(6, 5) + place(5, 6)) * 0.5, 2),
            (
                place(5, 5) * 0.5 + place(6, 5) * 0.25 + place(5, 6) * 0.25,
                1,
            ),
        ] {
            for line in [
                Segment::new(position + normal * 5.0, position - normal * 5.0),
                Segment::new(position - normal * 5.0, position),
                Segment::new(position, position + normal * 5.0),
            ] {
                let hits = collision.check_line(line);
                assert_eq!(hits.len(), num, "{axis} {line:?}");
                assert_eq!(
                    collision.check_line_nearest(line).unwrap().poly.polygon,
                    hits[0].poly.polygon
                );
            }
        }
    }
}

#[test]
fn 当たった三角形の情報を返す() {
    let first = [f(-1.0, -1.0, 5.0), f(-1.0, 3.0, 5.0), f(3.0, -1.0, 5.0)];
    let second = [f(-2.0, -2.0, 9.0), f(-2.0, 6.0, 9.0), f(6.0, -2.0, 9.0)];
    let mesh = model(&[(2, second), (1, first)])
        .reference_mesh(ModelPart::All, true, None)
        .unwrap();
    let collision = Collision::new(mesh).unwrap();
    let line = Segment::new(f(0.0, 1.0, 0.0), f(0.0, 1.0, 20.0));
    let hits = collision.check_line(line);
    let poly = |polygon: usize, material: usize, positions: [Vector; 3]| ModelCollPoly {
        frame: 1,
        mesh: polygon,
        polygon,
        material,
        positions,
        normal: f(0.0, 0.0, -1.0),
        max_weight_frames: [1; 3],
    };
    assert_eq!(
        hits,
        [
            ModelCollHit {
                position: f(0.0, 1.0, 9.0),
                weights: [0.375, 0.375, 0.25],
                poly: poly(0, 2, second),
            },
            ModelCollHit {
                position: f(0.0, 1.0, 5.0),
                weights: [0.25, 0.5, 0.25],
                poly: poly(1, 1, first),
            },
        ]
    );
    // 始点から見て最初に当たるものは、番号の順とは限らない。向きを変えると変わる。
    assert_eq!(collision.check_line_nearest(line), Some(hits[1]));
    let back = Segment::new(line.end, line.start);
    assert_eq!(collision.check_line_nearest(back), Some(hits[0]));
    // 裏からも当たる。面の法線は変わらない。
    assert_eq!(collision.check_line(back), hits);

    // 球は、面の内側では中心を面に下ろした点、外側では辺の上の点になる。
    let sphere = Sphere::new(f(0.0, 0.0, 6.5), 2.0);
    let hit = collision.check_sphere(sphere);
    assert_eq!(indices(&hit), [1]);
    assert_eq!(hit[0].position, f(0.0, 0.0, 5.0));
    assert_eq!(hit[0].weights, [0.5, 0.25, 0.25]);
    let hit = collision.check_sphere(Sphere::new(f(-4.0, 1.0, 5.0), 3.5));
    assert_eq!(indices(&hit), [1]);
    assert_eq!(hit[0].position, f(-1.0, 1.0, 5.0));
    assert_eq!(hit[0].weights, [0.5, 0.5, 0.0]);

    // カプセルは、中心の線分に最も近い点。
    let capsule = Capsule {
        segment: Segment::new(f(0.0, 1.0, 1.0), f(0.0, 1.0, 4.0)),
        radius: 1.5,
    };
    let hit = collision.check_capsule(capsule);
    assert_eq!(indices(&hit), [1]);
    assert_eq!(hit[0].position, f(0.0, 1.0, 5.0));
    assert_eq!(hit[0].weights, [0.25, 0.5, 0.25]);

    // 始点より終点の方が近い場合。
    let capsule = Capsule {
        segment: Segment::new(f(3.0, 3.0, 0.0), f(0.0, 0.0, 4.0)),
        radius: 1.5,
    };
    let hit = collision.check_capsule(capsule);
    assert_eq!(indices(&hit), [1]);
    assert_eq!(hit[0].position, f(0.0, 0.0, 5.0));
    assert_eq!(hit[0].weights, [0.5, 0.25, 0.25]);

    // 面に平行で、最も近い点が複数ある場合は、始点に近いもの。
    for (start, end) in [(-0.5, 0.5), (0.5, -0.5)] {
        let capsule = Capsule {
            segment: Segment::new(f(start, 0.0, 4.0), f(end, 0.0, 4.0)),
            radius: 1.5,
        };
        let hit = collision.check_capsule(capsule);
        assert_eq!(hit[0].position, f(start, 0.0, 5.0));
    }

    let triangle = Triangle {
        positions: [f(0.0, 0.0, 8.0), f(0.0, 0.0, 10.0), f(0.5, 0.5, 9.5)],
    };
    assert_eq!(collision.check_triangle(triangle), [poly(0, 2, second)]);
}

#[test]
fn 斜めの面の法線は頂点の順で決まる() {
    let [a, b, c] = [f(0.0, 0.0, 0.0), f(0.0, 9.0, 0.0), f(3.0, 0.0, 3.0)];
    let collision = collision(&[[a, b, c], [c, b, a]]);
    let hits = collision.check_sphere(Sphere::new(f(1.0, 1.0, 1.0), 0.5));
    let expected = f(FRAC_1_SQRT_2, 0.0, -FRAC_1_SQRT_2);
    assert!((hits[0].poly.normal - expected).size() < 1e-6);
    assert!((hits[1].poly.normal + expected).size() < 1e-6);
    // 同じ位置で当たれば、番号の小さいものを選ぶ。
    let line = Segment::new(f(2.0, 1.0, 0.0), f(0.0, 1.0, 2.0));
    assert_eq!(collision.check_line(line).len(), 2);
    assert_eq!(collision.check_line_nearest(line).unwrap().poly.polygon, 0);
}

#[test]
fn 接しているときと離れているときの境界を判定する() {
    // 木を使わない判定と同じ、大きさに比例する許容誤差まで当たる。
    for scale in [1.0_f32, 1000.0, 1e-3] {
        let triangle = [f(-1.0, 0.0, -1.0), f(0.0, 0.0, 1.0), f(1.0, 0.0, -1.0)]
            .map(|position| position * scale);
        let collision = collision(&[triangle]);
        let num = |gap: f32| {
            let center = f(0.0, scale * (1.0 + gap), 0.0);
            let sphere = Sphere::new(center, scale);
            let capsule = Capsule {
                segment: Segment::new(center, center * 3.0),
                radius: scale,
            };
            let line = Segment::new(f(0.0, scale * gap, 0.0), center * 3.0);
            [
                collision.check_sphere(sphere).len(),
                collision.check_capsule(capsule).len(),
                collision.check_line(line).len(),
            ]
        };
        assert_eq!(num(0.0), [1; 3], "{scale}");
        assert_eq!(num(-0.5), [1; 3], "{scale}");
        assert_eq!(num(3.0 * f32::EPSILON), [1; 3], "{scale}");
        assert_eq!(num(1e-3), [0; 3], "{scale}");
    }
}

#[test]
fn 図形の座標が大きいときの許容誤差も総当たりと同じになる() {
    // 三角形より線分の座標がずっと大きいと、許容誤差は線分の座標で決まる。
    let mesh = reference(&[[f(-1.0, 0.0, -1.0), f(0.0, 0.0, 1.0), f(1.0, 0.0, -1.0)]]);
    let collision = Collision::new(mesh.clone()).unwrap();
    let mut results = Vec::new();
    for gap in [0.0, 0.1, 0.3, 0.4, 0.45, 0.5, 0.7, 1.0, 2.0] {
        let line = Segment::new(f(0.0, gap, 0.0), f(0.0, 1e6, 0.0));
        let expected = brute_force(&mesh, |other| {
            hit_check_line_triangle(line, other).is_some()
        });
        assert_eq!(indices(&collision.check_line(line)), expected, "{gap}");
        let triangle = Triangle {
            positions: [line.start, line.end, f(1.0, 1e6, 0.0)],
        };
        let polys = collision.check_triangle(triangle);
        let expected2 = brute_force(&mesh, |other| hit_check_triangle_triangle(triangle, other));
        assert_eq!(polys.len(), expected2.len(), "{gap}");
        results.push((expected.len(), expected2.len()));
    }
    assert!(results.contains(&(1, 1)) && results.contains(&(0, 0)));
    assert_ne!(results[1], (0, 0));

    // 反対に、モデルの三角形の方がずっと大きい場合。
    let mesh = reference(&[[f(-1e6, 0.0, -1e6), f(0.0, 0.0, 1e6), f(1e6, 0.0, -1e6)]]);
    let collision = Collision::new(mesh.clone()).unwrap();
    let mut results = Vec::new();
    for gap in [0.0, 0.1, 0.3, 0.45, 0.7, 2.0] {
        let triangle = Triangle {
            positions: [
                f(0.0, gap, 0.0),
                f(1.0, gap + 1.0, 0.0),
                f(0.0, gap + 1.0, 1.0),
            ],
        };
        let polys = collision.check_triangle(triangle);
        let expected = brute_force(&mesh, |other| hit_check_triangle_triangle(triangle, other));
        assert_eq!(polys.len(), expected.len(), "{gap}");
        let sphere = Sphere::new(f(0.0, gap + 1.0, 0.0), 1.0);
        let hits = collision.check_sphere(sphere);
        let expected2 = brute_force(&mesh, |other| hit_check_sphere_triangle(sphere, other));
        assert_eq!(indices(&hits), expected2, "{gap}");
        results.push((expected.len(), expected2.len()));
    }
    assert_eq!(results[1], (1, 1));
    assert_eq!(results.last(), Some(&(0, 0)));
}

#[test]
fn 頂点を動かした後の位置で判定する() {
    let mut random = Random(99);
    let triangles: Vec<_> = (0..200).map(|_| random.triangle(10.0, 2.0)).collect();
    let mut collision = collision(&triangles);
    let before = check_all(&collision, 10.0, f(0.0, 0.0, 0.0), &mut random);
    assert!(before.iter().all(|&count| count > 0));

    // すべてを動かした後と、三角形をばらばらに動かした後。
    let offset = f(500.0, -300.0, 200.0);
    let shifted: Vec<_> = (triangles.iter())
        .map(|triangle| triangle.map(|position| position + offset))
        .collect();
    let scattered: Vec<_> = (0..200).map(|_| random.triangle(10.0, 2.0)).collect();
    for (triangles, offset) in [(shifted, offset), (scattered, f(0.0, 0.0, 0.0))] {
        let mesh = reference(&triangles);
        collision.refresh(mesh.clone()).unwrap();
        assert_eq!(collision.mesh(), &mesh);
        let counts = check_all(&collision, 10.0, offset, &mut random);
        assert!(counts.iter().all(|&count| count > 5), "{counts:?}");
        // 前の位置では当たらない。
        if offset.x != 0.0 {
            let sphere = Sphere::new(f(0.0, 0.0, 0.0), 30.0);
            assert!(collision.check_sphere(sphere).is_empty());
        }
    }
}

#[test]
fn 三角形の数が違うメッシュには更新しない() {
    let one = [f(0.0, 0.0, 0.0), f(0.0, 1.0, 0.0), f(1.0, 0.0, 0.0)];
    let mut collision = collision(&[one, one]);
    let mesh = collision.mesh().clone();
    assert!(matches!(
        collision.refresh(reference(&[one])),
        Err(ModelError::InvalidSource { .. })
    ));
    assert!(matches!(
        collision.refresh(reference(&[one; 3])),
        Err(ModelError::InvalidSource { .. })
    ));
    assert_eq!(collision.mesh(), &mesh);
    let sphere = Sphere::new(f(0.0, 0.0, 0.0), 1.0);
    assert_eq!(indices(&collision.check_sphere(sphere)), [0, 1]);
}

#[test]
fn つぶれた三角形と有限でない三角形には当たらない() {
    let good = [f(0.0, 0.0, 0.0), f(0.0, 1.0, 0.0), f(1.0, 0.0, 0.0)];
    let nan = [f(0.0, f32::NAN, 0.0), good[1], good[2]];
    let infinite = [good[0], f(f32::INFINITY, 0.0, 0.0), good[2]];
    let point = [good[0]; 3];
    let flat = [good[0], f(0.25, 0.25, 0.0), f(0.5, 0.5, 0.0)];
    // 一直線に並ぶが、丸めの誤差で、外積が0にならない。
    let rounded = [f(0.1, 0.1, 0.3), f(0.2, 0.2, 0.6), f(0.7, 0.7, 2.1)];
    let [a, b, c] = rounded.map(VectorD::from);
    assert_ne!((b - a).cross(c - a).size(), 0.0);
    for bad in [nan, infinite, point, flat, rounded] {
        for num in [1, 3, 10] {
            // 読み込むときに除かれないように、動かした後につぶす。
            let mut triangles = vec![good; num + 1];
            let mut collision = collision(&triangles);
            triangles[..num].fill(bad);
            let bad = reference_moved(&triangles);
            collision.refresh(bad.clone()).unwrap();
            for collision in [&collision, &Collision::new(bad).unwrap()] {
                let line = Segment::new(f(0.25, 0.25, -1.0), f(0.25, 0.25, 1.0));
                assert_eq!(indices(&collision.check_line(line)), [num]);
                let sphere = Sphere::new(f(0.0, 0.0, 0.0), 100.0);
                assert_eq!(indices(&collision.check_sphere(sphere)), [num]);
                let capsule = Capsule {
                    segment: line,
                    radius: 100.0,
                };
                assert_eq!(indices(&collision.check_capsule(capsule)), [num]);
                let triangle = Triangle {
                    positions: [f(0.25, 0.25, -1.0), f(0.25, 0.25, 1.0), f(0.3, 0.3, 1.0)],
                };
                let polys = collision.check_triangle(triangle);
                assert_eq!(polys.len(), 1);
                assert_eq!(polys[0].polygon, num);
            }
        }
    }
    // 判定できる三角形が1つもない場合。
    let collision = Collision::new(reference_moved(&[nan, nan])).unwrap();
    let sphere = Sphere::new(f(0.0, 0.0, 0.0), 100.0);
    assert!(collision.check_sphere(sphere).is_empty());
    assert_eq!(collision.boxes().count(), 0);
}

/// シェイプで、`triangles`の座標に動かした三角形。有限でない座標も作れる。
fn reference_moved(triangles: &[[Vector; 3]]) -> ReferenceMesh {
    let start = [f(0.0, 0.0, 0.0), f(0.0, 1.0, 0.0), f(1.0, 0.0, 0.0)];
    let model = model(&vec![(0, start); triangles.len()]);
    let source = &model.meshes()[0];
    // メッシュの頂点が動く位置。どの三角形の角でも使うものは、角の座標で決まる。
    let zero = ShapeOffset {
        position: VectorD::new(0.0, 0.0, 0.0),
        normal: VectorD::new(0.0, 0.0, 0.0),
    };
    let mut offsets = vec![zero; source.vertices.len()];
    let lists = &model.triangle_lists()[source.triangle_lists.clone()];
    let corners = lists.iter().flat_map(|list| {
        (list.indices.iter()).map(|&index| list.mesh_vertices[usize::from(index)] as usize)
    });
    for (vertex, (target, start)) in
        corners.zip((triangles.as_flattened().iter()).zip(start.iter().cycle()))
    {
        offsets[vertex].position = VectorD::from(*target) - VectorD::from(*start);
    }
    let pose = ReferencePose {
        frames: &[dxrust_core::math::MatrixD::IDENTITY; 2],
        shape_offsets: &[(0, offsets)].into(),
    };
    model
        .reference_mesh(ModelPart::All, false, Some(pose))
        .unwrap()
}

#[test]
fn 三角形がなければ何にも当たらない() {
    let collision = collision(&[]);
    let line = Segment::new(f(-1.0, -1.0, -1.0), f(1.0, 1.0, 1.0));
    assert_eq!(collision.check_line_nearest(line), None);
    assert!(collision.check_line(line).is_empty());
    assert!(
        collision
            .check_sphere(Sphere::new(f(0.0, 0.0, 0.0), 9.0))
            .is_empty()
    );
    assert_eq!(collision.boxes().count(), 0);
}

#[test]
fn 直方体はすべての三角形を囲む() {
    let mut random = Random(5);
    let triangles: Vec<_> = (0..50).map(|_| random.triangle(10.0, 1.0)).collect();
    let collision = collision(&triangles);
    let boxes: Vec<_> = collision.boxes().collect();
    // 近いものをまとめるので、全体より小さい、複数の直方体になる。
    assert!((13..=50).contains(&boxes.len()), "{}", boxes.len());
    for triangle in &triangles {
        let is_inside = |[min, max]: &[VectorD; 2]| {
            triangle.iter().all(|&position| {
                let VectorD { x, y, z } = position.into();
                (min.x..=max.x).contains(&x)
                    && (min.y..=max.y).contains(&y)
                    && (min.z..=max.z).contains(&z)
            })
        };
        assert!(boxes.iter().any(is_inside));
    }
    let one = [f(1.0, 5.0, -3.0), f(4.0, 2.0, 0.0), f(2.0, 3.0, 6.0)];
    let boxes: Vec<_> = self::collision(&[one]).boxes().collect();
    assert_eq!(
        boxes,
        [[VectorD::new(1.0, 2.0, -3.0), VectorD::new(4.0, 5.0, 6.0)]]
    );

    // 離れて並ぶ8個は、4個ずつの2つに分かれる。分ける前の直方体は返さない。
    let triangles: Vec<_> = (0..8)
        .map(|index| one.map(|position| position + f(index as f32 * 10.0, 0.0, 0.0)))
        .collect();
    let mut ranges: Vec<_> = (self::collision(&triangles).boxes())
        .map(|[min, max]| (min.x, max.x))
        .collect();
    ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(ranges, [(1.0, 34.0), (41.0, 74.0)]);
}
