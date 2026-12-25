//! モデルのサンプル。モデルを読み込み、アニメーションを再生しながら回す。
//!
//! 実行方法: `cargo run --example model`

use dxrust::{AttachedAnim, Dx, Error, KeyInput, Model, Vector, get_color};

/// 手足を振って歩く動きを持つ、Xファイル。
///
/// どのフォルダーからでも実行できるように、このPCでの絶対パスを使う。配布するプログラムでは、素材を一緒に置いて相対パスで開く。
/// 相対パスは、実行したときのフォルダーが基準になる。
const ROBOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/assets/robot.x");
/// アニメーションを、1フレームに進める時間。
const TIME_STEP: f32 = 0.5;

/// 読み込んだモデルと、再生しているアニメーション。
pub struct Sample {
    model: Model,
    walk: AttachedAnim,
    total_time: f32,
    time: f32,
    angle: f32,
}

impl Sample {
    /// モデルを読み込み、最初のアニメーションを取り付ける。
    pub fn new(dx: &Dx) -> Result<Self, Error> {
        let model = dx.load_model(ROBOT)?;
        let walk = dx.attach_model_anim(&model, 0, None, false)?;
        let total_time = dx.model_attached_anim_total_time(&model, walk)?;

        dx.set_light_direction(Vector::new(0.3, -0.5, 1.0))?;
        dx.set_camera_near_far(1.0, 500.0)?;
        dx.set_camera_position_and_target_up_vec_y(
            Vector::new(0.0, 30.0, -70.0),
            Vector::new(0.0, 16.0, 0.0),
        )?;
        Ok(Self {
            model,
            walk,
            total_time,
            time: 0.0,
            angle: 0.0,
        })
    }

    /// 1フレーム分だけ進め、描画する。
    pub fn update(&mut self, dx: &Dx) -> Result<(), Error> {
        dx.set_model_attached_anim_time(&self.model, self.walk, self.time)?;
        dx.set_model_rotation_xyz(&self.model, Vector::new(0.0, self.angle, 0.0))?;
        dx.draw_model(&self.model)?;
        dx.draw_string(
            8,
            8,
            format_args!("アニメーション: {:.1} / {:.1}", self.time, self.total_time),
            get_color(255, 255, 255),
        )?;

        // 終わりまで再生したら、先頭に戻る。
        self.time = (self.time + TIME_STEP) % self.total_time;
        self.angle += 0.02;
        Ok(())
    }
}

fn main() -> Result<(), Error> {
    let dx = Dx::builder()
        .window_mode(true)
        .graph_mode(640, 480)
        .main_window_text("モデルのサンプル")
        .init()?;
    dx.set_background_color(64, 96, 128, 255);

    let mut sample = Sample::new(&dx)?;
    while dx.process_message()? && !dx.check_hit_key(KeyInput::Escape)? {
        dx.clear_draw_screen()?;
        sample.update(&dx)?;
        dx.screen_flip()?;
    }
    dx.end()
}
