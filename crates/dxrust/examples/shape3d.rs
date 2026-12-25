//! 3Dのサンプル。図形を並べ、影を付け、カメラを周りに回す。
//!
//! 実行方法: `cargo run --example shape3d`

use dxrust::{Dx, Error, KeyInput, ShadowMap, Vector, get_color};

/// カメラが見る点。
const TARGET: Vector = Vector::new(0.0, 60.0, 0.0);
/// カメラと`TARGET`の、水平方向の距離と高さの差。
const CAMERA_DISTANCE: f32 = 600.0;
const CAMERA_HEIGHT: f32 = 300.0;

/// シャドウマップと、カメラの角度。
pub struct Sample {
    shadow_map: ShadowMap,
    angle: f32,
}

impl Sample {
    /// ライトとシャドウマップを用意する。
    pub fn new(dx: &Dx) -> Result<Self, Error> {
        let light = Vector::new(0.5, -1.0, 0.5);
        dx.set_light_direction(light)?;

        // 影を落とす範囲と、光の向きを決める。
        let shadow_map = dx.make_shadow_map(1024, 1024)?;
        dx.set_shadow_map_light_direction(&shadow_map, light)?;
        dx.set_shadow_map_draw_area(
            &shadow_map,
            Vector::new(-400.0, -1.0, -400.0),
            Vector::new(400.0, 300.0, 400.0),
        )?;

        // 手前の図形が、奥の図形を隠すようにする。
        dx.set_use_z_buffer_3d(true);
        dx.set_write_z_buffer_3d(true);
        Ok(Self {
            shadow_map,
            angle: 0.0,
        })
    }

    /// 1フレーム分だけ進め、描画する。
    pub fn update(&mut self, dx: &Dx) -> Result<(), Error> {
        let (sin, cos) = self.angle.sin_cos();
        self.angle += 0.01;

        // シャドウマップに描いてから、それを使って画面に描く。
        dx.shadow_map_draw(&self.shadow_map, || draw_scene(dx))?;
        dx.set_camera_near_far(10.0, 2000.0)?;
        let offset = Vector::new(sin * CAMERA_DISTANCE, CAMERA_HEIGHT, -cos * CAMERA_DISTANCE);
        dx.set_camera_position_and_target_up_vec_y(TARGET + offset, TARGET)?;
        dx.set_use_shadow_map(0, Some(&self.shadow_map))?;
        draw_scene(dx)?;
        dx.set_use_shadow_map(0, None)
    }
}

/// 床と図形を描く。
fn draw_scene(dx: &Dx) -> Result<(), Error> {
    dx.draw_cube_3d(
        Vector::new(-300.0, -10.0, -300.0),
        Vector::new(300.0, 0.0, 300.0),
        get_color(200, 200, 200),
        true,
    )?;
    dx.draw_cube_3d(
        Vector::new(-200.0, 0.0, -50.0),
        Vector::new(-100.0, 100.0, 50.0),
        get_color(224, 64, 64),
        true,
    )?;
    dx.draw_sphere_3d(
        Vector::new(0.0, 60.0, 0.0),
        60.0,
        32,
        get_color(64, 192, 64),
        true,
    )?;
    dx.draw_cone_3d(
        Vector::new(150.0, 140.0, 0.0),
        Vector::new(150.0, 0.0, 0.0),
        60.0,
        32,
        get_color(64, 96, 224),
        true,
    )
}

fn main() -> Result<(), Error> {
    let dx = Dx::builder()
        .window_mode(true)
        .graph_mode(640, 480)
        .main_window_text("3Dのサンプル")
        .init()?;
    dx.set_background_color(96, 144, 192, 255);

    let mut sample = Sample::new(&dx)?;
    while dx.process_message()? && !dx.check_hit_key(KeyInput::Escape)? {
        dx.clear_draw_screen()?;
        sample.update(&dx)?;
        dx.screen_flip()?;
    }
    dx.end()
}
