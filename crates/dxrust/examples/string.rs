//! 文字のサンプル。大きさや縁を変えたフォント、数値、中央揃え、回転、縦書きで文字列を描く。
//!
//! 実行方法: `cargo run --example string`

use dxrust::{
    Dx,
    Error,
    Font,
    FontOptions,
    FontType,
    KeyInput,
    RotaStringOptions,
    StringColor,
    get_color,
};

/// 画面の幅。
const WIDTH: i32 = 640;

/// 作ったフォントと、経過したフレームの数。
pub struct Sample {
    title: Font,
    frame: u32,
}

impl Sample {
    /// フォントを作る。
    pub fn new(dx: &Dx) -> Result<Self, Error> {
        let title = dx.create_font_to_handle(&FontOptions {
            size: 48,
            font_type: FontType::AntiAliasing4x4,
            edge_size: 2,
            ..FontOptions::default()
        })?;
        Ok(Self { title, frame: 0 })
    }

    /// 1フレーム分だけ進め、描画する。
    pub fn update(&mut self, dx: &Dx) -> Result<(), Error> {
        self.frame += 1;
        let white = get_color(255, 255, 255);

        // 縁のある大きな文字を、画面の中央に揃える。
        let text = "dxrust";
        let width = dx.draw_string_width_to_handle(text, &self.title)?;
        let color = StringColor {
            body: get_color(255, 224, 64),
            edge: get_color(192, 64, 0),
        };
        dx.draw_string_to_handle((WIDTH - width) / 2, 40, text, color, &self.title)?;

        // 既定のフォントで描く。値は`format_args!`で埋め込む。
        dx.draw_string(40, 140, "改行を含む文字列も\n描けます", white)?;
        // 1秒に60フレームのディスプレイで動かしたときの秒数。
        let seconds = f64::from(self.frame) / 60.0;
        dx.draw_string(
            40,
            200,
            format_args!("{}フレーム({seconds:.1}秒)", self.frame),
            get_color(128, 255, 128),
        )?;

        let style = RotaStringOptions {
            ex_rate: (2.0, 2.0),
            rot_angle: f64::from(self.frame) * 0.02,
            ..RotaStringOptions::default()
        };
        dx.draw_rota_string(320, 340, &style, "回転", white)?;

        // 名前が`@`で始まる縦書き用のフォントを使うと、文字も縦書きの向きになる。
        dx.draw_v_string(600, 140, "縦書きの文字列", white)
    }
}

fn main() -> Result<(), Error> {
    let dx = Dx::builder()
        .window_mode(true)
        .graph_mode(WIDTH as u32, 480)
        .main_window_text("文字のサンプル")
        .init()?;

    let mut sample = Sample::new(&dx)?;
    while dx.process_message()? && !dx.check_hit_key(KeyInput::Escape)? {
        dx.clear_draw_screen()?;
        sample.update(&dx)?;
        dx.screen_flip()?;
    }
    dx.end()
}
