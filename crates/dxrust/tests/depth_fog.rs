//! Zバッファ、カリング、テクスチャ座標、フォグの試験。
//!
//! 3D描画の期待値は、原典のシェーダーの式と、画素の中心に映る点の座標から計算する。

#![cfg(windows)]

mod common;

use std::f64::consts::FRAC_PI_2;

use common::{
    assert_pixels,
    graph::{Rgba, alpha_graph, clear, color, opaque_graph, screen},
};
use dxrust::{
    BlendMode,
    CmpType,
    CoreError,
    Culling,
    DrawMode,
    DrawScreen,
    Dx,
    DxBuilder,
    Error,
    FogMode,
    Graph,
    GraphOptions,
    GraphicsError,
    Matrix,
    MatrixD,
    Rect,
    ScreenOptions,
    TextureAddressMode,
    Vector,
    VectorD,
    ZBufferBitDepth,
    math::Float2,
    testing::{draw_polygon_3d, fill_z_buffer, read_back_graph, read_back_z_buffer},
};

const WIDTH: u32 = 64;
const HEIGHT: u32 = 48;

const BACK: Rgba = [9, 8, 7, 255];
const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const WHITE: Rgba = [255; 4];

const ALL: Rect = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);

const CMP_TYPES: [CmpType; 8] = [
    CmpType::Never,
    CmpType::Less,
    CmpType::Equal,
    CmpType::LessEqual,
    CmpType::Greater,
    CmpType::NotEqual,
    CmpType::GreaterEqual,
    CmpType::Always,
];

/// 実数を8ビットに変換するときの、Direct3D 11の仕様の誤差(0.6段階)に、`f32`の計算の誤差を足したもの。
const COLOR_TOLERANCE: f64 = 0.65;

fn builder() -> DxBuilder {
    common::builder().graph_mode(WIDTH, HEIGHT)
}

fn v(x: f64, y: f64, z: f64) -> VectorD {
    VectorD::new(x, y, z)
}

/// ワールド座標の1が1画素で、画面の中心が原点、奥行きの0から100までが映るカメラにする。
fn set_ortho_camera(dx: &Dx) {
    dx.set_camera_position_and_target_up_vec_y(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0))
        .unwrap();
    dx.setup_camera_ortho(f64::from(HEIGHT)).unwrap();
    dx.set_camera_near_far(0.0, 100.0).unwrap();
}

/// 原点からZ軸の正の向きを向く、縦の視野角が90度のカメラにする。
///
/// 画面の座標は`(32 + 24 * x / z, 24 - 24 * y / z)`になる。
fn set_perspective_camera(dx: &Dx, near: f64, far: f64) {
    dx.set_camera_position_and_target_up_vec_y(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0))
        .unwrap();
    dx.set_camera_near_far(near, far).unwrap();
    dx.setup_camera_perspective(FRAC_PI_2).unwrap();
}

/// `set_ortho_camera`のときの、画面の座標に映るワールド座標。
fn ortho(x: f64, y: f64, z: f64) -> VectorD {
    v(x - f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 2.0 - y, z)
}

/// 左上、右上、左下、右下の座標に、画像の`(left, top)`から`(right, bottom)`までを貼る四角形を描く。
fn draw_quad_uv(
    dx: &Dx,
    corners: [VectorD; 4],
    [left, top, right, bottom]: [f32; 4],
    graph: &Graph,
    trans: bool,
) {
    draw_quad_color(dx, corners, [left, top, right, bottom], graph, trans, WHITE);
}

/// `draw_quad_uv`の、頂点の色を指定するもの。
fn draw_quad_color(
    dx: &Dx,
    corners: [VectorD; 4],
    [left, top, right, bottom]: [f32; 4],
    graph: &Graph,
    trans: bool,
    diffuse: Rgba,
) {
    let [a, b, c, d] = corners;
    let diffuse = color(diffuse);
    let [a, b, c, d] = [
        (a, [left, top], diffuse),
        (b, [right, top], diffuse),
        (c, [left, bottom], diffuse),
        (d, [right, bottom], diffuse),
    ];
    draw_polygon_3d(dx, &[a, b, c, d, c, b], graph, trans).unwrap();
}

/// `set_ortho_camera`のときに、画面の`rect`に映る、奥行きが左端で`z.0`、右端で`z.1`の四角形を描く。
fn draw_ortho(dx: &Dx, rect: Rect, z: (f64, f64), graph: &Graph) {
    let [left, top, right, bottom] = [rect.left, rect.top, rect.right, rect.bottom].map(f64::from);
    let corners = [
        ortho(left, top, z.0),
        ortho(right, top, z.1),
        ortho(left, bottom, z.0),
        ortho(right, bottom, z.1),
    ];
    draw_quad_uv(dx, corners, [0.0, 0.0, 1.0, 1.0], graph, false);
}

fn inside(rect: Rect, x: u32, y: u32) -> bool {
    (rect.left..rect.right).contains(&(x as i32)) && (rect.top..rect.bottom).contains(&(y as i32))
}

fn z_values(dx: &Dx) -> Vec<u32> {
    read_back_z_buffer(dx).unwrap().unwrap()
}

fn z_value(dx: &Dx, x: u32, y: u32) -> u32 {
    z_values(dx)[(y * WIDTH + x) as usize]
}

/// 色の各成分が、0から255までの実数の`expected`を8ビットにしたものかを確かめる。
#[track_caller]
fn assert_color(actual: Rgba, expected: [f64; 3], context: &str) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        let expected = expected.clamp(0.0, 255.0);
        assert!(
            (f64::from(actual) - expected).abs() <= COLOR_TOLERANCE,
            "{context}: {actual} != {expected}"
        );
    }
}

/// `rest`の割合だけ`source`を残し、残りを`fog`にした色。
fn mix(source: [f64; 3], fog: [f64; 3], rest: f64) -> [f64; 3] {
    std::array::from_fn(|i| fog[i] + (source[i] - fog[i]) * rest.clamp(0.0, 1.0))
}

#[track_caller]
fn assert_invalid(result: Result<(), Error>, expected: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, expected),
        result => panic!("{result:?}"),
    }
}

fn z_settings(dx: &Dx) -> (bool, bool, CmpType, i32) {
    (
        dx.use_z_buffer_flag(),
        dx.write_z_buffer_flag(),
        dx.z_buffer_cmp_type(),
        dx.z_bias(),
    )
}

fn z_settings_3d(dx: &Dx) -> (bool, bool, CmpType, i32) {
    (
        dx.use_z_buffer_3d(),
        dx.write_z_buffer_3d(),
        dx.z_buffer_cmp_type_3d(),
        dx.z_bias_3d(),
    )
}

#[test]
fn 設定の既定値と取得() {
    use TextureAddressMode::*;

    let _lock = common::lock();
    // 描画を使わない設定でも、値を変えて取得できる。
    let dx = builder().not_draw(true).init().unwrap();
    let default = (false, false, CmpType::LessEqual, 0);
    assert_eq!(z_settings(&dx), default);
    assert_eq!(z_settings_3d(&dx), default);
    assert_eq!(dx.draw_z(), 0.2);
    assert_eq!(dx.use_back_culling(), Culling::None);
    assert!(!dx.fog_enable());
    assert_eq!(dx.fog_mode(), FogMode::Linear);
    assert_eq!(dx.fog_color(), (255, 255, 255));
    assert_eq!(dx.fog_start_end(), (0.0, 1500.0));
    assert_eq!(dx.fog_density(), 1.0);
    assert!(!dx.vertical_fog_enable());
    assert_eq!(dx.vertical_fog_mode(), FogMode::Linear);
    assert_eq!(dx.vertical_fog_color(), (255, 255, 255));
    assert_eq!(dx.vertical_fog_start_end(), (0.0, 1.0));
    assert_eq!(dx.vertical_fog_density(), (0.0, 1.0));
    for stage in 0..16 {
        assert_eq!(dx.texture_address_mode(stage), Ok((Clamp, Clamp)));
    }

    // 3D用だけを1つずつ変える。
    dx.set_use_z_buffer_3d(true);
    assert_eq!(z_settings_3d(&dx), (true, false, CmpType::LessEqual, 0));
    dx.set_write_z_buffer_3d(true);
    assert_eq!(z_settings_3d(&dx), (true, true, CmpType::LessEqual, 0));
    dx.set_z_buffer_cmp_type_3d(CmpType::Less);
    assert_eq!(z_settings_3d(&dx), (true, true, CmpType::Less, 0));
    dx.set_z_bias_3d(-3);
    assert_eq!(z_settings_3d(&dx), (true, true, CmpType::Less, -3));
    assert_eq!(z_settings(&dx), default);

    // 両方を変える。
    dx.set_use_z_buffer_flag(false);
    assert_eq!(z_settings_3d(&dx), (false, true, CmpType::Less, -3));
    dx.set_use_z_buffer_flag(true);
    assert_eq!(z_settings(&dx), (true, false, CmpType::LessEqual, 0));
    dx.set_write_z_buffer_flag(true);
    assert_eq!(z_settings(&dx), (true, true, CmpType::LessEqual, 0));
    dx.set_z_buffer_cmp_type(CmpType::Greater);
    assert_eq!(z_settings(&dx), (true, true, CmpType::Greater, 0));
    dx.set_z_bias(i32::MIN);
    let changed = (true, true, CmpType::Greater, i32::MIN);
    assert_eq!(z_settings(&dx), changed);
    assert_eq!(z_settings_3d(&dx), changed);

    for z in [0.0, 1.0, 0.75] {
        dx.set_draw_z(z).unwrap();
        assert_eq!(dx.draw_z(), z);
    }
    for culling in [Culling::Left, Culling::Right, Culling::None] {
        dx.set_use_back_culling(culling);
        assert_eq!(dx.use_back_culling(), culling);
    }

    dx.set_texture_address_mode_uv(Wrap, Mirror, Some(15))
        .unwrap();
    dx.set_texture_address_mode(Border, Some(1)).unwrap();
    for stage in 0..16 {
        let expected = match stage {
            1 => (Border, Border),
            15 => (Wrap, Mirror),
            _ => (Clamp, Clamp),
        };
        assert_eq!(dx.texture_address_mode(stage), Ok(expected));
    }
    dx.set_texture_address_mode_uv(Mirror, Wrap, None).unwrap();
    for stage in 0..16 {
        assert_eq!(dx.texture_address_mode(stage), Ok((Mirror, Wrap)));
    }

    dx.set_fog_enable(true);
    dx.set_fog_mode(FogMode::Exp);
    dx.set_fog_color(1, 2, 3);
    dx.set_fog_start_end(10.0, -20.0).unwrap();
    dx.set_fog_density(0.0).unwrap();
    assert!(!dx.vertical_fog_enable());
    dx.set_vertical_fog_enable(true);
    dx.set_vertical_fog_mode(FogMode::Exp2);
    dx.set_vertical_fog_color(4, 5, 6);
    dx.set_vertical_fog_start_end(-1.0, 2.0).unwrap();
    dx.set_vertical_fog_density(7.0, -8.0).unwrap();
    assert!(dx.fog_enable() && dx.vertical_fog_enable());
    assert_eq!(dx.fog_mode(), FogMode::Exp);
    assert_eq!(dx.fog_color(), (1, 2, 3));
    assert_eq!(dx.fog_start_end(), (10.0, -20.0));
    assert_eq!(dx.fog_density(), 0.0);
    assert_eq!(dx.vertical_fog_mode(), FogMode::Exp2);
    assert_eq!(dx.vertical_fog_color(), (4, 5, 6));
    assert_eq!(dx.vertical_fog_start_end(), (-1.0, 2.0));
    assert_eq!(dx.vertical_fog_density(), (7.0, -8.0));
    // 密度を変えず、始まりの高さだけを変えられる。
    dx.set_vertical_fog_density(9.0, -8.0).unwrap();
    assert_eq!(dx.vertical_fog_density(), (9.0, -8.0));
    dx.set_vertical_fog_enable(false);
    assert!(dx.fog_enable() && !dx.vertical_fog_enable());
    dx.set_fog_enable(false);
    assert!(!dx.fog_enable());
    dx.end().unwrap();
}

#[test]
fn 不正な値を拒む() {
    let _lock = common::lock();
    let dx = builder().not_draw(true).init().unwrap();
    let non_finite = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];

    let next_after_one = f32::from_bits(1.0_f32.to_bits() + 1);
    for z in [-f32::MIN_POSITIVE, next_after_one]
        .into_iter()
        .chain(non_finite)
    {
        assert_invalid(dx.set_draw_z(z), "z");
    }
    assert_eq!(dx.draw_z(), 0.2);

    for value in non_finite {
        assert_invalid(dx.set_fog_start_end(value, 1.0), "start");
        assert_invalid(dx.set_fog_start_end(1.0, value), "end");
        assert_invalid(dx.set_vertical_fog_start_end(value, 1.0), "start");
        assert_invalid(dx.set_vertical_fog_start_end(1.0, value), "end");
        assert_invalid(dx.set_fog_density(value), "density");
        assert_invalid(dx.set_vertical_fog_density(value, 1.0), "start");
        assert_invalid(dx.set_vertical_fog_density(1.0, value), "density");
    }
    // 差の逆数が、`f32`の正規化数で表せない。
    for (start, end) in [
        (3.0, 3.0),
        (0.0, 1e-40),
        (1e-40, 0.0),
        (0.0, 1e38),
        (f32::MAX, -f32::MAX),
    ] {
        assert_invalid(dx.set_fog_start_end(start, end), "end");
        assert_invalid(dx.set_vertical_fog_start_end(start, end), "end");
    }
    assert_invalid(dx.set_fog_density(-f32::MIN_POSITIVE), "density");
    assert_eq!(dx.fog_start_end(), (0.0, 1500.0));
    assert_eq!(dx.fog_density(), 1.0);
    assert_eq!(dx.vertical_fog_start_end(), (0.0, 1.0));
    assert_eq!(dx.vertical_fog_density(), (0.0, 1.0));

    let wrap = TextureAddressMode::Wrap;
    for stage in [16, usize::MAX] {
        assert_invalid(dx.set_texture_address_mode(wrap, Some(stage)), "stage");
        assert_invalid(
            dx.set_texture_address_mode_uv(wrap, wrap, Some(stage)),
            "stage",
        );
        assert_invalid(dx.texture_address_mode(stage).map(|_| ()), "stage");
    }
    let clamp = TextureAddressMode::Clamp;
    assert_eq!(dx.texture_address_mode(15), Ok((clamp, clamp)));

    let (zero, one) = (Float2::new(0.0, 0.0), Float2::new(1.0, 1.0));
    for value in non_finite {
        for bad in [Float2::new(value, 0.0), Float2::new(0.0, value)] {
            let set = |t, s, c, r| dx.set_texture_address_transform(t, s, c, r);
            assert_invalid(set(bad, one, zero, 0.0), "translation");
            assert_invalid(set(zero, bad, zero, 0.0), "scale");
            assert_invalid(set(zero, one, bad, 0.0), "rotation_center");
            assert_invalid(set(zero, one, zero, value), "rotation");
        }
        let mut matrix = Matrix::IDENTITY;
        matrix.m[2][3] = value;
        assert_invalid(dx.set_texture_address_transform_matrix(matrix), "matrix");
    }
    let not_representable = |result| {
        assert!(
            matches!(result, Err(Error::Core(CoreError::NotRepresentable { .. }))),
            "{result:?}"
        );
    };
    for (row, column) in [(0, 0), (1, 1), (3, 0), (2, 1)] {
        let mut matrix = MatrixD::IDENTITY;
        matrix.m[row][column] = 1e39;
        not_representable(dx.set_texture_address_transform_matrix(matrix));
    }
    let max = Float2::new(f32::MAX, 0.0);
    not_representable(dx.set_texture_address_transform(max, max, zero, 0.0));
    dx.end().unwrap();
}

#[test]
fn 画像をz値で比べて描く() {
    let _lock = common::lock();
    for (reversed, bit_depth) in [
        (false, ZBufferBitDepth::Bit16),
        (true, ZBufferBitDepth::Bit16),
        (false, ZBufferBitDepth::Bit32),
        (true, ZBufferBitDepth::Bit32),
    ] {
        let dx = builder()
            .use_reversed_z(reversed)
            .z_buffer_bit_depth(bit_depth)
            .init()
            .unwrap();
        let graph = opaque_graph(&dx, 1, &[RED]);
        clear(&dx, BACK);
        fill_z_buffer(&dx, ALL, 0.5).unwrap();
        dx.set_use_z_buffer_flag(true);
        let zs = [0.25, 0.5, 0.75];
        for (x, cmp_type) in CMP_TYPES.into_iter().enumerate() {
            dx.set_z_buffer_cmp_type(cmp_type);
            for (y, z) in zs.into_iter().enumerate() {
                dx.set_draw_z(z).unwrap();
                dx.draw_graph(x as i32, y as i32, &graph, false).unwrap();
            }
        }
        assert_pixels(&screen(&dx), |x, y| {
            let (Some(cmp_type), Some(z)) = (CMP_TYPES.get(x as usize), zs.get(y as usize)) else {
                return BACK;
            };
            let drawn = match cmp_type {
                CmpType::Never => false,
                CmpType::Less => *z < 0.5,
                CmpType::Equal => *z == 0.5,
                CmpType::LessEqual => *z <= 0.5,
                CmpType::Greater => *z > 0.5,
                CmpType::NotEqual => *z != 0.5,
                CmpType::GreaterEqual => *z >= 0.5,
                CmpType::Always => true,
            };
            if drawn { RED } else { BACK }
        });
        dx.end().unwrap();
    }
}

#[test]
fn z値を書き込む条件と値() {
    let _lock = common::lock();
    // 16ビットの値は、65535を掛けて四捨五入したもの。
    for (reversed, values) in [
        (false, [65535, 13107, 16384, 0]),
        (true, [0, 52428, 49151, 65535]),
    ] {
        let [far, default, quarter, near] = values;
        let dx = builder().use_reversed_z(reversed).init().unwrap();
        let graph = alpha_graph(&dx, 2, &[RED, [0, 0, 0, 0]]);
        clear(&dx, BACK);
        assert!(z_values(&dx).into_iter().all(|z| z == far));

        // 使わなければ、書き込む設定でも書き込まない。
        dx.set_write_z_buffer_flag(true);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        // 使っても、書き込まない設定なら書き込まない。
        dx.set_use_z_buffer_flag(true);
        dx.set_write_z_buffer_flag(false);
        dx.draw_graph(0, 1, &graph, true).unwrap();
        // 3D用だけを書き込むようにしても、2D描画では書き込まない。
        dx.set_write_z_buffer_3d(true);
        dx.draw_graph(0, 2, &graph, true).unwrap();
        dx.set_write_z_buffer_flag(true);
        dx.set_write_z_buffer_3d(false);
        dx.draw_graph(0, 3, &graph, true).unwrap();
        dx.set_draw_z(0.25).unwrap();
        dx.draw_graph(0, 4, &graph, true).unwrap();
        // 比べて描かなかった画素には、書き込まない。
        dx.draw_graph(0, 3, &graph, true).unwrap();
        dx.set_draw_z(0.0).unwrap();
        dx.draw_graph(0, 5, &graph, true).unwrap();
        dx.set_draw_z(1.0).unwrap();
        dx.draw_graph(0, 6, &graph, true).unwrap();

        let values = z_values(&dx);
        for y in 0..8 {
            let expected = match y {
                3 => default,
                4 => quarter,
                5 => near,
                _ => far,
            };
            assert_eq!(values[(y * WIDTH) as usize], expected, "{reversed} {y}");
            // 透明な画素は描かないので、書き込まない。
            assert_eq!(values[(y * WIDTH + 1) as usize], far, "{reversed} {y}");
        }
        assert_pixels(
            &screen(&dx),
            |x, y| if x == 0 && y < 7 { RED } else { BACK },
        );

        // 矩形だけを消しても、最も遠い値になる。
        dx.clear_draw_screen_z_buffer_rect(Rect::new(0, 3, 1, 4))
            .unwrap();
        assert_eq!(z_value(&dx, 0, 3), far);
        assert_eq!(z_value(&dx, 0, 4), quarter);
        dx.clear_draw_screen_z_buffer().unwrap();
        assert!(z_values(&dx).into_iter().all(|z| z == far));
        dx.end().unwrap();
    }
}

#[test]
fn z値をずらす() {
    let _lock = common::lock();
    // Direct3Dの仕様では、16ビットのZバッファの単位は値の最小の刻みで、奥の向きを正とする。
    for (reversed, base, sign) in [(false, 16384, 1), (true, 49151, -1)] {
        let dx = builder().use_reversed_z(reversed).init().unwrap();
        let graph = opaque_graph(&dx, 1, &[RED]);
        clear(&dx, BACK);
        dx.set_use_z_buffer_flag(true);
        dx.set_write_z_buffer_flag(true);
        dx.set_draw_z(0.25).unwrap();
        for (x, bias) in [0, 100, -100].into_iter().enumerate() {
            dx.set_z_bias(bias);
            dx.draw_graph(x as i32, 0, &graph, false).unwrap();
            let expected = base + sign * bias;
            // 整数にするときの誤差が、ずらす前の値と、ずらす量の両方にある。
            let error = (z_value(&dx, x as u32, 0) as i32 - expected).abs();
            assert!(error <= i32::from(bias != 0), "{reversed} {bias}: {error}");
        }

        // 同じZ値でも、手前にずらすと描き、奥にずらすと描かない。
        clear(&dx, BACK);
        fill_z_buffer(&dx, ALL, 0.25).unwrap();
        dx.set_z_buffer_cmp_type(CmpType::Less);
        dx.set_z_bias(-10);
        dx.draw_graph(0, 0, &graph, false).unwrap();
        dx.set_z_buffer_cmp_type(CmpType::LessEqual);
        dx.set_z_bias(0);
        dx.draw_graph(1, 0, &graph, false).unwrap();
        dx.set_z_bias(10);
        dx.draw_graph(2, 0, &graph, false).unwrap();
        // 2D描画には、3D用の値を使わない。
        dx.set_z_bias(0);
        dx.set_z_bias_3d(10);
        dx.draw_graph(3, 0, &graph, false).unwrap();
        // 極端な値でも、向きは変わらない。
        dx.set_draw_z(0.75).unwrap();
        dx.set_z_bias(i32::MIN);
        dx.draw_graph(4, 0, &graph, false).unwrap();
        dx.set_draw_z(0.125).unwrap();
        dx.set_z_bias(i32::MAX);
        dx.draw_graph(5, 0, &graph, false).unwrap();
        assert_pixels(&screen(&dx), |x, y| {
            if y == 0 && [0, 1, 3, 4].contains(&x) {
                RED
            } else {
                BACK
            }
        });
        dx.end().unwrap();
    }
}

#[test]
fn ずらす量を何度変えても描ける() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 1, &[RED]);
    clear(&dx, BACK);
    dx.set_use_z_buffer_flag(true);
    // Direct3D 11が同時に持てる状態の数(4096)より多くする。
    for bias in 0..4200 {
        dx.set_z_bias(bias);
        dx.draw_graph(bias % 64, bias / 64 % 48, &graph, false)
            .unwrap();
    }
    assert_pixels(&screen(&dx), |_, _| RED);
    dx.end().unwrap();
}

#[test]
fn zバッファを変える前に描いてあるものを反映する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let red = opaque_graph(&dx, 1, &[RED]);
    let green = opaque_graph(&dx, 1, &[GREEN]);
    let [target, dest] = [(); 2].map(|()| dx.make_screen(WIDTH, HEIGHT, true).unwrap());
    dx.set_draw_screen(&target).unwrap();
    clear(&dx, BACK);
    dx.set_use_z_buffer_flag(true);
    dx.set_write_z_buffer_flag(true);
    let draw = |x, z, graph| {
        dx.set_draw_z(z).unwrap();
        dx.draw_graph(x, 0, graph, false).unwrap();
    };
    let pixel = |x| read_back_graph(&dx, &target, 0).unwrap().pixel(x, 0);

    // 消す前に描いたもののZ値は残らない。より奥にも描ける。
    draw(0, 0.25, &red);
    dx.clear_draw_screen_z_buffer().unwrap();
    assert_eq!(z_value(&dx, 0, 0), 65535);
    draw(0, 0.75, &green);
    assert_eq!(pixel(0), GREEN);
    draw(0, 0.25, &red);
    dx.clear_draw_screen_z_buffer_rect(ALL).unwrap();
    assert_eq!(z_value(&dx, 0, 0), 65535);

    // 複製には、先に描いたもののZ値を含む。
    draw(1, 0.25, &red);
    dx.copy_graph_z_buffer_image(&dest, &target).unwrap();
    dx.set_draw_screen(&dest).unwrap();
    assert_eq!(z_value(&dx, 1, 0), 16384);

    // 解放する前に描いたものは、解放する前のZバッファで比べる。
    dx.set_draw_screen(&target).unwrap();
    fill_z_buffer(&dx, ALL, 0.0).unwrap();
    draw(2, 0.5, &red);
    dx.set_use_graph_z_buffer(&target, None).unwrap();
    assert_eq!(pixel(2), [9, 8, 7, 255]);
    dx.end().unwrap();
}

#[test]
fn zバッファを使っても透過が無効なら画像のアルファを使わない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let transparent = [255, 0, 0, 0];
    let graph = alpha_graph(&dx, 1, &[transparent]);
    set_ortho_camera(&dx);
    clear(&dx, BACK);
    dx.set_use_z_buffer_flag(true);
    dx.set_draw_alpha_test(Some((CmpType::Greater, 128)));
    dx.draw_graph(0, 0, &graph, false).unwrap();
    dx.draw_graph(1, 0, &graph, true).unwrap();
    draw_ortho(&dx, Rect::new(2, 0, 3, 1), (10.0, 10.0), &graph);
    assert_pixels(&screen(&dx), |x, y| {
        if y == 0 && [0, 2].contains(&x) {
            RED
        } else {
            BACK
        }
    });
    dx.end().unwrap();
}

#[test]
fn z値が違っても1回にまとめる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 1, &[RED]);
    let count = |draw: &dyn Fn()| {
        dx.screen_flip().unwrap();
        clear(&dx, BACK);
        draw();
        dx.screen_flip().unwrap();
        dx.draw_call_count()
    };
    let draw = |x| dx.draw_graph(x, 0, &graph, false).unwrap();

    dx.set_use_z_buffer_flag(true);
    dx.set_write_z_buffer_flag(true);
    let batched = count(&|| {
        for (x, z) in [(0, 0.25), (1, 0.75), (2, 0.5)] {
            dx.set_draw_z(z).unwrap();
            draw(x);
        }
    });
    assert_eq!(batched, 1);
    let values = z_values(&dx);
    assert_eq!(values[..3], [16384, 49151, 32768]);

    // 結果に影響する設定を変えると、分ける。
    let settings: [&dyn Fn(); 4] = [
        &|| dx.set_z_buffer_cmp_type(CmpType::Always),
        &|| dx.set_z_bias(1),
        &|| dx.set_write_z_buffer_flag(false),
        &|| dx.set_use_z_buffer_flag(false),
    ];
    for (i, set) in settings.into_iter().enumerate() {
        let separated = count(&|| {
            draw(0);
            set();
            draw(1);
        });
        assert_eq!(separated, 2, "{i}");
    }
    // Zバッファを使わなければ、比べ方などを変えてもまとめる。2D描画に使わない設定も同じ。
    let unused = count(&|| {
        draw(0);
        dx.set_z_buffer_cmp_type(CmpType::Less);
        dx.set_z_bias(5);
        dx.set_write_z_buffer_flag(true);
        draw(1);
        dx.set_use_z_buffer_3d(true);
        dx.set_fog_enable(true);
        dx.set_use_back_culling(Culling::Left);
        dx.set_texture_address_mode(TextureAddressMode::Wrap, None)
            .unwrap();
        draw(2);
    });
    assert_eq!(unused, 1);
    dx.end().unwrap();
}

#[test]
fn 座標を変換してもz値は変わらない() {
    let _lock = common::lock();
    for (reversed, quarter) in [(false, 16384), (true, 49151)] {
        let dx = builder().use_reversed_z(reversed).init().unwrap();
        let graph = opaque_graph(&dx, 1, &[RED]);
        clear(&dx, BACK);
        dx.set_use_z_buffer_flag(true);
        dx.set_write_z_buffer_flag(true);
        dx.set_draw_z(0.25).unwrap();
        // 画面の全体を覆い、右へ行くほどWが大きくなる変換。Z座標に関わる要素は使わない。
        let mut matrix = MatrixD::scaling(v(1000.0, 1000.0, 7.0));
        matrix.m[0][3] = 3.0;
        matrix.m[3][2] = 5.0;
        dx.set_transform_to_2d(matrix).unwrap();
        dx.draw_graph(0, 0, &graph, false).unwrap();
        assert!(z_values(&dx).into_iter().all(|z| z == quarter));
        assert_pixels(&screen(&dx), |_, _| RED);
        dx.end().unwrap();
    }
}

#[test]
fn 画像の描画にはポリゴンと3d描画の設定を使わない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let pixels = [RED, GREEN, WHITE, [1, 2, 3, 255]];
    let graph = opaque_graph(&dx, 2, &pixels);
    dx.set_texture_address_mode(TextureAddressMode::Wrap, None)
        .unwrap();
    dx.set_texture_address_transform(
        Float2::new(0.5, 0.0),
        Float2::new(2.0, 2.0),
        Float2::new(0.0, 0.0),
        0.0,
    )
    .unwrap();
    dx.set_fog_enable(true);
    dx.set_fog_color(0, 0, 255);
    dx.set_fog_start_end(-2.0, -1.0).unwrap();
    dx.set_vertical_fog_enable(true);
    dx.set_vertical_fog_start_end(-2.0, -1.0).unwrap();
    dx.set_use_z_buffer_3d(true);
    dx.set_z_buffer_cmp_type_3d(CmpType::Never);
    // 端を線形補間しても、反対の端の色は混ざらない。
    dx.set_draw_mode(DrawMode::Bilinear);
    for culling in [Culling::None, Culling::Left, Culling::Right] {
        clear(&dx, BACK);
        dx.set_use_back_culling(culling);
        dx.draw_graph(3, 4, &graph, false).unwrap();
        assert_pixels(&screen(&dx), |x, y| {
            if inside(Rect::new(3, 4, 5, 6), x, y) {
                pixels[((y - 4) * 2 + x - 3) as usize]
            } else {
                BACK
            }
        });
    }
    dx.end().unwrap();
}

#[test]
fn 描画先に合うzバッファで比べる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 1, &[RED]);
    let make = |width, z_buffer| {
        let options = GraphOptions {
            draw_valid: Some(ScreenOptions {
                alpha_channel: true,
                z_buffer,
                ..Default::default()
            }),
            ..Default::default()
        };
        dx.make_graph_with_options(width, HEIGHT, &options).unwrap()
    };
    let own = make(WIDTH, Some(ZBufferBitDepth::Bit16));
    let shared = make(WIDTH, None);
    let none = make(WIDTH + 1, None);
    // 画面は最も手前、専用のZバッファは最も奥にする。
    fill_z_buffer(&dx, ALL, 0.0).unwrap();
    dx.set_use_z_buffer_flag(true);
    // 画面のZバッファを使う画像だけで、描かれない。Zバッファがなければ、比べずに描く。
    for (target, drawn) in [(&own, true), (&shared, false), (&none, true)] {
        dx.set_draw_screen(target).unwrap();
        clear(&dx, BACK);
        if !drawn {
            fill_z_buffer(&dx, ALL, 0.0).unwrap();
        }
        dx.draw_graph(0, 0, &graph, false).unwrap();
        let image = read_back_graph(&dx, target, 0).unwrap();
        assert_eq!(image.pixel(0, 0), if drawn { RED } else { BACK });
    }

    // 画面のZバッファを使う描画をためたまま画面の大きさを変えても、呼んだときのZバッファで比べる。
    dx.set_draw_screen(&shared).unwrap();
    clear(&dx, BACK);
    fill_z_buffer(&dx, ALL, 0.0).unwrap();
    dx.draw_graph(0, 0, &graph, false).unwrap();
    dx.set_graph_mode(WIDTH * 2, HEIGHT * 2).unwrap();
    let image = read_back_graph(&dx, &shared, 0).unwrap();
    assert_eq!(image.pixel(0, 0), BACK);

    // Zバッファの画像を替えたときも同じ。
    dx.set_draw_z_buffer(Some(&own)).unwrap();
    clear(&dx, BACK);
    fill_z_buffer(&dx, ALL, 0.0).unwrap();
    dx.draw_graph(0, 0, &graph, false).unwrap();
    dx.set_draw_z_buffer(None).unwrap();
    dx.draw_graph(1, 0, &graph, false).unwrap();
    let image = read_back_graph(&dx, &shared, 0).unwrap();
    assert_eq!((image.pixel(0, 0), image.pixel(1, 0)), (BACK, RED));

    // 設定は、描画先を替えても残る。
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert!(dx.use_z_buffer_flag());
    dx.end().unwrap();
}

#[test]
fn ポリゴンのz値を画素ごとに比べる() {
    let _lock = common::lock();
    for reversed in [false, true] {
        let dx = builder().use_reversed_z(reversed).init().unwrap();
        let red = opaque_graph(&dx, 1, &[RED]);
        let green = opaque_graph(&dx, 1, &[GREEN]);
        set_ortho_camera(&dx);
        clear(&dx, BACK);
        // 2D用の設定は使わない。
        dx.set_z_buffer_cmp_type(CmpType::Never);
        dx.set_use_z_buffer_3d(true);
        dx.set_write_z_buffer_3d(true);
        dx.set_z_buffer_cmp_type_3d(CmpType::LessEqual);
        // 奥行きが、左から右へ0から64まで増える。画素(x, y)では`x + 0.5`になる。
        draw_ortho(&dx, ALL, (0.0, 64.0), &red);
        let values = z_values(&dx);
        for x in 0..WIDTH {
            let z = (f64::from(x) + 0.5) / 100.0;
            let expected = 65535.0 * if reversed { 1.0 - z } else { z };
            let actual = f64::from(values[(5 * WIDTH + x) as usize]);
            // 0.6段階の変換の誤差と、`f32`の補間の誤差。
            assert!((actual - expected).abs() < 0.65, "{actual} != {expected}");
        }
        // 奥行きが30の面は、それより奥の画素だけで手前になる。
        dx.set_write_z_buffer_3d(false);
        draw_ortho(&dx, Rect::new(0, 0, 64, 10), (30.0, 30.0), &green);
        // 奥にずらすと、交わる位置が動く。5は、16ビットの値で3276.75に当たる。
        dx.set_z_bias_3d(3277);
        draw_ortho(&dx, Rect::new(0, 10, 64, 20), (30.0, 30.0), &green);
        dx.set_z_bias_3d(0);
        dx.set_z_buffer_cmp_type_3d(CmpType::Greater);
        draw_ortho(&dx, Rect::new(0, 20, 64, 30), (30.0, 30.0), &green);
        // 手前と奥のクリップ面の外側は、映らない。
        dx.set_use_z_buffer_3d(false);
        draw_ortho(&dx, Rect::new(0, 30, 64, 35), (-32.0, 32.0), &green);
        draw_ortho(&dx, Rect::new(0, 35, 64, 40), (68.0, 132.0), &green);
        assert_pixels(&screen(&dx), |x, y| {
            let front = match y {
                0..10 => x >= 30,
                10..20 => x >= 35,
                20..30 => x < 30,
                30..35 => x >= 32,
                35..40 => x < 32,
                _ => false,
            };
            if front { GREEN } else { RED }
        });
        dx.end().unwrap();
    }
}

#[test]
fn 逆zでは遠くの前後を区別できる() {
    let _lock = common::lock();
    for reversed in [false, true] {
        let dx = builder()
            .use_reversed_z(reversed)
            .z_buffer_bit_depth(ZBufferBitDepth::Bit32)
            .init()
            .unwrap();
        let graphs = [RED, GREEN].map(|pixel| opaque_graph(&dx, 1, &[pixel]));
        set_perspective_camera(&dx, 1.0, 1_000_000.0);
        // カメラの関数が扱うZ座標は、逆Zでも、手前が0、奥が1である。
        let near = dx.conv_world_pos_to_screen_pos(v(0.0, 0.0, 1.0)).unwrap();
        let far = dx
            .conv_world_pos_to_screen_pos(v(0.0, 0.0, 1_000_000.0))
            .unwrap();
        assert!(near.z.abs() < 1e-9 && (far.z - 1.0).abs() < 1e-9);
        assert!(dx.check_camera_view_clip_dir(v(0.0, 0.0, 0.5)).back);
        assert!(dx.check_camera_view_clip_dir(v(0.0, 0.0, 2e6)).front);
        assert_eq!(dx.transform_to_projection_matrix().m[3][2], {
            // 左手座標系の透視投影の、`-near * far / (far - near)`。
            -1_000_000.0 / 999_999.0
        });

        dx.set_use_z_buffer_flag(true);
        dx.set_write_z_buffer_flag(true);
        dx.set_z_buffer_cmp_type(CmpType::Less);
        // 行列で設定した射影でも、同じ結果になる。
        dx.set_transform_to_projection(dx.transform_to_projection_matrix())
            .unwrap();
        let draw = |z: f64, graph: &Graph| {
            let (x, y) = (z * 2.0, z);
            let corners = [v(-x, y, z), v(x, y, z), v(-x, -y, z), v(x, -y, z)];
            draw_quad_uv(&dx, corners, [0.0, 0.0, 1.0, 1.0], graph, false);
        };
        let [red, green] = &graphs;
        // 奥を先に描く。通常のZでは差が`f32`の精度より小さく、手前と区別できない。
        clear(&dx, BACK);
        draw(100_010.0, red);
        draw(100_000.0, green);
        let expected = if reversed { GREEN } else { RED };
        assert_pixels(&screen(&dx), |_, _| expected);
        // 手前を先に描くと、奥は描かれない。
        clear(&dx, BACK);
        draw(100_000.0, green);
        draw(100_010.0, red);
        assert_pixels(&screen(&dx), |_, _| GREEN);
        dx.end().unwrap();
    }
}

#[test]
fn カメラの設定どおりの位置に描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 1, &[RED]);
    // 既定のカメラでは、z = 0の面の座標が画素の位置になる。Y座標は下端が0である。
    let quad = |left, bottom, right, top, z| {
        let corners = [
            v(left, top, z),
            v(right, top, z),
            v(left, bottom, z),
            v(right, bottom, z),
        ];
        draw_quad_uv(&dx, corners, [0.0, 0.0, 1.0, 1.0], &graph, false);
    };
    let check = |rect: Rect| {
        assert_pixels(
            &screen(&dx),
            |x, y| {
                if inside(rect, x, y) { RED } else { BACK }
            },
        );
        clear(&dx, BACK);
    };
    clear(&dx, BACK);
    quad(10.25, 5.25, 30.25, 20.25, 0.0);
    check(Rect::new(10, 28, 30, 43));

    // 画面の座標は、縦の視野角が90度なら`(32 + 24 * x / z, 24 - 24 * y / z)`になる。
    set_perspective_camera(&dx, 1.0, 100.0);
    quad(-10.0, -10.0, 5.0, 5.0, 20.0);
    check(Rect::new(20, 18, 38, 36));
    // 画面の中心と拡大率。描く範囲の外には描かない。
    dx.set_camera_screen_center(20.0, 30.0).unwrap();
    dx.set_draw_3d_scale(0.5).unwrap();
    quad(-10.0, -10.0, 5.0, 5.0, 20.0);
    check(Rect::new(14, 27, 23, 36));
    dx.set_draw_area(Rect::new(16, 0, 60, 35));
    quad(-10.0, -10.0, 5.0, 5.0, 20.0);
    dx.set_draw_area_full();
    check(Rect::new(16, 27, 23, 35));

    // 原点から遠くても、視点からの位置で決まる。`f32`では、この座標の刻みは8になる。
    dx.set_def_transform_matrix().unwrap();
    dx.set_draw_3d_scale(1.0).unwrap();
    let far = 100_000_000.0;
    set_perspective_camera(&dx, 1.0, 100.0);
    dx.set_camera_position_and_target_up_vec_y(v(far, 0.0, far), v(far, 0.0, far + 1.0))
        .unwrap();
    quad(far - 10.0, -10.0, far + 5.0, 5.0, far + 20.0);
    check(Rect::new(20, 18, 38, 36));
    dx.end().unwrap();
}

/// 左から右へ、距離が0から64まで増えるときの、元の色が残る割合。
type Rest = fn(f64) -> f64;

#[test]
fn 奥行きによるフォグ() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let source = [200, 40, 120, 255];
    let source_color = [200.0, 40.0, 120.0];
    let graph = opaque_graph(&dx, 1, &[source]);
    set_ortho_camera(&dx);
    clear(&dx, BACK);
    dx.set_fog_color(20, 230, 90);
    let fog_color = [20.0, 230.0, 90.0];

    // 使わなければ、色を変えない。
    draw_ortho(&dx, ALL, (0.0, 64.0), &graph);
    assert_pixels(&screen(&dx), |_, _| source);

    dx.set_fog_enable(true);
    dx.set_fog_start_end(10.0, 50.0).unwrap();
    dx.set_fog_density(0.03).unwrap();
    // 垂直フォグの設定は使わない。
    dx.set_vertical_fog_mode(FogMode::Exp);
    dx.set_vertical_fog_density(0.0, 100.0).unwrap();
    let cases: [(FogMode, Rest); 3] = [
        (FogMode::Linear, |z| (50.0 - z) / 40.0),
        (FogMode::Exp, |z| (-z * 0.03).exp()),
        (FogMode::Exp2, |z| (-(z * 0.03) * (z * 0.03)).exp()),
    ];
    for (mode, rest) in cases {
        dx.set_fog_mode(mode);
        draw_ortho(&dx, ALL, (0.0, 64.0), &graph);
        let image = screen(&dx);
        for x in 0..WIDTH {
            let z = f64::from(x) + 0.5;
            let expected = mix(source_color, fog_color, rest(z));
            assert_color(image.pixel(x, 20), expected, &format!("{mode:?} {x}"));
        }
        // 半端な色が出ていることも確かめる。
        assert_ne!(image.pixel(30, 20), source);
    }

    // 始まりを終わりより遠くすると、近いほど濃い。
    dx.set_fog_mode(FogMode::Linear);
    dx.set_fog_start_end(50.0, 10.0).unwrap();
    draw_ortho(&dx, ALL, (0.0, 64.0), &graph);
    let image = screen(&dx);
    for x in 0..WIDTH {
        let z = f64::from(x) + 0.5;
        let expected = mix(source_color, fog_color, (z - 10.0) / 40.0);
        assert_color(image.pixel(x, 20), expected, &x.to_string());
    }
    dx.end().unwrap();
}

#[test]
fn 大きなポリゴンでもフォグを画素ごとに計算する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 1, &[WHITE]);
    set_perspective_camera(&dx, 1.0, 1000.0);
    clear(&dx, BACK);
    dx.set_fog_enable(true);
    dx.set_fog_mode(FogMode::Exp);
    dx.set_fog_color(0, 0, 0);
    dx.set_fog_density(0.02).unwrap();
    // 視点より10だけ低い床。画面のY座標は`24 + 24 * 10 / z`なので、奥行きは`240 / (y - 24)`になる。
    let corners = [
        v(-2000.0, -10.0, 900.0),
        v(2000.0, -10.0, 900.0),
        v(-2000.0, -10.0, 2.0),
        v(2000.0, -10.0, 2.0),
    ];
    draw_quad_uv(&dx, corners, [0.0, 0.0, 1.0, 1.0], &graph, false);
    let image = screen(&dx);
    for y in 25..HEIGHT {
        let z = 240.0 / (f64::from(y) + 0.5 - 24.0);
        let expected = [255.0 * (-z * 0.02).exp(); 3];
        for x in [0, 31, 63] {
            assert_color(image.pixel(x, y), expected, &format!("({x}, {y})"));
        }
    }
    dx.end().unwrap();
}

#[test]
fn 高さによるフォグ() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let source = [200, 40, 120, 255];
    let source_color = [200.0, 40.0, 120.0];
    let graph = opaque_graph(&dx, 1, &[source]);
    set_ortho_camera(&dx);
    clear(&dx, BACK);
    dx.set_vertical_fog_color(20, 230, 90);
    let fog_color = [20.0, 230.0, 90.0];
    dx.set_vertical_fog_enable(true);
    // 奥行きによるフォグの設定は使わない。
    dx.set_fog_start_end(-2.0, -1.0).unwrap();

    // 画素のワールド座標のY座標は、`24 - (y + 0.5)`で、-23.5から23.5までになる。
    let check = |context: &str, rest: &dyn Fn(f64) -> f64| {
        draw_ortho(&dx, ALL, (0.0, 64.0), &graph);
        let image = screen(&dx);
        for y in 0..HEIGHT {
            let height = 23.5 - f64::from(y);
            let expected = mix(source_color, fog_color, rest(height));
            for x in [0, 63] {
                assert_color(image.pixel(x, y), expected, &format!("{context} {height}"));
            }
        }
    };
    dx.set_vertical_fog_start_end(-10.0, 15.0).unwrap();
    check("上ほど濃い", &|y| (15.0 - y) / 25.0);
    dx.set_vertical_fog_start_end(15.0, -10.0).unwrap();
    check("下ほど濃い", &|y| (y + 10.0) / 25.0);

    for density in [0.05, -0.05] {
        dx.set_vertical_fog_density(5.0, density as f32).unwrap();
        // 密度が正なら始まりより低いところ、負なら高いところだけにかかる。
        let distance = move |y: f64| {
            let distance = if density > 0.0 { 5.0 - y } else { y - 5.0 };
            distance.max(0.0) * 0.05
        };
        dx.set_vertical_fog_mode(FogMode::Exp);
        check("Exp", &|y| (-distance(y)).exp());
        dx.set_vertical_fog_mode(FogMode::Exp2);
        check("Exp2", &|y| (-distance(y) * distance(y)).exp());
    }

    // 高さは、カメラの位置によらず、ワールド座標で決まる。
    dx.set_vertical_fog_mode(FogMode::Linear);
    dx.set_vertical_fog_start_end(1000.0, 1010.0).unwrap();
    dx.set_camera_position_and_target_up_vec_y(v(0.0, 1000.0, -5.0), v(0.0, 1000.0, 1.0))
        .unwrap();
    let corners = [
        v(-32.0, 1024.0, 1.0),
        v(32.0, 1024.0, 1.0),
        v(-32.0, 976.0, 1.0),
        v(32.0, 976.0, 1.0),
    ];
    draw_quad_uv(&dx, corners, [0.0, 0.0, 1.0, 1.0], &graph, false);
    let image = screen(&dx);
    for y in 0..HEIGHT {
        let height = 23.5 - f64::from(y);
        let expected = mix(source_color, fog_color, 1.0 - height / 10.0);
        assert_color(image.pixel(10, y), expected, &height.to_string());
    }
    dx.end().unwrap();
}

#[test]
fn フォグとほかの色の計算の順序() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx.set_fog_enable(true);
    dx.set_fog_color(200, 0, 40);
    // 奥行きが10の面では、元の色が0.75だけ残る。
    dx.set_fog_start_end(0.0, 40.0).unwrap();
    let draw_with = |graph: &Graph, trans, diffuse| {
        clear(&dx, [0, 0, 0, 255]);
        let corners = [
            ortho(0.0, 0.0, 10.0),
            ortho(64.0, 0.0, 10.0),
            ortho(0.0, 48.0, 10.0),
            ortho(64.0, 48.0, 10.0),
        ];
        draw_quad_color(&dx, corners, [0.0, 0.0, 1.0, 1.0], graph, trans, diffuse);
        screen(&dx).pixel(30, 10)
    };
    let draw = |graph: &Graph, trans| draw_with(graph, trans, WHITE);
    let opaque = opaque_graph(&dx, 1, &[[100, 60, 20, 255]]);

    // 高さによるフォグは、奥行きによるフォグの後にかける。すべての高さで、元の色が約0.5だけ残る。
    dx.set_vertical_fog_enable(true);
    dx.set_vertical_fog_color(0, 100, 0);
    dx.set_vertical_fog_start_end(-1e6, 1e6).unwrap();
    let first = mix([100.0, 60.0, 20.0], [200.0, 0.0, 40.0], 0.75);
    let second = mix(first, [0.0, 100.0, 0.0], 0.5);
    assert_color(draw(&opaque, false), second, "2つのフォグ");
    dx.set_vertical_fog_enable(false);

    // 足す色は、フォグの後に足す。
    dx.set_draw_add_color(30, -20, 50);
    let added = [first[0] + 30.0, first[1] - 20.0, first[2] + 50.0];
    assert_color(draw(&opaque, false), added, "足す色");
    dx.set_draw_add_color(0, 0, 0);

    // 4倍にするのは、フォグの前である。フォグには、範囲を超えた明るさも使う。
    dx.set_draw_blend_mode(BlendMode::AddX4, 255);
    let multiplied = mix([400.0, 240.0, 80.0], [200.0, 0.0, 40.0], 0.75);
    assert_color(draw(&opaque, false), multiplied, "4倍");
    dx.set_draw_blend_mode(BlendMode::NoBlend, 0);

    // アルファが小さいほど白に近付けるのも、フォグの前である。
    let quarter = alpha_graph(&dx, 1, &[[100, 60, 20, 51]]);
    dx.set_draw_blend_mode(BlendMode::MulAlpha, 255);
    let whitened = [100.0, 60.0, 20.0].map(|value| 255.0 + (value - 255.0) * 0.2);
    let expected = mix(whitened, [200.0, 0.0, 40.0], 0.75);
    clear(&dx, WHITE);
    draw_full(&dx, [0.0, 0.0, 1.0, 1.0], &quarter, true);
    assert_color(screen(&dx).pixel(30, 10), expected, "乗算");
    dx.set_draw_blend_mode(BlendMode::NoBlend, 0);

    // 頂点の色は、フォグの前に掛ける。
    let white = opaque_graph(&dx, 1, &[WHITE]);
    let actual = draw_with(&white, false, [100, 60, 20, 255]);
    assert_color(actual, first, "頂点の色");

    // アルファテストには影響しない。
    let half = alpha_graph(&dx, 1, &[[100, 60, 20, 128]]);
    dx.set_draw_alpha_test(Some((CmpType::Greater, 128)));
    assert_eq!(draw(&half, true), [0, 0, 0, 255]);
    dx.set_draw_alpha_test(Some((CmpType::GreaterEqual, 128)));
    let alpha = 128.0 / 255.0;
    let blended = first.map(|value| value * alpha);
    assert_color(draw(&half, true), blended, "アルファ");
    dx.set_draw_alpha_test(None);

    // アルファが掛かった画像では、フォグの色にも同じアルファを掛ける。透明な画素には、フォグの色が出ない。
    dx.set_draw_blend_mode(BlendMode::PmaAlpha, 255);
    let premultiplied = alpha_graph(&dx, 1, &[[50, 30, 10, 128]]);
    let expected = mix([50.0, 30.0, 10.0], [200.0 * alpha, 0.0, 40.0 * alpha], 0.75);
    assert_color(draw(&premultiplied, true), expected, "乗算済み");
    // 頂点の不透明度は、フォグの色と足す色にも掛ける。
    let actual = draw_with(&premultiplied, true, [255, 255, 255, 128]);
    assert_color(actual, expected.map(|value| value * alpha), "不透明度");
    dx.set_draw_add_color(100, 0, 0);
    let actual = draw_with(&premultiplied, true, [255, 255, 255, 128]);
    let added = [expected[0] + 100.0 * alpha, expected[1], expected[2]];
    assert_color(actual, added.map(|value| value * alpha), "乗算済みで足す色");
    dx.set_draw_add_color(0, 0, 0);
    let transparent = alpha_graph(&dx, 1, &[[0, 0, 0, 0]]);
    assert_eq!(draw(&transparent, true), [0, 0, 0, 255]);
    // 透過を無効にすると、アルファのない画像と同じになる。
    let expected = mix([50.0, 30.0, 10.0], [200.0, 0.0, 40.0], 0.75);
    assert_color(draw(&premultiplied, false), expected, "乗算済みで不透明");
    dx.end().unwrap();
}

#[test]
fn 向きによってポリゴンを描かない() {
    let _lock = common::lock();
    for reversed in [false, true] {
        let dx = builder().use_reversed_z(reversed).init().unwrap();
        let graph = opaque_graph(&dx, 1, &[RED]);
        set_ortho_camera(&dx);
        let vertex = |x, y| (ortho(x, y, 10.0), [0.0, 0.0], color(WHITE));
        // 左側に右回り(左上、右上、左下)、右側に左回りの三角形を置く。
        let right_handed = [vertex(0.0, 0.0), vertex(30.0, 0.0), vertex(0.0, 40.0)];
        let left_handed = [vertex(32.0, 0.0), vertex(32.0, 40.0), vertex(62.0, 0.0)];
        for (culling, right, left) in [
            (Culling::None, true, true),
            (Culling::Left, true, false),
            (Culling::Right, false, true),
        ] {
            clear(&dx, BACK);
            dx.set_use_back_culling(culling);
            draw_polygon_3d(&dx, &right_handed, &graph, false).unwrap();
            draw_polygon_3d(&dx, &left_handed, &graph, false).unwrap();
            let image = screen(&dx);
            let drawn = |x| image.pixel(x, 5) == RED;
            assert_eq!((drawn(5), drawn(37)), (right, left), "{culling:?}");
        }
        dx.end().unwrap();
    }
}

/// 画素ごとに違う、4×4の画像の画素。
fn pattern() -> Vec<Rgba> {
    (0..16)
        .map(|i| [i * 15 + 10, 255 - i * 7, i * 3, 255])
        .collect()
}

/// `set_ortho_camera`のときに、画面の全体に、画像の`uv`の範囲を貼る。
fn draw_full(dx: &Dx, uv: [f32; 4], graph: &Graph, trans: bool) {
    let corners = [
        ortho(0.0, 0.0, 10.0),
        ortho(64.0, 0.0, 10.0),
        ortho(0.0, 48.0, 10.0),
        ortho(64.0, 48.0, 10.0),
    ];
    draw_quad_uv(dx, corners, uv, graph, trans);
}

#[test]
fn 範囲の外の画像の座標() {
    use TextureAddressMode::*;

    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let pixels = pattern();
    let graph = alpha_graph(&dx, 4, &pixels);
    set_ortho_camera(&dx);
    // 4×4の画像を、縦横とも、-2枚目から2枚目の途中まで並べる。1つの画素が4画素に広がる。
    let texel = |mode, position: u32| {
        let index = (position / 4) as i32 - 8;
        match mode {
            Wrap => Some(index.rem_euclid(4)),
            Mirror => {
                let index = index.rem_euclid(8);
                Some(if index < 4 { index } else { 7 - index })
            }
            Clamp => Some(index.clamp(0, 3)),
            Border => Some(index).filter(|index| (0..4).contains(index)),
        }
    };
    let modes = [Wrap, Mirror, Clamp, Border];
    let uv = [-2.0, -2.0, 2.0, 1.0];
    let check = |mode_u, mode_v, trans| {
        clear(&dx, BACK);
        draw_full(&dx, uv, &graph, trans);
        assert_pixels(&screen(&dx), |x, y| {
            match (texel(mode_u, x), texel(mode_v, y)) {
                (Some(x), Some(y)) => pixels[(y * 4 + x) as usize],
                _ if trans => BACK,
                _ => [0, 0, 0, 255],
            }
        });
    };
    // 既定では、端の画素を引き伸ばす。
    check(Clamp, Clamp, true);
    for mode_u in modes {
        for mode_v in modes {
            dx.set_texture_address_mode_uv(mode_u, mode_v, Some(0))
                .unwrap();
            check(mode_u, mode_v, true);
        }
    }
    check(Border, Border, false);
    // ほかの番号の設定は使わない。
    dx.set_texture_address_mode(Wrap, Some(1)).unwrap();
    check(Border, Border, true);
    dx.set_texture_address_mode(Mirror, None).unwrap();
    check(Mirror, Mirror, true);
    dx.end().unwrap();
}

#[test]
fn 画像の座標を変換する() {
    let _lock = common::lock();
    let dx = builder().graph_mode(48, 48).init().unwrap();
    let pixels = pattern();
    let graph = opaque_graph(&dx, 4, &pixels);
    set_ortho_camera(&dx);
    dx.set_texture_address_mode(TextureAddressMode::Wrap, None)
        .unwrap();
    // 1つの画素が12画素に広がる。`source`は、画像の画素の番号を、変換前の番号から求める。
    let check = |context: &str, source: &dyn Fn(f64, f64) -> (f64, f64)| {
        let corners = [
            v(-24.0, 24.0, 10.0),
            v(24.0, 24.0, 10.0),
            v(-24.0, -24.0, 10.0),
            v(24.0, -24.0, 10.0),
        ];
        clear(&dx, BACK);
        draw_quad_uv(&dx, corners, [0.0, 0.0, 1.0, 1.0], &graph, false);
        let image = screen(&dx);
        for y in 0..48 {
            for x in 0..48 {
                let center = |value: u32| (f64::from(value) + 0.5) / 48.0;
                let (u, v) = source(center(x), center(y));
                let index = |value: f64| (value * 4.0).floor().rem_euclid(4.0) as usize;
                let expected = pixels[index(v) * 4 + index(u)];
                assert_eq!(image.pixel(x, y), expected, "{context} ({x}, {y})");
            }
        }
    };
    let set = |translation: [f32; 2], scale: [f32; 2], center: [f32; 2], rotation| {
        let float2 = |[u, v]: [f32; 2]| Float2::new(u, v);
        dx.set_texture_address_transform(
            float2(translation),
            float2(scale),
            float2(center),
            rotation,
        )
        .unwrap();
    };
    let (zero, one) = ([0.0; 2], [1.0; 2]);
    check("変換しない", &|u, v| (u, v));
    // 失敗したときは、何も変えない。
    let mut invalid = Matrix::translation(Vector::new(0.5, 0.5, 0.0));
    invalid.m[2][3] = f32::NAN;
    assert_invalid(dx.set_texture_address_transform_matrix(invalid), "matrix");
    check("失敗", &|u, v| (u, v));
    set([0.25, -0.5], one, zero, 0.0);
    check("平行移動", &|u, v| (u + 0.25, v - 0.5));
    set(zero, [2.0, 0.5], zero, 0.0);
    check("拡大", &|u, v| (u * 2.0, v * 0.5));
    // 90度の回転では、(u, v)が(-v, u)に移る。
    let quarter = std::f32::consts::FRAC_PI_2;
    set(zero, one, zero, quarter);
    check("回転", &|u, v| (-v, u));
    set(zero, one, [0.25, 0.0], quarter);
    check("中心を決めた回転", &|u, v| (0.25 - v, u - 0.25));
    // 回転、平行移動、拡大の順に行う。
    set([0.25, 0.5], [2.0, 3.0], [0.25, 0.0], quarter);
    check("組み合わせ", &|u, v| {
        ((0.5 - v) * 2.0, (u + 0.25) * 3.0)
    });

    // 行列の3行目と4行目を、どちらも足す。
    let mut matrix = Matrix::scaling(Vector::new(2.0, 1.0, 9.0));
    matrix.m[0][1] = 1.0;
    matrix.m[1][0] = 3.0;
    matrix.m[2] = [0.25, 0.5, 9.0, 9.0];
    // 画素の境目が画素の中心に重ならないように、少しずらす。
    matrix.m[3] = [0.5, 0.51, 9.0, 9.0];
    dx.set_texture_address_transform_matrix(matrix).unwrap();
    check("行列", &|u, v| (u * 2.0 + v * 3.0 + 0.75, u + v + 1.01));
    dx.reset_texture_address_transform();
    check("元に戻す", &|u, v| (u, v));
    dx.end().unwrap();
}

#[test]
fn 続けて描いたポリゴンを設定ごとに描き分ける() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 1, &[RED]);
    set_ortho_camera(&dx);
    let quad = |x| draw_ortho(&dx, Rect::new(x, 0, x + 1, 1), (10.0, 10.0), &graph);
    let draw_2d = |x| dx.draw_graph(x, 0, &graph, false).unwrap();
    dx.set_fog_start_end(0.0, 10.0).unwrap();
    dx.set_vertical_fog_start_end(-2.0, -1.0).unwrap();
    dx.set_fog_color(0, 0, 255);

    dx.screen_flip().unwrap();
    clear(&dx, BACK);
    quad(0);
    quad(1);
    // カメラの位置だけを変えても、まとめられる。
    dx.set_camera_position_and_target_up_vec_y(v(1.0, 0.0, 0.0), v(1.0, 0.0, 1.0))
        .unwrap();
    quad(3);
    set_ortho_camera(&dx);
    draw_2d(3);
    dx.set_fog_enable(true);
    quad(4);
    dx.set_fog_color(0, 255, 0);
    quad(5);
    dx.set_vertical_fog_enable(true);
    quad(6);
    dx.screen_flip().unwrap();
    assert_eq!(dx.draw_call_count(), 5);
    let expected = [RED, RED, RED, RED, [0, 0, 255, 255], GREEN, WHITE];
    assert_pixels(&screen(&dx), |x, y| match expected.get(x as usize) {
        Some(&color) if y == 0 => color,
        _ => BACK,
    });
    dx.end().unwrap();
}

#[test]
fn ポリゴンの画像を補間する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 2, &[[0, 0, 0, 255], [255, 255, 255, 255]]);
    set_ortho_camera(&dx);
    // 2画素の画像を、64画素に広げる。
    draw_full(&dx, [0.0, 0.0, 1.0, 1.0], &graph, false);
    let image = screen(&dx);
    assert_eq!(
        (image.pixel(31, 9), image.pixel(32, 9)),
        ([0, 0, 0, 255], WHITE)
    );
    dx.set_draw_mode(DrawMode::Bilinear);
    draw_full(&dx, [0.0, 0.0, 1.0, 1.0], &graph, false);
    let image = screen(&dx);
    // 画像の画素の中心は16と48で、その間を比で分ける。
    let quarter = image.pixel(24, 9)[0];
    assert!((60..=75).contains(&quarter), "{quarter}");
    dx.end().unwrap();
}

#[test]
fn ポリゴンの画像の座標はテクスチャの全体を基準にする() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let pixels = pattern();
    let graph = opaque_graph(&dx, 4, &pixels);
    let part = dx.derivation_graph(&graph, Rect::new(1, 2, 3, 4)).unwrap();
    set_ortho_camera(&dx);
    // 原典の3D描画は、一部を使う画像でも、頂点の座標をそのままテクスチャの座標に使う。
    draw_full(&dx, [0.0, 0.0, 1.0, 1.0], &part, false);
    assert_pixels(&screen(&dx), |x, y| pixels[(y / 12 * 4 + x / 16) as usize]);
    dx.end().unwrap();
}

#[test]
fn ポリゴンに使えない画像() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let target = dx.make_screen(4, 4, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    let vertex = (v(0.0, 0.0, 0.0), [0.0; 2], color(WHITE));
    assert_eq!(
        draw_polygon_3d(&dx, &[vertex; 3], &target, false),
        Err(Error::Graphics(GraphicsError::DrawScreenInUse))
    );
    let options = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    let cube = dx.make_graph_with_options(4, 4, &options).unwrap();
    assert_invalid(draw_polygon_3d(&dx, &[vertex; 3], &cube, false), "graph");
    dx.end().unwrap();
}
