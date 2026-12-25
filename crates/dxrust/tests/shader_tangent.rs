//! 利用者のシェーダーに渡す頂点の、接線と従法線の計算の試験。
//!
//! 期待値は、画像の座標が増える向きから手で求めた。計算の手順は、原典の
//! `CalcPolygonIndexedBinormalAndTangentsToShaderBase`から確かめた。

#![cfg(windows)]

use dxrust::{
    ColorU8,
    CoreError,
    Float4,
    Vector,
    Vertex3dShader,
    calc_polygon_binormal_and_tangents_to_shader,
    calc_polygon_indexed_binormal_and_tangents_to_shader,
};

/// 計算の前の値。書き換えたかを確かめるために使う。
const OLD: Vector = Vector::new(9.0, 8.0, 7.0);

fn vertex(position: [f32; 3], uv: (f32, f32)) -> Vertex3dShader {
    let [x, y, z] = position;
    Vertex3dShader {
        position: Vector::new(x, y, z),
        normal: Vector::new(0.0, 0.0, -1.0),
        tangent: OLD,
        binormal: OLD,
        uv,
        ..Default::default()
    }
}

#[track_caller]
fn assert_vector(actual: Vector, expected: [f64; 3]) {
    let pairs = [actual.x, actual.y, actual.z].into_iter().zip(expected);
    for (a, e) in pairs {
        assert!((f64::from(a) - e).abs() < 1e-6, "{actual:?} {expected:?}");
    }
}

#[track_caller]
fn assert_axes(vertex: &Vertex3dShader, tangent: [f64; 3], binormal: [f64; 3]) {
    assert_vector(vertex.tangent, tangent);
    assert_vector(vertex.binormal, binormal);
}

#[track_caller]
fn assert_invalid(result: Result<(), CoreError>, name: &str) {
    match result {
        Err(CoreError::InvalidArgument { name: actual, .. }) => assert_eq!(actual, name),
        result => panic!("{result:?}"),
    }
}

fn axes(vertices: &[Vertex3dShader]) -> Vec<[Vector; 2]> {
    (vertices.iter())
        .map(|vertex| [vertex.tangent, vertex.binormal])
        .collect()
}

/// どの入口でも計算し、同じ結果になることを確かめて返す。
#[track_caller]
fn calc(vertices: &[Vertex3dShader]) -> Vec<Vertex3dShader> {
    let mut plain = vertices.to_vec();
    calc_polygon_binormal_and_tangents_to_shader(&mut plain).unwrap();
    let mut small = vertices.to_vec();
    let indices: Vec<_> = (0..vertices.len() as u16).collect();
    calc_polygon_indexed_binormal_and_tangents_to_shader(&mut small, &indices).unwrap();
    assert_eq!(axes(&small), axes(&plain));
    let mut large = vertices.to_vec();
    let indices: Vec<_> = (0..vertices.len() as u32).collect();
    calc_polygon_indexed_binormal_and_tangents_to_shader(&mut large, &indices).unwrap();
    assert_eq!(axes(&large), axes(&plain));
    plain
}

/// 三角形ごとに、違う面と違う向きの画像の座標で計算する。
#[test]
fn 画像の座標が増える向きになる() {
    let vertices = calc(&[
        // XY平面の上で、Uは右、Vは下に増える。倍率は結果に影響しない。
        vertex([0.0, 0.0, 5.0], (0.0, 0.0)),
        vertex([2.0, 0.0, 5.0], (4.0, 0.0)),
        vertex([0.0, -3.0, 5.0], (0.0, 0.5)),
        // 左右に反転した画像。
        vertex([0.0, 0.0, 5.0], (1.0, 0.0)),
        vertex([2.0, 0.0, 5.0], (0.0, 0.0)),
        vertex([0.0, -3.0, 5.0], (1.0, 1.0)),
        // YZ平面の上で、UはZ、VはYに増える。
        vertex([1.0, 0.0, 0.0], (0.25, 0.5)),
        vertex([1.0, 2.0, 0.0], (0.25, 1.5)),
        vertex([1.0, 0.0, 4.0], (1.25, 0.5)),
    ]);
    for (face, (tangent, binormal)) in vertices.as_chunks::<3>().0.iter().zip([
        ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        ([-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
    ]) {
        for vertex in face {
            assert_axes(vertex, tangent, binormal);
        }
    }
}

/// 斜めの画像では、接線はUの増える向き、従法線は、それに垂直な、Vの増える側の向きになる。
#[test]
fn 斜めの画像でも垂直になる() {
    // UはX軸の向き、Vは(1, 1, 0)の向きに増える。
    let vertices = calc(&[
        vertex([0.0, 0.0, 0.0], (0.0, 0.0)),
        vertex([1.0, 0.0, 0.0], (1.0, 0.0)),
        vertex([1.0, 1.0, 0.0], (0.0, 1.0)),
    ]);
    for vertex in &vertices {
        assert_axes(vertex, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    }
}

/// 三角形が共有する頂点では、画像の座標が1だけ増える間に進む距離で重みを付けて、向きを平均する。
#[test]
fn 共有する頂点では向きを足す() {
    let mut vertices = [
        vertex([0.0, 0.0, 0.0], (0.0, 0.0)),
        // XY平面の三角形。Uが1だけ増えると、Xが3進む。Vが1だけ増えると、Yが1進む。
        vertex([3.0, 0.0, 0.0], (1.0, 0.0)),
        vertex([0.0, 1.0, 0.0], (0.0, 1.0)),
        // YZ平面の三角形。Uが1だけ増えると、Zが4進む。
        vertex([0.0, 0.0, 4.0], (1.0, 0.0)),
        // 使わない頂点。
        vertex([5.0, 5.0, 5.0], (0.5, 0.5)),
    ];
    let before = vertices;
    let indices = [0_u16, 1, 2, 0, 3, 2];
    calc_polygon_indexed_binormal_and_tangents_to_shader(&mut vertices, &indices).unwrap();
    for index in [0, 2] {
        assert_axes(&vertices[index], [0.6, 0.0, 0.8], [0.0, 1.0, 0.0]);
    }
    assert_axes(&vertices[1], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    assert_axes(&vertices[3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    assert_eq!(vertices[4], before[4]);
    // 同じ三角形を、別の頂点で計算すると、平均しない。
    let separate = calc(&indices.map(|index| before[usize::from(index)]));
    assert_axes(&separate[0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    assert_axes(&separate[3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
}

/// 接線と従法線のほかの値は、変えない。
#[test]
fn ほかの値は変えない() {
    let before = [
        ([0.0, 0.0, 0.0], (0.0, 0.0)),
        ([1.0, 0.0, 0.0], (1.0, 0.0)),
        ([0.0, 1.0, 0.0], (0.0, 1.0)),
    ]
    .map(|(position, uv)| Vertex3dShader {
        sub_position: Float4::new(1.0, 2.0, 3.0, 4.0),
        normal: Vector::new(5.0, 6.0, 7.0),
        sub_uv: (8.0, 9.0),
        diffuse: ColorU8::new(10, 11, 12, 13),
        specular: ColorU8::new(14, 15, 16, 17),
        ..vertex(position, uv)
    });
    for (after, before) in calc(&before).into_iter().zip(before) {
        assert_ne!(after, before);
        let expected = Vertex3dShader {
            tangent: after.tangent,
            binormal: after.binormal,
            ..before
        };
        assert_eq!(after, expected);
    }
}

/// 長さが1で、互いにも`normal`にも垂直であることを確かめる。
#[track_caller]
fn assert_perpendicular(vertex: &Vertex3dShader, normal: [f64; 3]) {
    let to_array = |v: Vector| [v.x, v.y, v.z].map(f64::from);
    let dot = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let (tangent, binormal) = (to_array(vertex.tangent), to_array(vertex.binormal));
    for (a, b, expected) in [
        (tangent, tangent, 1.0),
        (binormal, binormal, 1.0),
        (tangent, binormal, 0.0),
        (tangent, normal, 0.0),
        (binormal, normal, 0.0),
    ] {
        assert!((dot(a, b) - expected).abs() < 1e-6, "{vertex:?}");
    }
}

/// 画像の座標から向きが決まらないときは、法線に垂直な向きになる。原典では、不定な値か非数になる。
#[test]
fn 向きが決まらなければ法線に垂直にする() {
    let corners = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let same = [(0.5, 0.5); 3];
    let line = [(0.0, 0.0), (1.0, 1.0), (2.0, 2.0)];
    let good = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)];
    for (positions, uvs) in [
        // 画像の座標の面積が0。
        (corners, same),
        (corners, line),
        // 三角形の面積が0。
        ([corners[0]; 3], good),
        ([corners[0], corners[1], [2.0, 0.0, 0.0]], good),
        // 有限でない値。
        (corners, [(f32::NAN, 0.0), (1.0, 0.0), (0.0, 1.0)]),
        (corners, [(0.0, f32::INFINITY), (1.0, 0.0), (0.0, 1.0)]),
        ([[f32::NAN, 0.0, 0.0], corners[1], corners[2]], good),
        ([[0.0, 0.0, f32::INFINITY], corners[1], corners[2]], good),
    ] {
        for normal in [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, -1.0],
            [2.0, -3.0, 6.0],
        ] {
            let vertices = std::array::from_fn::<_, 3, _>(|i| {
                let [x, y, z] = normal.map(|value: f64| value as f32);
                Vertex3dShader {
                    normal: Vector::new(x, y, z),
                    ..vertex(positions[i], uvs[i])
                }
            });
            for vertex in calc(&vertices) {
                assert_perpendicular(&vertex, normal);
            }
        }
        // 法線がなくても、長さが1で、互いに垂直な向きになる。
        let vertices = std::array::from_fn::<_, 3, _>(|i| Vertex3dShader {
            normal: Vector::default(),
            ..vertex(positions[i], uvs[i])
        });
        for vertex in calc(&vertices) {
            assert_perpendicular(&vertex, [0.0; 3]);
        }
    }
}

/// 向きが決まらない三角形は、頂点を共有する、ほかの三角形の結果を変えない。
#[test]
fn 向きが決まらない三角形は除く() {
    let mut vertices = [
        vertex([0.0, 0.0, 0.0], (0.0, 0.0)),
        vertex([0.0, 2.0, 0.0], (1.0, 0.0)),
        vertex([1.0, 0.0, 0.0], (0.0, 1.0)),
        vertex([7.0, 7.0, 7.0], (0.0, 0.0)),
        vertex([f32::NAN, 7.0, 7.0], (0.0, 1.0)),
    ];
    // 2番目の三角形は画像の座標の面積が0、3番目は座標が非数。良い三角形の前にも後にも置く。
    let indices = [0_u32, 3, 1, 0, 1, 2, 0, 1, 4];
    calc_polygon_indexed_binormal_and_tangents_to_shader(&mut vertices, &indices).unwrap();
    for vertex in &vertices[..3] {
        assert_axes(vertex, [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    }
}

/// 画像の座標の差がとても小さくても、向きを求める。原典では、差の2乗が1e-7より小さいと、不定な値になる。
#[test]
fn 小さな差でも計算する() {
    for scale in [1e-3, 1e-6, 1e-12] {
        let vertices = calc(&[
            vertex([0.0, 0.0, 0.0], (0.0, 0.0)),
            vertex([scale, 0.0, 0.0], (0.0, scale)),
            vertex([0.0, scale, 0.0], (scale, 0.0)),
        ]);
        for vertex in &vertices {
            assert_axes(vertex, [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        }
    }
}

/// 65536個を超える頂点でも、番号を16ビットに切り捨てない。原典の番号を使わない関数は、切り捨てる。
#[test]
fn 多くの頂点を計算する() {
    let right = [
        vertex([0.0, 0.0, 0.0], (0.0, 0.0)),
        vertex([1.0, 0.0, 0.0], (1.0, 0.0)),
        vertex([0.0, 1.0, 0.0], (0.0, 1.0)),
    ];
    let up = [
        vertex([0.0, 0.0, 0.0], (0.0, 0.0)),
        vertex([0.0, 1.0, 0.0], (1.0, 0.0)),
        vertex([1.0, 0.0, 0.0], (0.0, 1.0)),
    ];
    // 65535番目の頂点までが`right`、その後が`up`。
    let mut vertices = right.repeat(21845);
    vertices.extend(up.repeat(3));
    let mut indexed = vertices.clone();
    calc_polygon_binormal_and_tangents_to_shader(&mut vertices).unwrap();
    for (index, vertex) in vertices.iter().enumerate() {
        if index < 65535 {
            assert_axes(vertex, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        } else {
            assert_axes(vertex, [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        }
    }
    let indices: Vec<_> = (0..indexed.len() as u32).collect();
    calc_polygon_indexed_binormal_and_tangents_to_shader(&mut indexed, &indices).unwrap();
    assert_eq!(indexed, vertices);
}

#[test]
fn 正しくない数と番号を拒む() {
    let good = [
        vertex([0.0, 0.0, 0.0], (0.0, 0.0)),
        vertex([1.0, 0.0, 0.0], (1.0, 0.0)),
        vertex([0.0, 1.0, 0.0], (0.0, 1.0)),
        vertex([0.0, 1.0, 0.0], (0.0, 1.0)),
    ];
    for num in [1, 2, 4] {
        let mut vertices = good;
        assert_invalid(
            calc_polygon_binormal_and_tangents_to_shader(&mut vertices[..num]),
            "vertices",
        );
        assert_eq!(vertices, good);
        let indices = [0_u16, 1, 2, 0];
        assert_invalid(
            calc_polygon_indexed_binormal_and_tangents_to_shader(&mut vertices, &indices[..num]),
            "indices",
        );
        assert_eq!(vertices, good);
    }
    // 最後の番号だけが範囲の外でも、初めの三角形を書き換えない。
    for bad in [4, u16::MAX] {
        let mut vertices = good;
        let indices = [0, 1, 2, 0, 1, bad];
        assert_invalid(
            calc_polygon_indexed_binormal_and_tangents_to_shader(&mut vertices, &indices),
            "indices",
        );
        let indices = indices.map(|index| {
            if index == u16::MAX {
                u32::MAX
            } else {
                index.into()
            }
        });
        assert_invalid(
            calc_polygon_indexed_binormal_and_tangents_to_shader(&mut vertices, &indices),
            "indices",
        );
        assert_eq!(vertices, good);
    }
    // 何もなければ、何もしない。
    calc_polygon_binormal_and_tangents_to_shader(&mut []).unwrap();
    let mut vertices = good;
    let none: [u16; 0] = [];
    calc_polygon_indexed_binormal_and_tangents_to_shader(&mut vertices, &none).unwrap();
    assert_eq!(vertices, good);
}
