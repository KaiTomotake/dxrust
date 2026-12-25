//! 音のサンプル。曲を繰り返し再生し、キーを押すと効果音を鳴らす。
//!
//! 実行方法: `cargo run --example sound`

use dxrust::{Dx, Error, KeyInput, PlayType, Rect, ShapeStyle, Sound, SoundOutput, get_color};

/// 曲と効果音。
///
/// どのフォルダーからでも実行できるように、このPCでの絶対パスを使う。配布するプログラムでは、素材を一緒に置いて相対パスで開く。
/// 相対パスは、実行したときのフォルダーが基準になる。
const BGM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/assets/bgm.wav");
const JUMP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/assets/jump.wav");
/// 音量の最大値と、1フレームに変える量。
const MAX_VOLUME: u32 = 255;
const VOLUME_STEP: u32 = 5;

/// 読み込んだ音と、曲の音量。
pub struct Sample {
    bgm: Sound,
    jump: Sound,
    volume: u32,
    was_space_hit: bool,
}

impl Sample {
    /// 音を読み込み、曲の再生を始める。
    pub fn new(dx: &Dx) -> Result<Self, Error> {
        let bgm = dx.load_bgm(BGM)?;
        let jump = dx.load_sound_mem(JUMP)?;
        let volume = 160;
        dx.change_volume_sound_mem(volume, &bgm)?;
        dx.play_sound_mem(&bgm, PlayType::Loop, true)?;
        Ok(Self {
            bgm,
            jump,
            volume,
            was_space_hit: false,
        })
    }

    /// 1フレーム分だけ進め、描画する。
    pub fn update(&mut self, dx: &Dx) -> Result<(), Error> {
        // 押した瞬間だけ鳴らす。
        let is_space_hit = dx.check_hit_key(KeyInput::Space)?;
        if is_space_hit && !self.was_space_hit {
            dx.play_sound_mem(&self.jump, PlayType::Back, true)?;
        }
        self.was_space_hit = is_space_hit;

        let volume = if dx.check_hit_key(KeyInput::Up)? {
            (self.volume + VOLUME_STEP).min(MAX_VOLUME)
        } else if dx.check_hit_key(KeyInput::Down)? {
            self.volume.saturating_sub(VOLUME_STEP)
        } else {
            self.volume
        };
        if volume != self.volume {
            self.volume = volume;
            dx.change_volume_sound_mem(volume, &self.bgm)?;
        }

        let white = get_color(255, 255, 255);
        dx.draw_string(
            40,
            40,
            "スペースキー: 効果音  上下の矢印キー: 曲の音量  Escキー: 終了",
            white,
        )?;
        dx.draw_string(40, 100, format_args!("音量: {}", self.volume), white)?;
        let bar = Rect::new(40, 128, 40 + self.volume as i32 * 2, 152);
        dx.draw_box(bar, get_color(64, 192, 96), ShapeStyle::Fill)?;

        // 再生位置は、ミリ秒で得られる。
        let time = dx.sound_current_time(&self.bgm)?;
        let total = dx.sound_total_time(&self.bgm)?;
        dx.draw_string(
            40,
            180,
            format_args!("再生位置: {time} / {total}ミリ秒"),
            white,
        )
    }
}

fn main() -> Result<(), Error> {
    let dx = Dx::builder()
        .window_mode(true)
        .graph_mode(640, 240)
        .main_window_text("音のサンプル")
        // 音の機器がないPCでも、無音のまま続ける。
        .sound_output(&[SoundOutput::XAudio2, SoundOutput::Silent])
        .init()?;

    let mut sample = Sample::new(&dx)?;
    while dx.process_message()? && !dx.check_hit_key(KeyInput::Escape)? {
        dx.clear_draw_screen()?;
        sample.update(&dx)?;
        dx.screen_flip()?;
    }
    dx.end()
}
