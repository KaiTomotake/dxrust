//! 3D描画の試験で使う、画面の大きさとカメラ。

#![allow(dead_code, reason = "試験の実行ファイルごとに、使う関数が異なるため")]

use std::f64::consts::FRAC_PI_2;

use dxrust::{Dx, DxBuilder, Rect, VectorD, testing::Image};

pub const WIDTH: u32 = 64;
pub const HEIGHT: u32 = 48;

/// 画面を`WIDTH`×`HEIGHT`にした、試験用の設定。
pub fn builder() -> DxBuilder {
    super::builder().graph_mode(WIDTH, HEIGHT)
}

pub fn v(x: f64, y: f64, z: f64) -> VectorD {
    VectorD::new(x, y, z)
}

/// ワールド座標の1が1画素で、画面の中心が原点、奥行きの0から100までが映るカメラにする。
///
/// 描いた色がそのまま出るように、ライトの計算を止める。
pub fn set_ortho_camera(dx: &Dx) {
    dx.set_use_lighting(false);
    dx.set_camera_position_and_target_up_vec_y(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0))
        .unwrap();
    dx.setup_camera_ortho(f64::from(HEIGHT)).unwrap();
    dx.set_camera_near_far(0.0, 100.0).unwrap();
}

/// 原点からZ軸の正の向きを向く、縦の視野角が90度のカメラにする。
///
/// 画面の座標は`(32 + 24 * x / z, 24 - 24 * y / z)`になる。描いた色がそのまま出るように、ライトの計算を止める。
pub fn set_perspective_camera(dx: &Dx, near: f64, far: f64) {
    dx.set_use_lighting(false);
    dx.set_camera_position_and_target_up_vec_y(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0))
        .unwrap();
    dx.set_camera_near_far(near, far).unwrap();
    dx.setup_camera_perspective(FRAC_PI_2).unwrap();
}

/// カメラの方を向く法線。
pub const FACING: VectorD = VectorD::new(0.0, 0.0, -1.0);

/// `set_ortho_camera`のときの、画面の座標に映るワールド座標。
pub fn ortho(x: f64, y: f64, z: f64) -> VectorD {
    v(x - f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 2.0 - y, z)
}

/// `back`で塗ってから描いた画面で、色が変わった画素の範囲を返す。何も変わっていなければ`None`。
pub fn painted_bounds(image: &Image, back: [u8; 4]) -> Option<Rect> {
    let mut bounds: Option<Rect> = None;
    for y in 0..image.height {
        for x in 0..image.width {
            if image.pixel(x, y) == back {
                continue;
            }
            let pixel = Rect::new(x as i32, y as i32, x as i32 + 1, y as i32 + 1);
            bounds = Some(bounds.map_or(pixel, |bounds| {
                Rect::new(
                    bounds.left.min(pixel.left),
                    bounds.top.min(pixel.top),
                    bounds.right.max(pixel.right),
                    bounds.bottom.max(pixel.bottom),
                )
            }));
        }
    }
    bounds
}

/// 画面の座標で表した凸多角形の内側に、画素の中心があるかを返す。頂点の並ぶ向きは問わない。
///
/// 中心が辺の上にある画素は、描くかどうかが描画の規則で決まる。そのような入力は選ばない。
#[track_caller]
pub fn in_polygon(points: &[(f64, f64)], x: u32, y: u32) -> bool {
    let (x, y) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
    let sides = points.iter().zip(points.iter().cycle().skip(1));
    let (mut positive, mut negative) = (false, false);
    for (a, b) in sides {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let side = dx * (y - a.1) - dy * (x - a.0);
        // 辺の上の最も近い点までの距離。
        let rate = ((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy);
        let rate = rate.clamp(0.0, 1.0);
        let distance = (a.0 + dx * rate - x).hypot(a.1 + dy * rate - y);
        assert!(distance > 2e-3, "画素({x}, {y})の中心が辺の上にある");
        positive |= side > 0.0;
        negative |= side < 0.0;
    }
    !(positive && negative)
}
