//! カメラと3Dの座標変換の試験。
//!
//! 期待値は、手計算か、原典のカメラと行列の関数を単体でコンパイルして得た値から決めている。

#![cfg(windows)]

mod common;

use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_4, PI};

use dxrust::{
    CameraClip,
    CoreError,
    DrawScreen,
    Dx,
    Error,
    Matrix,
    MatrixD,
    Rect,
    Vector,
    VectorD,
    math::Matrix4,
};

/// 許す誤差。`f64`の数十回の演算で生じる誤差(1回につき約1e-16)より十分に大きい、値に対する比。
const TOLERANCE: f64 = 1e-13;

fn v(x: f64, y: f64, z: f64) -> VectorD {
    VectorD::new(x, y, z)
}

/// 画面を640×480として初期化する。カメラは、ウィンドウと描画を使わない設定でも同じように動く。
fn init() -> Dx {
    init_with_size(640, 480)
}

fn init_with_size(width: u32, height: u32) -> Dx {
    common::builder()
        .graph_mode(width, height)
        .not_win(true)
        .init()
        .unwrap()
}

/// 原点からZ軸の正の向きを向く、縦の視野角が90度のカメラにする。
///
/// 画面の座標は`(320 + 240 * x / z, 240 - 240 * y / z)`になる。
fn set_simple_camera(dx: &Dx, near: f64, far: f64) {
    dx.set_camera_position_and_target_up_vec_y(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0))
        .unwrap();
    dx.set_camera_near_far(near, far).unwrap();
    dx.setup_camera_perspective(FRAC_PI_2).unwrap();
}

#[track_caller]
fn assert_near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= TOLERANCE * expected.abs().max(1.0),
        "{actual} != {expected}"
    );
}

#[track_caller]
fn assert_vector(actual: VectorD, expected: VectorD) {
    let limit = TOLERANCE * expected.size().max(1.0);
    assert!(
        (actual - expected).size() <= limit,
        "{actual:?} != {expected:?}"
    );
}

#[track_caller]
fn assert_matrix(actual: MatrixD, expected: [[f64; 4]; 4]) {
    for row in 0..4 {
        for column in 0..4 {
            let (a, e) = (actual.m[row][column], expected[row][column]);
            assert!(
                (a - e).abs() <= TOLERANCE * e.abs().max(1.0),
                "m[{row}][{column}]: {a} != {e}"
            );
        }
    }
}

/// `InvalidArgument`の引数の名前を返す。
#[track_caller]
fn invalid_name(result: Result<(), Error>) -> &'static str {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => name,
        other => panic!("InvalidArgumentにならない: {other:?}"),
    }
}

/// 設定に失敗したときに変わっていないことを確かめるための、すべての状態。
fn state(dx: &Dx) -> (Vec<MatrixD>, Vec<VectorD>, Vec<f64>) {
    let (center_x, center_y) = dx.camera_screen_center();
    (
        vec![
            dx.transform_to_world_matrix(),
            dx.transform_to_view_matrix(),
            dx.transform_to_projection_matrix(),
            dx.transform_to_viewport_matrix(),
            dx.camera_billboard_matrix(),
        ],
        vec![
            dx.camera_position(),
            dx.camera_target(),
            dx.camera_right_vector(),
            dx.camera_up_vector(),
            dx.camera_front_vector(),
        ],
        vec![
            dx.camera_angle_v_rotate(),
            dx.camera_angle_h_rotate(),
            dx.camera_angle_t_rotate(),
            dx.camera_near(),
            dx.camera_far(),
            dx.camera_fov(),
            dx.camera_size(),
            dx.camera_dot_aspect(),
            center_x,
            center_y,
        ],
    )
}

/// 右、上、正面のベクトルと、それぞれの反対のベクトルを確かめる。
#[track_caller]
fn assert_axes(dx: &Dx, right: VectorD, up: VectorD, front: VectorD) {
    assert_vector(dx.camera_right_vector(), right);
    assert_vector(dx.camera_up_vector(), up);
    assert_vector(dx.camera_front_vector(), front);
    assert_vector(dx.camera_left_vector(), -right);
    assert_vector(dx.camera_down_vector(), -up);
    assert_vector(dx.camera_back_vector(), -front);
}

#[track_caller]
fn assert_angles(dx: &Dx, vertical: f64, horizontal: f64, twist: f64) {
    assert_near(dx.camera_angle_v_rotate(), vertical);
    assert_near(dx.camera_angle_h_rotate(), horizontal);
    assert_near(dx.camera_angle_t_rotate(), twist);
}

mod 既定の状態 {
    use super::*;

    #[track_caller]
    fn assert_default(dx: &Dx, width: f64, height: f64) {
        // 視点は、縦の視野角が60度のとき、z = 0の面の高さheightがちょうど映る距離にある。
        let distance = height / 2.0 * 3.0_f64.sqrt();
        assert_vector(
            dx.camera_position(),
            v(width / 2.0, height / 2.0, -distance),
        );
        assert_vector(
            dx.camera_target(),
            v(width / 2.0, height / 2.0, 1.0 - distance),
        );
        assert_axes(dx, v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0));
        assert_angles(dx, 0.0, 0.0, 0.0);
        assert_near(dx.camera_near(), distance * 0.1);
        assert_near(dx.camera_far(), distance + 20000.0);
        assert_near(dx.camera_fov(), FRAC_PI_3);
        assert_eq!(dx.camera_size(), 1.0);
        assert_eq!(dx.camera_dot_aspect(), 1.0);
        assert_eq!(dx.camera_screen_center(), (width / 2.0, height / 2.0));
        assert_eq!(dx.transform_to_world_matrix(), MatrixD::IDENTITY);

        // z = 0の面は、Y軸が上向きになるほかは、画面と重なる。
        for (x, y) in [(0.0, 0.0), (width, height), (width, 0.0), (10.0, 30.0)] {
            let position = dx.conv_world_pos_to_screen_pos(v(x, y, 0.0)).unwrap();
            assert_near(position.x, x);
            assert_near(position.y, height - y);
        }
    }

    #[test]
    fn 画面とz0の面が重なる() {
        let _lock = common::lock();
        // 奇数の大きさでも、ずれない。
        for (width, height) in [(640, 480), (321, 241)] {
            let dx = init_with_size(width, height);
            assert_default(&dx, width.into(), height.into());
            dx.end().unwrap();
        }
    }

    fn change_all(dx: &Dx) {
        dx.set_transform_to_world(MatrixD::rotation_x(1.0)).unwrap();
        dx.set_camera_position_and_angle(v(1.0, 2.0, 3.0), 0.1, 0.2, 0.3)
            .unwrap();
        dx.set_camera_screen_center(1.0, 2.0).unwrap();
        dx.setup_camera_perspective(1.0).unwrap();
        dx.setup_camera_ortho(5.0).unwrap();
        dx.set_camera_near_far(1.0, 2.0).unwrap();
        dx.set_camera_dot_aspect(2.0).unwrap();
    }

    #[test]
    fn 既定の状態に戻す() {
        let _lock = common::lock();
        let dx = init();
        change_all(&dx);
        dx.set_def_transform_matrix().unwrap();
        assert_default(&dx, 640.0, 480.0);
        dx.end().unwrap();
    }

    #[test]
    fn 画面の大きさを変えると既定の状態に戻る() {
        let _lock = common::lock();
        let dx = common::builder().graph_mode(640, 480).init().unwrap();
        change_all(&dx);
        let before = state(&dx);
        // 同じ大きさなら、何も変わらない。
        dx.set_graph_mode(640, 480).unwrap();
        assert_eq!(state(&dx), before);
        dx.set_graph_mode(320, 200).unwrap();
        assert_default(&dx, 320.0, 200.0);
        dx.end().unwrap();
    }

    #[test]
    fn 描画先を替えると新しい描画先に合わせた既定の状態に戻る() {
        let _lock = common::lock();
        let dx = common::builder().graph_mode(640, 480).init().unwrap();
        let graph = dx.make_screen(300, 200, false).unwrap();
        change_all(&dx);
        let before = state(&dx);
        // 失敗すると、何も変わらない。
        let texture = dx.make_graph(300, 200).unwrap();
        assert!(dx.set_draw_screen(&texture).is_err());
        assert_eq!(state(&dx), before);

        dx.set_draw_screen(&graph).unwrap();
        assert_default(&dx, 300.0, 200.0);
        change_all(&dx);
        dx.set_def_transform_matrix().unwrap();
        assert_default(&dx, 300.0, 200.0);

        // 画像が描画先なら、画面の大きさを変えても戻らない。
        change_all(&dx);
        let before = state(&dx);
        dx.set_graph_mode(320, 200).unwrap();
        assert_eq!(state(&dx), before);
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        assert_default(&dx, 320.0, 200.0);
        // 同じ描画先を設定し直しても戻る。
        change_all(&dx);
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        assert_default(&dx, 320.0, 200.0);
        dx.end().unwrap();
    }

    #[test]
    fn 描画先を替えても戻さない設定では次の設定から大きさに合わせる() {
        let _lock = common::lock();
        let dx = common::builder().graph_mode(640, 480).init().unwrap();
        let graph = dx.make_screen(300, 200, false).unwrap();
        dx.set_use_set_draw_screen_setting_reset(false);
        change_all(&dx);
        let before = state(&dx);
        dx.set_draw_screen(&graph).unwrap();
        assert_eq!(state(&dx), before);

        dx.set_camera_screen_center(10.0, 20.0).unwrap();
        assert_eq!(
            dx.transform_to_viewport_matrix(),
            MatrixD::viewport(10.0, 20.0, 300.0, 200.0)
        );
        // 縦横比は、描画先の比に、設定した比の2を掛けたもの。
        dx.setup_camera_ortho(5.0).unwrap();
        assert_eq!(
            dx.transform_to_projection_matrix(),
            MatrixD::ortho(5.0, 1.0, 2.0, 200.0 / 300.0 * 2.0).unwrap()
        );
        // 画面に戻しても同じ。
        let before = state(&dx);
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        assert_eq!(state(&dx), before);
        dx.set_draw_3d_scale(2.0).unwrap();
        assert_eq!(
            dx.transform_to_viewport_matrix(),
            MatrixD::viewport(10.0, 20.0, 1280.0, 960.0)
        );
        dx.setup_camera_ortho(5.0).unwrap();
        assert_eq!(
            dx.transform_to_projection_matrix(),
            MatrixD::ortho(5.0, 1.0, 2.0, 480.0 / 640.0 * 2.0).unwrap()
        );
        dx.end().unwrap();
    }

    #[test]
    fn 描画画面が320x240になる設定ではその大きさに合わせる() {
        let _lock = common::lock();
        let dx = common::builder()
            .graph_mode(640, 480)
            .emulation_320x240(true)
            .not_win(true)
            .init()
            .unwrap();
        assert_default(&dx, 320.0, 240.0);
        dx.end().unwrap();
    }

    #[test]
    fn 拡大率は戻らない() {
        let _lock = common::lock();
        let dx = common::builder().graph_mode(640, 480).init().unwrap();
        dx.set_draw_3d_scale(2.0).unwrap();
        dx.set_def_transform_matrix().unwrap();
        let viewport = MatrixD::viewport(320.0, 240.0, 1280.0, 960.0);
        assert_eq!(dx.transform_to_viewport_matrix(), viewport);
        dx.set_graph_mode(320, 200).unwrap();
        let viewport = MatrixD::viewport(160.0, 100.0, 640.0, 400.0);
        assert_eq!(dx.transform_to_viewport_matrix(), viewport);
        dx.end().unwrap();
    }
}

mod 位置と向き {
    use super::*;

    #[test]
    fn 視点と注視点から向きを決める() {
        let _lock = common::lock();
        let dx = init();
        let (position, target) = (v(10.0, 20.0, 30.0), v(12.0, 19.0, 32.0));
        dx.set_camera_position_and_target_up_vec_y(position, target)
            .unwrap();
        assert_eq!(dx.camera_position(), position);
        assert_eq!(dx.camera_target(), target);
        // 正面は(2, -1, 2)の向き。右は水平で、上は正面と右の外積。
        let (right, up, front) = (
            v(1.0, 0.0, -1.0) * (1.0 / 2.0_f64.sqrt()),
            v(1.0, 4.0, 1.0) * (1.0 / 18.0_f64.sqrt()),
            v(2.0, -1.0, 2.0) * (1.0 / 3.0),
        );
        assert_axes(&dx, right, up, front);
        assert_angles(&dx, (1.0_f64 / 3.0).asin(), FRAC_PI_4, 0.0);

        // 視点から右に1、上に2、奥に3だけ離れた点のビュー座標。
        let point = position + right + up * 2.0 + front * 3.0;
        assert_vector(dx.conv_world_pos_to_view_pos(point), v(1.0, 2.0, 3.0));
        dx.end().unwrap();
    }

    #[test]
    fn 上の向きを指定する() {
        let _lock = common::lock();
        let dx = init();
        // 正面と垂直でなく、長さが1でない上の向き。垂直な成分はXの負の向き。
        dx.set_camera_position_and_target_and_up_vec(
            v(1.0, 2.0, 3.0),
            v(1.0, 2.0, 8.0),
            v(-7.0, 0.0, 3.0),
        )
        .unwrap();
        assert_axes(&dx, v(0.0, 1.0, 0.0), v(-1.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        assert_angles(&dx, 0.0, 0.0, FRAC_PI_2);
        assert_eq!(dx.camera_target(), v(1.0, 2.0, 8.0));
        dx.end().unwrap();
    }

    #[test]
    fn 角度の向き() {
        let _lock = common::lock();
        let dx = init();
        let position = v(5.0, 6.0, 7.0);
        let (x, y, z) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0));
        for ((vertical, horizontal, twist), (right, up, front)) in [
            ((0.0, 0.0, 0.0), (x, y, z)),
            // 下を向く。
            ((FRAC_PI_2, 0.0, 0.0), (x, z, -y)),
            // 右を向く。
            ((0.0, FRAC_PI_2, 0.0), (-z, y, x)),
            // カメラの上が左を向く。
            ((0.0, 0.0, FRAC_PI_2), (y, -x, z)),
        ] {
            dx.set_camera_position_and_angle(position, vertical, horizontal, twist)
                .unwrap();
            assert_axes(&dx, right, up, front);
            assert_eq!(dx.camera_position(), position);
            assert_vector(dx.camera_target(), position + front);
            assert_vector(dx.conv_world_pos_to_view_pos(position + right), x);
        }
        dx.end().unwrap();
    }

    #[test]
    fn 角度で決めるビュー行列() {
        let _lock = common::lock();
        let dx = init();
        let position = v(4.0, 5.0, -6.0);
        dx.set_camera_position_and_angle(position, 0.3, 4.0, -0.7)
            .unwrap();
        // 縦、横、ひねりの順に、行列の回転と逆の変換になる。
        let expected = MatrixD::translation(-position)
            * MatrixD::rotation_y(-4.0)
            * MatrixD::rotation_x(-0.3)
            * MatrixD::rotation_z(0.7);
        assert_matrix(dx.transform_to_view_matrix(), expected.m);
        // 設定した角度を、範囲を直さずに返す。
        assert_eq!(dx.camera_angle_v_rotate(), 0.3);
        assert_eq!(dx.camera_angle_h_rotate(), 4.0);
        assert_eq!(dx.camera_angle_t_rotate(), -0.7);
        // 逆変換にも、同じ向きを使う。
        let point = v(30.0, -40.0, 50.0);
        let screen = dx.conv_world_pos_to_screen_pos(point).unwrap();
        let restored = dx.conv_screen_pos_to_world_pos(screen).unwrap();
        assert_vector(restored, point);
        dx.end().unwrap();
    }

    #[test]
    fn 向きから角度を求める() {
        let _lock = common::lock();
        let dx = init();
        for ((v_set, h_set, t_set), (vertical, horizontal, twist)) in [
            // 画面の上がY軸の正の側にあれば、縦の角度は直角まで。
            ((0.3, 0.7, 0.2), (0.3, 0.7, 0.2)),
            ((-1.2, -2.5, -1.3), (-1.2, -2.5, -1.3)),
            ((-0.5, 3.0, 1.4), (-0.5, 3.0, 1.4)),
            // 負の側にあれば、縦の角度が直角を超える。
            ((2.5, 0.3, 0.2), (2.5, 0.3, 0.2)),
            ((-2.5, -0.4, -1.0), (-2.5, -0.4, -1.0)),
            // ひねりだけで上下が逆のときも、縦の角度で表す。
            ((0.3, 0.5, PI - 0.2), (PI - 0.3, 0.5 - PI, -0.2)),
            ((-0.3, 0.5, PI - 0.2), (0.3 - PI, 0.5 - PI, -0.2)),
            // 真下と真上では、横の角度を0とする。
            ((FRAC_PI_2, 0.0, 2.0), (FRAC_PI_2, 0.0, 2.0)),
            ((FRAC_PI_2, 0.0, -0.4), (FRAC_PI_2, 0.0, -0.4)),
            ((-FRAC_PI_2, 0.0, 2.0), (-FRAC_PI_2, 0.0, 2.0)),
            ((-FRAC_PI_2, 0.0, -0.4), (-FRAC_PI_2, 0.0, -0.4)),
        ] {
            dx.set_camera_position_and_angle(v(1.0, 2.0, 3.0), v_set, h_set, t_set)
                .unwrap();
            let view = dx.transform_to_view_matrix();
            dx.set_transform_to_view(view).unwrap();
            assert_angles(&dx, vertical, horizontal, twist);
        }
        dx.end().unwrap();
    }

    #[test]
    fn 水平に向いて上下が逆のとき() {
        let _lock = common::lock();
        let dx = init();
        dx.set_camera_position_and_target_and_up_vec(
            v(0.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(0.0, -1.0, 0.0),
        )
        .unwrap();
        // 水平に反対を向いてから、縦に半周する。
        assert_angles(&dx, PI, -FRAC_PI_2, 0.0);
        dx.end().unwrap();
    }

    #[test]
    fn 真上に近い向きの境界() {
        let _lock = common::lock();
        let dx = init();
        // 正面のX成分が1億分の1より小さければ、真下とみなす。
        for (x, horizontal) in [(2e-8, FRAC_PI_2), (0.5e-8, 0.0)] {
            dx.set_camera_position_and_target_and_up_vec(
                v(0.0, 0.0, 0.0),
                v(x, -1.0, 0.0),
                v(0.0, 0.0, 1.0),
            )
            .unwrap();
            assert_near(dx.camera_angle_h_rotate(), horizontal);
            dx.set_camera_position_and_target_and_up_vec(
                v(0.0, 0.0, 0.0),
                v(0.0, -1.0, -x),
                v(0.0, 0.0, 1.0),
            )
            .unwrap();
            // Z軸の負の側を向いていれば、画面の上は横の角度0のときと同じ側にある。
            assert_near(dx.camera_angle_h_rotate(), 0.0);
        }
        dx.end().unwrap();
    }

    #[test]
    fn 設定できない位置と向き() {
        let _lock = common::lock();
        let dx = init();
        let (position, target, up) = (v(1.0, 2.0, 3.0), v(4.0, 6.0, 3.0), v(0.0, 1.0, 0.0));
        dx.set_camera_position_and_target_up_vec_y(position, target)
            .unwrap();
        let before = state(&dx);
        let nan = v(0.0, f64::NAN, 0.0);
        let infinity = v(f64::INFINITY, 0.0, 0.0);

        let up_y = |p, t| invalid_name(dx.set_camera_position_and_target_up_vec_y(p, t));
        assert_eq!(up_y(nan, target), "position");
        assert_eq!(up_y(infinity, target), "position");
        assert_eq!(up_y(position, nan), "target");
        assert_eq!(up_y(position, position), "target");
        assert_eq!(up_y(position, position + up), "target");
        assert_eq!(up_y(position, position - up), "target");

        let with_up = |p, t, u| invalid_name(dx.set_camera_position_and_target_and_up_vec(p, t, u));
        assert_eq!(with_up(nan, target, up), "position");
        assert_eq!(with_up(position, infinity, up), "target");
        assert_eq!(with_up(position, position, up), "target");
        assert_eq!(with_up(position, target, nan), "up");
        assert_eq!(with_up(position, target, v(0.0, 0.0, 0.0)), "up");
        assert_eq!(with_up(position, target, target - position), "up");

        let angle = |p, vertical, horizontal, twist| {
            invalid_name(dx.set_camera_position_and_angle(p, vertical, horizontal, twist))
        };
        assert_eq!(angle(nan, 0.0, 0.0, 0.0), "position");
        assert_eq!(angle(position, f64::NAN, 0.0, 0.0), "vertical");
        assert_eq!(angle(position, 0.0, f64::INFINITY, 0.0), "horizontal");
        assert_eq!(angle(position, 0.0, 0.0, f64::NEG_INFINITY), "twist");
        let huge = v(f64::MAX, 0.0, f64::MAX);
        assert_eq!(
            dx.set_camera_position_and_angle(huge, 0.0, FRAC_PI_4, 0.0),
            Err(Error::Core(CoreError::NotRepresentable {
                value: "ビュー行列"
            }))
        );
        let not_representable = Err(Error::Core(CoreError::NotRepresentable {
            value: "ビュー行列",
        }));
        let max = f64::MAX;
        for (position, target) in [
            (v(max, 0.0, 0.0), v(0.0, 0.0, 1e308)),
            (v(max, 0.0, max), v(0.0, 0.0, 0.0)),
        ] {
            assert_eq!(
                dx.set_camera_position_and_target_up_vec_y(position, target),
                not_representable
            );
            assert_eq!(
                dx.set_camera_position_and_target_and_up_vec(position, target, up),
                not_representable
            );
        }
        assert_eq!(state(&dx), before);

        // 真上は、上の向きを指定すれば設定できる。
        dx.set_camera_position_and_target_and_up_vec(position, position + up, v(0.0, 0.0, -1.0))
            .unwrap();
        assert_axes(&dx, v(1.0, 0.0, 0.0), v(0.0, 0.0, -1.0), v(0.0, 1.0, 0.0));
        dx.end().unwrap();
    }

    #[test]
    fn ビュー行列を設定する() {
        let _lock = common::lock();
        let dx = init();
        let (position, target) = (v(10.0, 20.0, 30.0), v(12.0, 19.0, 32.0));
        let look_at = MatrixD::look_at(position, target, v(0.0, 1.0, 0.0)).unwrap();
        dx.set_transform_to_view(look_at).unwrap();
        assert_eq!(dx.transform_to_view_matrix(), look_at);
        let front = v(2.0, -1.0, 2.0) * (1.0 / 3.0);
        assert_vector(dx.camera_position(), position);
        assert_vector(dx.camera_front_vector(), front);
        assert_vector(dx.camera_target(), position + front);
        assert_vector(
            dx.camera_right_vector(),
            v(1.0, 0.0, -1.0) * (1.0 / 2.0_f64.sqrt()),
        );
        assert_angles(&dx, (1.0_f64 / 3.0).asin(), FRAC_PI_4, 0.0);

        // 拡大を含む行列でも、位置は正しく、向きの長さは1になる。
        dx.set_transform_to_view(look_at * MatrixD::scaling(v(2.0, 3.0, 4.0)))
            .unwrap();
        assert_vector(dx.camera_position(), position);
        let right = v(1.0, 0.0, -1.0) * (1.0 / 2.0_f64.sqrt());
        assert_axes(&dx, right, front.cross(right), front);
        assert_vector(dx.camera_target(), position + front);

        // 4列目の丸め誤差は許す。
        let mut rounded = look_at;
        rounded.m[3][3] = 1.0 - 1e-6;
        dx.set_transform_to_view(rounded).unwrap();
        assert_vector(dx.camera_position(), position);
        dx.end().unwrap();
    }

    #[test]
    fn 設定できないビュー行列() {
        let _lock = common::lock();
        let dx = init();
        let before = state(&dx);
        let mut nan = MatrixD::IDENTITY;
        nan.m[3][3] = f64::NAN;
        assert_eq!(invalid_name(dx.set_transform_to_view(nan)), "matrix");
        let flat = MatrixD::scaling(v(1.0, 0.0, 1.0));
        assert_eq!(invalid_name(dx.set_transform_to_view(flat)), "matrix");
        // 4列目が(0, 0, 0, 1)でない。
        for (row, value) in [(0, 0.001), (1, -0.001), (2, 1.0), (3, 2.0), (3, 1.00002)] {
            let mut projective = MatrixD::IDENTITY;
            projective.m[row][3] = value;
            assert_eq!(invalid_name(dx.set_transform_to_view(projective)), "matrix");
        }
        assert_eq!(state(&dx), before);
        dx.end().unwrap();
    }

    #[test]
    fn ビルボード行列() {
        let _lock = common::lock();
        let dx = init();
        dx.set_camera_position_and_angle(v(10.0, 20.0, 30.0), 0.3, 0.7, 0.2)
            .unwrap();
        let billboard = dx.camera_billboard_matrix();
        // XY平面の軸が、画面の右と上を向く。位置は変わらない。
        assert_vector(
            v(1.0, 0.0, 0.0).transform(&billboard),
            dx.camera_right_vector(),
        );
        assert_vector(
            v(0.0, 1.0, 0.0).transform(&billboard),
            dx.camera_up_vector(),
        );
        assert_vector(
            v(0.0, 0.0, 1.0).transform(&billboard),
            dx.camera_front_vector(),
        );
        assert_eq!(v(0.0, 0.0, 0.0).transform(&billboard), v(0.0, 0.0, 0.0));
        // 後ろに平行移動を掛けられる。
        let moved = billboard * MatrixD::translation(v(1.0, 2.0, 3.0));
        assert_eq!(v(0.0, 0.0, 0.0).transform(&moved), v(1.0, 2.0, 3.0));
        dx.end().unwrap();
    }
}

mod 射影 {
    use super::*;

    #[test]
    fn 透視投影の行列() {
        let _lock = common::lock();
        let dx = init();
        dx.set_camera_near_far(0.5, 100.0).unwrap();
        dx.setup_camera_perspective(1.0).unwrap();
        // 原典のCreatePerspectiveFovMatrixDの結果。左手座標系で、奥行きは0から1。
        let expected = [
            [1.372865791284339, 0.0, 0.0, 0.0],
            [0.0, 1.830487721712452, 0.0, 0.0],
            [0.0, 0.0, 1.0050251256281406, 1.0],
            [0.0, 0.0, -0.5025125628140703, 0.0],
        ];
        assert_matrix(dx.transform_to_projection_matrix(), expected);
        assert_eq!(dx.camera_fov(), 1.0);
        assert_eq!((dx.camera_near(), dx.camera_far()), (0.5, 100.0));

        // ドットアスペクト比は、横だけを変える。
        dx.set_camera_dot_aspect(2.0).unwrap();
        let mut wide = expected;
        wide[0][0] *= 2.0;
        assert_matrix(dx.transform_to_projection_matrix(), wide);
        assert_eq!(dx.camera_dot_aspect(), 2.0);
        dx.end().unwrap();
    }

    #[test]
    fn 正射影の行列() {
        let _lock = common::lock();
        let dx = init();
        dx.setup_camera_perspective(1.0).unwrap();
        dx.setup_camera_ortho(48.0).unwrap();
        dx.set_camera_near_far(0.5, 100.5).unwrap();
        // 幅64、高さ48の範囲を映す。
        let expected = [
            [2.0 / 64.0, 0.0, 0.0, 0.0],
            [0.0, 2.0 / 48.0, 0.0, 0.0],
            [0.0, 0.0, 0.01, 0.0],
            [0.0, 0.0, -0.005, 1.0],
        ];
        assert_matrix(dx.transform_to_projection_matrix(), expected);
        dx.set_camera_dot_aspect(0.5).unwrap();
        assert_near(dx.transform_to_projection_matrix().m[0][0], 1.0 / 64.0);
        // 使っていない方法の設定も残る。
        assert_eq!((dx.camera_size(), dx.camera_fov()), (48.0, 1.0));
        dx.setup_camera_perspective(2.0).unwrap();
        assert_eq!((dx.camera_size(), dx.camera_fov()), (48.0, 2.0));
        dx.end().unwrap();
    }

    #[test]
    fn 射影行列を設定する() {
        let _lock = common::lock();
        let dx = init();
        let matrix = MatrixD::ortho(7.0, 1.0, 3.0, 0.5).unwrap();
        dx.set_transform_to_projection(matrix).unwrap();
        assert_eq!(dx.transform_to_projection_matrix(), matrix);
        // ほかの設定は、方法を変えるまで射影に影響しない。
        dx.set_camera_near_far(0.5, 100.0).unwrap();
        dx.set_camera_dot_aspect(2.0).unwrap();
        assert_eq!(dx.transform_to_projection_matrix(), matrix);
        dx.setup_camera_perspective(1.0).unwrap();
        let expected = MatrixD::perspective_fov(1.0, 0.5, 100.0, 1.5).unwrap();
        assert_matrix(dx.transform_to_projection_matrix(), expected.m);
        dx.end().unwrap();
    }

    #[test]
    fn 設定できない射影() {
        let _lock = common::lock();
        let dx = init();
        let nan_matrix = MatrixD::IDENTITY * f64::NAN;
        let methods: [&dyn Fn(); 3] = [
            &|| dx.setup_camera_perspective(1.0).unwrap(),
            &|| dx.setup_camera_ortho(10.0).unwrap(),
            &|| dx.set_transform_to_projection(MatrixD::IDENTITY).unwrap(),
        ];
        for setup in methods {
            setup();
            let before = state(&dx);
            let near_far = |near, far| invalid_name(dx.set_camera_near_far(near, far));
            assert_eq!(near_far(f64::NAN, 10.0), "near");
            assert_eq!(near_far(1.0, f64::INFINITY), "far");
            assert_eq!(near_far(1.0, 1.0), "far");
            for dot_aspect in [0.0, -1.0, f64::NAN, f64::INFINITY] {
                assert_eq!(
                    invalid_name(dx.set_camera_dot_aspect(dot_aspect)),
                    "dot_aspect"
                );
            }
            for fov in [0.0, 2.0 * PI, f64::NAN] {
                assert_eq!(invalid_name(dx.setup_camera_perspective(fov)), "fov");
            }
            for size in [0.0, f64::NAN, f64::INFINITY] {
                assert_eq!(invalid_name(dx.setup_camera_ortho(size)), "size");
            }
            assert_eq!(
                invalid_name(dx.set_transform_to_projection(nan_matrix)),
                "matrix"
            );
            assert_eq!(state(&dx), before);
        }
        dx.setup_camera_ortho(10.0).unwrap();
        let before = state(&dx);
        assert_eq!(
            dx.setup_camera_ortho(f64::MIN_POSITIVE / 8.0),
            Err(Error::Core(CoreError::NotRepresentable {
                value: "射影行列"
            }))
        );
        assert_eq!(state(&dx), before);
        dx.end().unwrap();
    }
}

mod ビューポート {
    use super::*;

    #[test]
    fn 中心と拡大率() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 1.0, 100.0);
        dx.set_camera_screen_center(100.0, 50.0).unwrap();
        assert_eq!(dx.camera_screen_center(), (100.0, 50.0));
        let point = v(1.0, 2.0, 10.0);
        let position = dx.conv_world_pos_to_screen_pos(point).unwrap();
        assert_near(position.x, 100.0 + 24.0);
        assert_near(position.y, 50.0 - 48.0);

        dx.set_draw_3d_scale(0.5).unwrap();
        assert_eq!(dx.camera_screen_center(), (100.0, 50.0));
        let position = dx.conv_world_pos_to_screen_pos(point).unwrap();
        assert_near(position.x, 100.0 + 12.0);
        assert_near(position.y, 50.0 - 24.0);
        // 逆の変換にも反映する。
        assert_vector(dx.conv_screen_pos_to_world_pos(position).unwrap(), point);
        // Z = 10の奥行きは、100 / 99 * (1 - 1 / 10) = 10 / 11。
        let screen = v(112.0, 26.0, 10.0 / 11.0);
        assert_vector(dx.conv_screen_pos_to_world_pos(screen).unwrap(), point);

        // 拡大率は、後で中心を変えても残る。負なら反転する。
        dx.set_draw_3d_scale(-2.0).unwrap();
        dx.set_camera_screen_center(0.0, 0.0).unwrap();
        let expected = MatrixD::viewport(0.0, 0.0, -1280.0, -960.0);
        assert_eq!(dx.transform_to_viewport_matrix(), expected);

        // 0に近い値も、そのまま使う。
        dx.set_draw_3d_scale(1.0 / 1_048_576.0).unwrap();
        assert_eq!(
            dx.transform_to_viewport_matrix().m[0][0],
            320.0 / 1_048_576.0
        );
        dx.end().unwrap();
    }

    #[test]
    fn 設定できない中心と拡大率() {
        let _lock = common::lock();
        let dx = init();
        let before = state(&dx);
        for (x, y) in [(f64::NAN, 0.0), (0.0, f64::INFINITY)] {
            assert_eq!(invalid_name(dx.set_camera_screen_center(x, y)), "x, y");
        }
        for scale in [0.0, f32::NAN, f32::INFINITY] {
            assert_eq!(invalid_name(dx.set_draw_3d_scale(scale)), "scale");
        }
        assert_eq!(state(&dx), before);
        dx.end().unwrap();
    }

    #[test]
    fn ビューポート行列を設定する() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 1.0, 100.0);
        // W成分が2なので、座標は半分になる。
        let matrix = MatrixD::new([
            [200.0, 0.0, 0.0, 0.0],
            [0.0, -100.0, 0.0, 0.0],
            [0.0, 0.0, 2.0, 0.0],
            [60.0, 80.0, 0.0, 2.0],
        ]);
        dx.set_transform_to_viewport(matrix).unwrap();
        assert_eq!(dx.transform_to_viewport_matrix(), matrix);
        assert_eq!(dx.camera_screen_center(), (30.0, 40.0));
        // 射影後の座標は(0.075, 0.2)。
        let point = v(1.0, 2.0, 10.0);
        let position = dx.conv_world_pos_to_screen_pos(point).unwrap();
        assert_near(position.x, 30.0 + 7.5);
        assert_near(position.y, 40.0 - 10.0);
        let screen = v(37.5, 30.0, 10.0 / 11.0);
        assert_vector(dx.conv_screen_pos_to_world_pos(screen).unwrap(), point);
        // 射影を変えても残る。
        dx.setup_camera_perspective(FRAC_PI_3).unwrap();
        assert_eq!(dx.transform_to_viewport_matrix(), matrix);
        assert_eq!(dx.camera_screen_center(), (30.0, 40.0));

        // 拡大率を設定すると、同じ中心で作り直す。
        dx.set_draw_3d_scale(1.0).unwrap();
        let expected = MatrixD::viewport(30.0, 40.0, 640.0, 480.0);
        assert_eq!(dx.transform_to_viewport_matrix(), expected);

        let before = state(&dx);
        assert_eq!(
            invalid_name(dx.set_transform_to_viewport(MatrixD::IDENTITY * f64::NAN)),
            "matrix"
        );
        let mut infinite_center = matrix;
        infinite_center.m[3][3] = 0.0;
        assert_eq!(
            invalid_name(dx.set_transform_to_viewport(infinite_center)),
            "matrix"
        );
        assert_eq!(state(&dx), before);
        dx.end().unwrap();
    }

    #[test]
    fn direct3dのビューポート行列() {
        let _lock = common::lock();
        let dx = init();
        assert_eq!(
            dx.transform_to_api_viewport_matrix(),
            MatrixD::viewport(320.0, 240.0, 640.0, 480.0)
        );
        // カメラの設定には影響されず、描く範囲で決まる。
        dx.set_camera_screen_center(0.0, 0.0).unwrap();
        dx.set_draw_area(Rect::new(10, 20, 111, 60));
        assert_eq!(
            dx.transform_to_api_viewport_matrix(),
            MatrixD::viewport(60.5, 40.0, 101.0, 40.0)
        );
        dx.end().unwrap();
    }
}

mod 座標の変換 {
    use super::*;

    #[test]
    fn ワールド座標から画面座標へ() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 2.0, 10.0);
        // 奥行きは、far / (far - near) * (1 - near / z)。
        for (world, screen) in [
            (v(0.0, 0.0, 2.0), v(320.0, 240.0, 0.0)),
            (v(0.0, 0.0, 10.0), v(320.0, 240.0, 1.0)),
            (v(1.0, 2.0, 4.0), v(380.0, 120.0, 0.625)),
            (v(-1.0, -0.5, 1.0), v(80.0, 360.0, -1.25)),
            // 視点の後ろでは、奥行きが1より大きくなり、位置は反転する。
            (v(1.0, 1.0, -4.0), v(260.0, 300.0, 1.875)),
        ] {
            assert_vector(dx.conv_world_pos_to_screen_pos(world).unwrap(), screen);
            assert_vector(dx.conv_screen_pos_to_world_pos(screen).unwrap(), world);
            let position = dx.conv_world_pos_to_screen_pos_plus_w(world);
            assert_near(position.w, world.z);
            assert_near(position.x, screen.x * world.z);
            assert_near(position.y, screen.y * world.z);
            assert_near(position.z, screen.z * world.z);
        }
        dx.end().unwrap();
    }

    #[test]
    fn 正射影の画面座標() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 2.0, 10.0);
        dx.setup_camera_ortho(48.0).unwrap();
        // ワールド座標の1が、10画素になる。
        for (world, screen) in [
            (v(3.0, 4.0, 2.0), v(350.0, 200.0, 0.0)),
            (v(3.0, 4.0, 8.0), v(350.0, 200.0, 0.75)),
            (v(-3.0, 0.0, -2.0), v(290.0, 240.0, -0.5)),
        ] {
            assert_vector(dx.conv_world_pos_to_screen_pos(world).unwrap(), screen);
            assert_vector(dx.conv_screen_pos_to_world_pos(screen).unwrap(), world);
            // 正射影では、奥行きがもともと比例している。
            assert_vector(
                dx.conv_screen_pos_to_world_pos_z_linear(screen).unwrap(),
                world,
            );
            assert_eq!(dx.conv_world_pos_to_screen_pos_plus_w(world).w, 1.0);
        }
        dx.end().unwrap();
    }

    #[test]
    fn 奥行きが比例する画面座標() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 2.0, 10.0);
        // 画面の(380, 120)に映る点は、(z / 4, z / 2, z)。
        for (depth, z) in [
            (0.0, 2.0),
            (0.25, 4.0),
            (0.5, 6.0),
            (1.0, 10.0),
            (1.5, 14.0),
        ] {
            assert_vector(
                dx.conv_screen_pos_to_world_pos_z_linear(v(380.0, 120.0, depth))
                    .unwrap(),
                v(z / 4.0, z / 2.0, z),
            );
        }
        dx.end().unwrap();
    }

    #[test]
    fn 右手座標系の行列() {
        let _lock = common::lock();
        let dx = init();
        let origin = v(0.0, 0.0, 0.0);
        let up = v(0.0, 1.0, 0.0);
        dx.set_transform_to_view(MatrixD::look_at_rh(origin, v(0.0, 0.0, -1.0), up).unwrap())
            .unwrap();
        dx.set_transform_to_projection(
            MatrixD::perspective_fov_rh(FRAC_PI_2, 2.0, 10.0, 0.75).unwrap(),
        )
        .unwrap();
        let (world, screen) = (v(1.0, 2.0, -4.0), v(380.0, 120.0, 0.625));
        assert_vector(dx.conv_world_pos_to_screen_pos(world).unwrap(), screen);
        assert_vector(dx.conv_screen_pos_to_world_pos(screen).unwrap(), world);
        assert_vector(
            dx.conv_screen_pos_to_world_pos_z_linear(v(380.0, 120.0, 0.25))
                .unwrap(),
            world,
        );
        dx.end().unwrap();
    }

    #[test]
    fn 対応する位置がない() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 2.0, 10.0);
        // 視点と同じ奥行きの点は、画面のどこにも映らない。
        assert_eq!(dx.conv_world_pos_to_screen_pos(v(1.0, 2.0, 0.0)), None);
        assert_eq!(dx.conv_world_pos_to_screen_pos(v(0.0, 0.0, 0.0)), None);
        assert_eq!(dx.conv_world_pos_to_screen_pos(v(f64::NAN, 0.0, 5.0)), None);
        assert_eq!(dx.conv_screen_pos_to_world_pos(v(0.0, f64::NAN, 0.5)), None);
        assert_eq!(
            dx.conv_screen_pos_to_world_pos_z_linear(v(0.0, 0.0, f64::INFINITY)),
            None
        );

        // 手前のクリップ面が視点にあると、逆行列がない。
        dx.set_camera_near_far(0.0, 10.0).unwrap();
        assert_eq!(dx.conv_screen_pos_to_world_pos(v(1.0, 2.0, 0.5)), None);
        assert_eq!(
            dx.conv_screen_pos_to_world_pos_z_linear(v(1.0, 2.0, 0.5)),
            None
        );
        // 画面座標への変換はできる。
        assert!(dx.conv_world_pos_to_screen_pos(v(1.0, 2.0, 5.0)).is_some());
        dx.end().unwrap();
    }

    /// 行列への変換の中で、利用者の型が`Dx`を使う。
    struct UsesDx<'a>(&'a Dx, MatrixD);

    impl From<UsesDx<'_>> for MatrixD {
        fn from(UsesDx(dx, matrix): UsesDx<'_>) -> Self {
            dx.set_transform_to_projection(MatrixD::IDENTITY).unwrap();
            dx.transform_to_world_matrix() * dx.transform_to_projection_matrix() * matrix
        }
    }

    #[test]
    fn 画面の縦横比との積や射影行列が表せない比は設定できない() {
        let _lock = common::lock();
        // 縦横比は0.25なので、正の最小の値との積は0になる。
        let dx = init_with_size(640, 160);
        let before = state(&dx);
        let smallest = f64::from_bits(1);
        assert_eq!(
            invalid_name(dx.set_camera_dot_aspect(smallest)),
            "dot_aspect"
        );
        assert_eq!(state(&dx), before);
        dx.end().unwrap();
        // 縦横比が4なら、最大の値との積は無限大になる。
        let dx = init_with_size(160, 640);
        assert_eq!(
            invalid_name(dx.set_camera_dot_aspect(f64::MAX)),
            "dot_aspect"
        );
        dx.end().unwrap();
        // 縦横比が0.75なら、積は表せるが、視野角1の透視投影では、約1.83倍になる要素が表せない。
        let dx = init();
        dx.setup_camera_perspective(1.0).unwrap();
        assert_projection_not_representable(&dx, || dx.set_camera_dot_aspect(f64::MAX));
        dx.end().unwrap();
    }

    /// 射影行列が`f64`で表せずに失敗し、何も変わらないことを確かめる。
    #[track_caller]
    fn assert_projection_not_representable(dx: &Dx, set: impl Fn() -> Result<(), Error>) {
        let before = state(dx);
        assert_eq!(
            set(),
            Err(Error::Core(CoreError::NotRepresentable {
                value: "射影行列"
            }))
        );
        assert_eq!(state(dx), before);
    }

    #[test]
    fn 射影行列が表せない設定はできない() {
        let _lock = common::lock();
        let dx = init();
        // far / (far - near)は約10で、nearを掛けると最大の値を超える。
        assert_projection_not_representable(&dx, || {
            dx.set_camera_near_far(0.9 * f64::MAX, f64::MAX)
        });
        // 視野角が90度なら、要素は画面の縦横比0.75を掛けた値なので表せる。視野角が1なら約1.83倍になり、表せない。
        dx.setup_camera_perspective(FRAC_PI_2).unwrap();
        dx.set_camera_dot_aspect(f64::MAX).unwrap();
        assert_projection_not_representable(&dx, || dx.setup_camera_perspective(1.0));
        // 正射影では、大きさ1に対して2倍になる。使っていない間も、後で切り替えられない設定は受け付けない。
        assert_projection_not_representable(&dx, || {
            dx.set_transform_to_projection(MatrixD::IDENTITY)
        });
        dx.end().unwrap();
    }

    #[test]
    fn 有限でない結果をそのまま返す変換() {
        let _lock = common::lock();
        let dx = init();
        let nan = v(f64::NAN, 0.0, 0.0);
        assert!(dx.conv_world_pos_to_view_pos(nan).x.is_nan());
        assert!(dx.conv_world_pos_to_screen_pos_plus_w(nan).x.is_nan());
        // `f32`の範囲を超える結果は、無限大になる。
        let far_away = Vector::new(f32::MAX, 0.0, 0.0);
        let screen = dx.conv_world_pos_to_screen_pos_plus_w(far_away);
        assert_eq!(screen.x, f32::INFINITY);
        dx.set_transform_to_view(MatrixD::scaling(v(2.0, 1.0, 1.0)))
            .unwrap();
        assert_eq!(dx.conv_world_pos_to_view_pos(far_away).x, f32::INFINITY);
        dx.end().unwrap();
    }

    #[test]
    fn 引数の変換の中でdxを使える() {
        let _lock = common::lock();
        let dx = init();
        let matrix = MatrixD::scaling(v(2.0, 3.0, 4.0));
        dx.set_transform_to_projection(UsesDx(&dx, matrix)).unwrap();
        assert_eq!(dx.transform_to_projection_matrix(), matrix);
        dx.set_transform_to_view(UsesDx(&dx, matrix)).unwrap();
        assert_eq!(dx.transform_to_view_matrix(), matrix);
        dx.set_transform_to_viewport(UsesDx(&dx, matrix)).unwrap();
        assert_eq!(dx.transform_to_viewport_matrix(), matrix);
        dx.set_transform_to_2d(UsesDx(&dx, matrix)).unwrap();
        dx.set_transform_to_world(UsesDx(&dx, matrix)).unwrap();
        assert_eq!(dx.transform_to_world_matrix(), matrix);
        dx.end().unwrap();
    }

    #[test]
    fn 渡した型で返す() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 2.0, 10.0);
        dx.set_camera_position_and_target_up_vec_y(
            Vector::new(0.0, 0.0, 0.0),
            Vector::new(0.0, 0.0, 3.0),
        )
        .unwrap();
        let world = Vector::new(1.0, 2.0, 4.0);
        let screen: Vector = dx.conv_world_pos_to_screen_pos(world).unwrap();
        // `f32`の380付近の刻みは約3e-5、4付近の刻みは約5e-7。
        assert!((screen - Vector::new(380.0, 120.0, 0.625)).size() < 1e-4);
        assert_eq!(dx.conv_world_pos_to_view_pos(world), world);
        assert_eq!(dx.conv_world_pos_to_screen_pos_plus_w(world).w, 4.0_f32);
        let restored = dx.conv_screen_pos_to_world_pos(Vector::new(380.0, 120.0, 0.625));
        assert!((restored.unwrap() - world).size() < 1e-5);
        assert!((dx.billboard_pixel_size(world, 1.0_f32).unwrap() - 60.0).abs() < 1e-4);
        assert!(!dx.check_camera_view_clip(world));

        // `f32`で表せない結果は、無限大にしない。
        let far_away = Vector::new(f32::MAX, 0.0, 4.0);
        assert_eq!(dx.conv_world_pos_to_screen_pos(far_away), None);
        assert_eq!(dx.transform_position(far_away), None);
        assert_eq!(dx.billboard_pixel_size(world, f32::MAX), None);
        assert!(
            dx.conv_world_pos_to_screen_pos(VectorD::from(far_away))
                .is_some()
        );

        // 奥のクリップ面が遠いと、画面座標は表せても、ワールド座標は表せない。
        dx.set_camera_near_far(2.0, 1000.0).unwrap();
        let screen = Vector::new(f32::MAX, 0.0, 1.0);
        assert_eq!(dx.conv_screen_pos_to_world_pos(screen), None);
        assert_eq!(dx.conv_screen_pos_to_world_pos_z_linear(screen), None);
        let screen = VectorD::from(screen);
        assert!(dx.conv_screen_pos_to_world_pos(screen).is_some());
        assert!(dx.conv_screen_pos_to_world_pos_z_linear(screen).is_some());

        // 行列も、どちらの型でも渡せる。
        dx.set_transform_to_world(Matrix::IDENTITY).unwrap();
        dx.set_transform_to_world(Matrix4::<f64>::IDENTITY).unwrap();
        dx.end().unwrap();
    }

    #[test]
    fn 原点から遠い座標でも崩れない() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 0.1, 100.0);
        // `f64`で正確に表せる、大きな座標。
        let offset = v(1e12, -2e12, 3e12);
        let front = v(0.0, 0.0, 1.0);
        dx.set_camera_position_and_target_up_vec_y(offset, offset + front)
            .unwrap();
        let screen = dx
            .conv_world_pos_to_screen_pos(offset + v(1.0, 2.0, 4.0))
            .unwrap();
        assert_near(screen.x, 380.0);
        assert_near(screen.y, 120.0);
        // 結果の座標の刻みは2の-11乗。
        let world = dx.conv_screen_pos_to_world_pos(screen).unwrap();
        assert!(
            (world - offset - v(1.0, 2.0, 4.0)).size() < 0.002,
            "{world:?}"
        );
        dx.end().unwrap();
    }

    #[test]
    fn ローカル座標から画面座標へ() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 2.0, 10.0);
        let world = MatrixD::scaling(v(2.0, 2.0, 2.0)) * MatrixD::translation(v(0.0, 0.0, 2.0));
        dx.set_transform_to_world(world).unwrap();
        assert_eq!(dx.transform_to_world_matrix(), world);
        // ワールド座標は(1, 2, 4)。
        let position = dx.transform_position(v(0.5, 1.0, 1.0)).unwrap();
        assert_near(position.u, 380.0);
        assert_near(position.v, 120.0);
        // ワールド座標を受け取る関数には、ワールド行列を掛けない。
        assert_vector(
            dx.conv_world_pos_to_screen_pos(v(1.0, 2.0, 4.0)).unwrap(),
            v(380.0, 120.0, 0.625),
        );
        assert!(!dx.check_camera_view_clip(v(0.0, 0.0, 9.0)));
        dx.set_transform_to_world(MatrixD::translation(v(0.0, 0.0, 100.0)))
            .unwrap();
        let (point, screen) = (v(1.0, 2.0, 4.0), v(380.0, 120.0, 0.625));
        assert_vector(dx.conv_world_pos_to_view_pos(point), point);
        assert_near(dx.conv_world_pos_to_screen_pos_plus_w(point).w, 4.0);
        assert_vector(dx.conv_screen_pos_to_world_pos(screen).unwrap(), point);
        // 2から10までのうち、4は1/4の奥行き。
        let linear = v(380.0, 120.0, 0.25);
        assert_vector(
            dx.conv_screen_pos_to_world_pos_z_linear(linear).unwrap(),
            point,
        );
        assert_near(dx.billboard_pixel_size(point, 1.0).unwrap(), 60.0);
        assert!(!dx.check_camera_view_clip_box(point, point));
        dx.set_transform_to_world(world).unwrap();

        // 手前のクリップ面より手前と、視点の後ろは求められない。奥のクリップ面より奥は求められる。
        assert!(dx.transform_position(v(0.0, 0.0, 0.0)).is_some());
        for z in [-0.01, -1.0, -5.0] {
            assert_eq!(dx.transform_position(v(0.0, 0.0, z)), None, "{z}");
        }
        assert!(dx.transform_position(v(0.0, 0.0, 100.0)).is_some());

        let before = state(&dx);
        assert_eq!(
            invalid_name(dx.set_transform_to_world(world * f64::INFINITY)),
            "matrix"
        );
        assert_eq!(state(&dx), before);
        dx.end().unwrap();
    }

    #[test]
    fn 視点に置いたクリップ面より後ろは求めない() {
        let _lock = common::lock();
        let dx = init();
        // 奥行きは、手前のクリップ面が視点にあると、Wによらず1になる。
        set_simple_camera(&dx, 0.0, 10.0);
        assert!(dx.transform_position(v(0.0, 0.0, 1.0)).is_some());
        assert_eq!(dx.transform_position(v(0.0, 0.0, 0.0)), None);
        // 手前のクリップ面が視点の後ろにあっても、視点の後ろの点は映らない。
        set_simple_camera(&dx, -5.0, 10.0);
        assert_eq!(dx.transform_position(v(0.0, 0.0, -1.0)), None);
        dx.end().unwrap();
    }

    #[test]
    fn ビルボードの大きさ() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 2.0, 10.0);
        let size = |position, size| dx.billboard_pixel_size(position, size);
        assert_near(size(v(0.0, 0.0, 8.0), 3.0).unwrap(), 90.0);
        // 位置が中央からずれても、奥行きが同じなら変わらない。
        assert_near(size(v(5.0, -6.0, 8.0), 3.0).unwrap(), 90.0);
        assert_near(size(v(0.0, 0.0, -8.0), 3.0).unwrap(), -90.0);
        assert_eq!(size(v(0.0, 0.0, 0.0), 3.0), None);
        dx.set_camera_dot_aspect(2.0).unwrap();
        assert_near(size(v(0.0, 0.0, 8.0), 3.0).unwrap(), 180.0);

        // 向きを変えても、カメラの右の向きで測る。
        dx.set_camera_position_and_angle(v(0.0, 0.0, 0.0), 0.0, FRAC_PI_2, 0.0)
            .unwrap();
        assert_near(size(v(8.0, 0.0, 0.0), 3.0).unwrap(), 180.0);
        dx.end().unwrap();
    }
}

mod 視界 {
    use super::*;

    const INSIDE: CameraClip = CameraClip {
        left: false,
        right: false,
        bottom: false,
        top: false,
        back: false,
        front: false,
    };

    #[track_caller]
    fn assert_clip(dx: &Dx, position: VectorD, expected: CameraClip) {
        assert_eq!(
            dx.check_camera_view_clip_dir(position),
            expected,
            "{position:?}"
        );
        assert_eq!(expected.is_clipped(), expected != INSIDE);
        assert_eq!(dx.check_camera_view_clip(position), expected != INSIDE);
    }

    #[test]
    fn 透視投影の視界() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 2.0, 16.0);
        // z = 8では、Xは±32/3、Yは±8まで映る。
        assert_clip(&dx, v(0.0, 0.0, 8.0), INSIDE);
        assert_clip(&dx, v(10.6, 7.9, 8.0), INSIDE);
        assert_clip(&dx, v(-10.6, -7.9, 8.0), INSIDE);
        let left = CameraClip {
            left: true,
            ..INSIDE
        };
        let right = CameraClip {
            right: true,
            ..INSIDE
        };
        let bottom = CameraClip {
            bottom: true,
            ..INSIDE
        };
        let top = CameraClip {
            top: true,
            ..INSIDE
        };
        let back = CameraClip {
            back: true,
            ..INSIDE
        };
        let front = CameraClip {
            front: true,
            ..INSIDE
        };
        assert_clip(&dx, v(-10.7, 0.0, 8.0), left);
        assert_clip(&dx, v(10.7, 0.0, 8.0), right);
        assert_clip(&dx, v(0.0, -8.1, 8.0), bottom);
        assert_clip(&dx, v(0.0, 8.1, 8.0), top);
        assert_clip(&dx, v(0.0, 0.0, 1.9), back);
        assert_clip(&dx, v(0.0, 0.0, 16.1), front);
        assert_clip(
            &dx,
            v(-30.0, 30.0, 17.0),
            CameraClip {
                left: true,
                top: true,
                front: true,
                ..INSIDE
            },
        );
        // 視点の真後ろは、左右と上下のどの面でも外側にある。
        assert_clip(
            &dx,
            v(0.0, 0.0, -8.0),
            CameraClip {
                front: false,
                left: true,
                right: true,
                bottom: true,
                top: true,
                back: true,
            },
        );
        dx.end().unwrap();
    }

    #[test]
    fn 境界の上は視界に含む() {
        let _lock = common::lock();
        let dx = init();
        dx.set_camera_position_and_target_up_vec_y(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0))
            .unwrap();
        dx.set_camera_near_far(0.0, 16.0).unwrap();
        // 縦が512、横が同じく正方形の範囲を映す。計算に丸めが起きない値にする。
        dx.set_transform_to_projection(MatrixD::new([
            [1.0 / 256.0, 0.0, 0.0, 0.0],
            [0.0, 1.0 / 256.0, 0.0, 0.0],
            [0.0, 0.0, 1.0 / 16.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]))
        .unwrap();
        dx.set_transform_to_viewport(MatrixD::viewport(320.0, 240.0, 512.0, 512.0))
            .unwrap();
        for (inside, outside) in [
            (v(-320.0, 0.0, 8.0), v(-320.5, 0.0, 8.0)),
            (v(320.0, 0.0, 8.0), v(320.5, 0.0, 8.0)),
            (v(0.0, -240.0, 8.0), v(0.0, -240.5, 8.0)),
            (v(0.0, 240.0, 8.0), v(0.0, 240.5, 8.0)),
            (v(0.0, 0.0, 0.0), v(0.0, 0.0, -0.5)),
            (v(0.0, 0.0, 16.0), v(0.0, 0.0, 16.5)),
        ] {
            assert!(!dx.check_camera_view_clip(inside), "{inside:?}");
            assert!(dx.check_camera_view_clip(outside), "{outside:?}");
            // 箱も、面に接していれば視界に含む。
            assert!(
                !dx.check_camera_view_clip_box(inside, outside),
                "{inside:?}"
            );
            assert!(
                dx.check_camera_view_clip_box(outside, outside),
                "{outside:?}"
            );
        }
        dx.end().unwrap();
    }

    #[test]
    fn 描く範囲で視界が変わる() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 2.0, 16.0);
        // カメラを設定した後に範囲を変えても、すぐに反映する。
        dx.set_draw_area(Rect::new(350, 100, 400, 200));
        // 画面の座標は、(320 + 30x, 240 - 30y)。
        assert_clip(&dx, v(2.0, 3.0, 8.0), INSIDE);
        assert_clip(
            &dx,
            v(0.9, 3.0, 8.0),
            CameraClip {
                left: true,
                ..INSIDE
            },
        );
        assert_clip(
            &dx,
            v(2.7, 3.0, 8.0),
            CameraClip {
                right: true,
                ..INSIDE
            },
        );
        assert_clip(
            &dx,
            v(2.0, 1.3, 8.0),
            CameraClip {
                bottom: true,
                ..INSIDE
            },
        );
        assert_clip(
            &dx,
            v(2.0, 4.7, 8.0),
            CameraClip {
                top: true,
                ..INSIDE
            },
        );
        // 箱も同じ範囲で調べる。1つ目は、画面には映る。
        assert!(dx.check_camera_view_clip_box(v(-1.0, -1.0, 7.0), v(0.5, 1.0, 9.0)));
        assert!(!dx.check_camera_view_clip_box(v(1.9, 2.9, 7.9), v(2.0, 3.0, 8.0)));
        // 空の範囲には、何も映らない。
        dx.set_draw_area(Rect::new(350, 100, 350, 100));
        assert!(dx.check_camera_view_clip(v(2.0, 3.0, 8.0)));
        dx.end().unwrap();
    }

    #[test]
    fn 右手座標系でも判定できる() {
        let _lock = common::lock();
        let dx = init();
        let (origin, up) = (v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
        dx.set_transform_to_view(MatrixD::look_at_rh(origin, v(0.0, 0.0, -1.0), up).unwrap())
            .unwrap();
        dx.set_transform_to_projection(
            MatrixD::perspective_fov_rh(FRAC_PI_2, 2.0, 16.0, 0.75).unwrap(),
        )
        .unwrap();
        assert_clip(&dx, v(0.0, 0.0, -8.0), INSIDE);
        assert_clip(
            &dx,
            v(10.7, 0.0, -8.0),
            CameraClip {
                right: true,
                ..INSIDE
            },
        );
        assert_clip(
            &dx,
            v(0.0, 8.1, -8.0),
            CameraClip {
                top: true,
                ..INSIDE
            },
        );
        assert_clip(
            &dx,
            v(0.0, 0.0, -1.9),
            CameraClip {
                back: true,
                ..INSIDE
            },
        );
        assert_clip(
            &dx,
            v(0.0, 0.0, -16.1),
            CameraClip {
                front: true,
                ..INSIDE
            },
        );
        assert!(dx.check_camera_view_clip(v(0.0, 0.0, 8.0)));
        dx.end().unwrap();
    }

    #[test]
    fn 有限でない座標の判定() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 2.0, 16.0);
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for position in [v(value, 0.0, 8.0), v(0.0, value, 8.0), v(0.0, 0.0, value)] {
                assert!(dx.check_camera_view_clip(position), "{position:?}");
            }
        }
        // 箱は、映る可能性があれば視界の外にしない。
        for size in [f64::INFINITY, f64::MAX, f64::NAN] {
            for (pos1, pos2) in [
                (v(-size, -size, -size), v(size, size, size)),
                (v(-size, -1.0, 7.0), v(size, 1.0, 9.0)),
                (v(-1.0, -size, 7.0), v(1.0, size, 9.0)),
                (v(-1.0, -1.0, -size), v(1.0, 1.0, size)),
            ] {
                assert!(
                    !dx.check_camera_view_clip_box(pos1, pos2),
                    "{pos1:?} {pos2:?}"
                );
            }
        }
        // 計算できない箱は、映らなくても`false`になる。
        let infinite = f64::NEG_INFINITY;
        assert!(!dx.check_camera_view_clip_box(v(infinite, -1.0, 7.0), v(infinite, 1.0, 9.0)));
        let max = f64::MAX;
        assert!(!dx.check_camera_view_clip_box(v(-max, -1.0, 7.0), v(-max / 2.0, 1.0, 9.0)));
        let tall = Vector::new(1.0, f32::INFINITY, 9.0);
        assert!(!dx.check_camera_view_clip_box(-tall, tall));
        // 大きくても計算できる箱は、視界の外にあると分かる。
        assert!(dx.check_camera_view_clip_box(v(-1e300, -1e300, 17.0), v(1e300, 1e300, 18.0)));
        dx.end().unwrap();
    }

    #[test]
    fn 箱の判定() {
        let _lock = common::lock();
        let dx = init();
        set_simple_camera(&dx, 2.0, 16.0);
        let clips = |a, b| {
            let result = dx.check_camera_view_clip_box(a, b);
            // 2つの頂点の順序や、対角線の選び方では変わらない。
            assert_eq!(dx.check_camera_view_clip_box(b, a), result);
            for (a, b) in [
                (v(b.x, a.y, a.z), v(a.x, b.y, b.z)),
                (v(a.x, b.y, a.z), v(b.x, a.y, b.z)),
                (v(a.x, a.y, b.z), v(b.x, b.y, a.z)),
            ] {
                assert_eq!(dx.check_camera_view_clip_box(a, b), result);
            }
            result
        };
        // 視界の中にある。
        assert!(!clips(v(-1.0, -1.0, 7.0), v(1.0, 1.0, 9.0)));
        // 頂点はどれも視界の外にあるが、視界を横切る。
        assert!(!clips(v(-100.0, -1.0, 7.0), v(100.0, 1.0, 9.0)));
        assert!(!clips(v(-100.0, -100.0, -100.0), v(100.0, 100.0, 100.0)));
        // 6つの面の、それぞれの外側にある。
        for (a, b) in [
            (v(-50.0, -1.0, 7.0), v(-20.0, 1.0, 9.0)),
            (v(20.0, -1.0, 7.0), v(50.0, 1.0, 9.0)),
            (v(-1.0, -50.0, 7.0), v(1.0, -20.0, 9.0)),
            (v(-1.0, 20.0, 7.0), v(1.0, 50.0, 9.0)),
            (v(-1.0, -1.0, 0.5), v(1.0, 1.0, 1.5)),
            (v(-1.0, -1.0, 17.0), v(1.0, 1.0, 20.0)),
        ] {
            assert!(clips(a, b), "{a:?} {b:?}");
        }
        // 視界の角の外側では、1つの面で除けないため、映らなくても`false`になる。
        assert!(!clips(v(20.0, -1.0, 1.0), v(30.0, 1.0, 17.0)));
        dx.end().unwrap();
    }
}
