//! 入力のサンプル。矢印キーかジョイパッドで四角形を動かし、マウスの位置に円を描く。
//!
//! 実行方法: `cargo run --example input`

use dxrust::{
    Dx,
    Error,
    Joypad,
    JoypadInput,
    JoypadInputType,
    KeyInput,
    MouseButton,
    Rect,
    ShapeStyle,
    get_color,
};

/// 画面の大きさ。
const WIDTH: i32 = 640;
const HEIGHT: i32 = 480;
/// 四角形の1辺の長さと、1フレームに動く量。
const SIZE: i32 = 32;
const SPEED: i32 = 4;

/// 四角形の左上の位置。
pub struct Sample {
    position: (i32, i32),
}

impl Sample {
    /// 最初の状態を作る。
    pub fn new(_dx: &Dx) -> Result<Self, Error> {
        Ok(Self {
            position: ((WIDTH - SIZE) / 2, (HEIGHT - SIZE) / 2),
        })
    }

    /// 1フレーム分だけ進め、描画する。
    pub fn update(&mut self, dx: &Dx) -> Result<(), Error> {
        let white = get_color(255, 255, 255);

        // 1番目のジョイパッドと、それに対応させたキー(矢印キーなど)を、まとめて調べる。
        let input = dx.joypad_input_state(JoypadInputType::KeyPad(Joypad::Pad1))?;
        let step = |minus, plus| {
            (i32::from(input.contains(plus)) - i32::from(input.contains(minus))) * SPEED
        };
        let (x, y) = self.position;
        self.position = (
            (x + step(JoypadInput::LEFT, JoypadInput::RIGHT)).clamp(0, WIDTH - SIZE),
            (y + step(JoypadInput::UP, JoypadInput::DOWN)).clamp(0, HEIGHT - SIZE),
        );
        let (x, y) = self.position;
        // Zキーは、1番目のボタンに対応する。
        let color = if input.contains(JoypadInput::BUTTON_1) {
            get_color(255, 64, 64)
        } else {
            get_color(64, 160, 255)
        };
        dx.draw_box(Rect::new(x, y, x + SIZE, y + SIZE), color, ShapeStyle::Fill)?;

        // マウスの左ボタンを押している間は、円を塗りつぶす。
        let style = if dx.mouse_input()?.is_pressed(MouseButton::Left) {
            ShapeStyle::Fill
        } else {
            ShapeStyle::Line(2)
        };
        let mouse = dx.mouse_point()?;
        dx.draw_circle(mouse, 12, get_color(255, 224, 64), style)?;

        dx.draw_string(
            8,
            8,
            "矢印キー: 移動  Zキー: 色を変える  Escキー: 終了",
            white,
        )?;
        dx.draw_string(
            8,
            32,
            format_args!(
                "マウス: ({}, {})  ジョイパッド: {}台",
                mouse.0,
                mouse.1,
                dx.joypad_num()?
            ),
            white,
        )
    }
}

fn main() -> Result<(), Error> {
    let dx = Dx::builder()
        .window_mode(true)
        .graph_mode(WIDTH as u32, HEIGHT as u32)
        .main_window_text("入力のサンプル")
        .init()?;

    let mut sample = Sample::new(&dx)?;
    while dx.process_message()? && !dx.check_hit_key(KeyInput::Escape)? {
        dx.clear_draw_screen()?;
        sample.update(&dx)?;
        dx.screen_flip()?;
    }
    dx.end()
}
