//! 基本のサンプル。ウィンドウを開き、跳ね返る円を描く。
//!
//! 実行方法: `cargo run --example basic`

use dxrust::{Dx, Error, KeyInput, Rect, ShapeStyle, get_color};

/// 画面の大きさ。
const WIDTH: i32 = 640;
const HEIGHT: i32 = 480;
/// 円の半径。
const RADIUS: i32 = 24;

/// 円の位置と、1フレームに動く量。
pub struct Sample {
    position: (i32, i32),
    speed: (i32, i32),
}

impl Sample {
    /// 最初の状態を作る。
    pub fn new(_dx: &Dx) -> Result<Self, Error> {
        Ok(Self {
            position: (100, 100),
            speed: (4, 3),
        })
    }

    /// 1フレーム分だけ進め、描画する。
    pub fn update(&mut self, dx: &Dx) -> Result<(), Error> {
        self.position.0 += self.speed.0;
        self.position.1 += self.speed.1;
        // 円が画面の端に着いたら、向きを変える。
        if self.position.0 < RADIUS || self.position.0 > WIDTH - RADIUS {
            self.speed.0 = -self.speed.0;
        }
        if self.position.1 < RADIUS || self.position.1 > HEIGHT - RADIUS {
            self.speed.1 = -self.speed.1;
        }

        let white = get_color(255, 255, 255);
        dx.draw_box(
            Rect::new(0, 0, WIDTH, HEIGHT),
            get_color(24, 32, 64),
            ShapeStyle::Fill,
        )?;
        dx.draw_line((0, HEIGHT / 2), (WIDTH, HEIGHT / 2), white, 1)?;
        dx.draw_circle(
            self.position,
            RADIUS,
            get_color(255, 160, 0),
            ShapeStyle::Fill,
        )?;
        dx.draw_circle(self.position, RADIUS, white, ShapeStyle::Line(2))?;
        dx.draw_string(8, 8, "Escキーで終了します", white)
    }
}

fn main() -> Result<(), Error> {
    let dx = Dx::builder()
        .window_mode(true)
        .graph_mode(WIDTH as u32, HEIGHT as u32)
        .main_window_text("基本のサンプル")
        .init()?;

    let mut sample = Sample::new(&dx)?;
    while dx.process_message()? && !dx.check_hit_key(KeyInput::Escape)? {
        dx.clear_draw_screen()?;
        sample.update(&dx)?;
        dx.screen_flip()?;
    }
    dx.end()
}
