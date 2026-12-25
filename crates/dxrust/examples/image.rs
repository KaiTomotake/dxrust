//! 画像のサンプル。画像を分割して読み込み、動かし、拡大、回転、半透明で描く。
//!
//! 実行方法: `cargo run --example image`

use dxrust::{
    BlendMode,
    Dx,
    Error,
    Graph,
    GraphDivision,
    KeyInput,
    Rect,
    RotaGraphStyle,
    get_color,
};

/// 32×48のコマが、横に4つ並んだ画像。
///
/// どのフォルダーからでも実行できるように、このPCでの絶対パスを使う。配布するプログラムでは、素材を一緒に置いて相対パスで開く。
/// 相対パスは、実行したときのフォルダーが基準になる。
const CHARACTER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/assets/character.png");
/// 1つのコマを表示するフレームの数。
const FRAMES_PER_IMAGE: usize = 8;

/// 読み込んだ画像と、経過したフレームの数。
pub struct Sample {
    character: Vec<Graph>,
    frame: usize,
}

impl Sample {
    /// 画像を読み込む。
    pub fn new(dx: &Dx) -> Result<Self, Error> {
        let division = GraphDivision::new(4, 4, 1, 32, 48);
        Ok(Self {
            character: dx.load_div_graph(CHARACTER, &division)?,
            frame: 0,
        })
    }

    /// 1フレーム分だけ進め、描画する。
    pub fn update(&mut self, dx: &Dx) -> Result<(), Error> {
        let white = get_color(255, 255, 255);
        let graph = &self.character[self.frame / FRAMES_PER_IMAGE % self.character.len()];
        self.frame += 1;

        dx.draw_string(32, 24, "そのまま", white)?;
        dx.draw_graph(48, 64, graph, true)?;

        dx.draw_string(160, 24, "左右の反転", white)?;
        dx.draw_reverse_graph(184, 64, (true, false), graph, true)?;

        dx.draw_string(288, 24, "拡大", white)?;
        dx.draw_extend_graph(Rect::new(288, 64, 288 + 96, 64 + 144), graph, true)?;

        dx.draw_string(448, 24, "回転", white)?;
        let style = RotaGraphStyle::new(2.0, self.frame as f64 * 0.05);
        dx.draw_rota_graph(512, 136, &style, graph, true)?;

        // 不透明度を変えて、重ねて描く。
        dx.draw_string(32, 248, "半透明", white)?;
        for (index, alpha) in [64, 128, 192, 255].into_iter().enumerate() {
            dx.set_draw_blend_mode(BlendMode::Alpha, alpha);
            dx.draw_graph(48 + index as i32 * 48, 288, graph, true)?;
        }
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);

        // 右へ歩き、画面の外に出たら左から戻る。
        let x = (self.frame as i32 * 2) % (640 + 32) - 32;
        dx.draw_graph(x, 400, graph, true)
    }
}

fn main() -> Result<(), Error> {
    let dx = Dx::builder()
        .window_mode(true)
        .graph_mode(640, 480)
        .main_window_text("画像のサンプル")
        .init()?;
    dx.set_background_color(32, 64, 96, 255);

    let mut sample = Sample::new(&dx)?;
    while dx.process_message()? && !dx.check_hit_key(KeyInput::Escape)? {
        dx.clear_draw_screen()?;
        sample.update(&dx)?;
        dx.screen_flip()?;
    }
    dx.end()
}
