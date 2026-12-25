//! Ogg Theoraの動画の再生の試験。
//!
//! 期待する画素は、公式のライブラリの復号結果と仕様の変換の式から、期待する標本は、音声だけを読んだものから決める。
//! 再生の時刻は、時計を止めて1つずつ進める。形式によらない動作は`movie.rs`で確かめる。
#![cfg(windows)]

mod common;
/// Ogg TheoraとOgg Vorbisのデータの組み立て。
#[path = "../../dxrust-codec/tests/common/mod.rs"]
mod data;

use std::{
    io::{self, Cursor, Read, Seek, SeekFrom},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use common::TempDir;
use data::{
    ogg::{self, Page, shift, small_packets},
    theora::{self, Frame, delta, key, uniform},
};
use dxrust::{
    BaseImage,
    ColorData,
    Dx,
    DxBuilder,
    Error,
    FileIoError,
    FindIterator,
    ImageError,
    Movie,
    MovieDecodeError,
    MovieError,
    OpenMovieOptions,
    PlayType,
    SoundDataError,
    Stream,
    StreamFunction,
    TheoraError,
    testing::{ManualSoundOutput, read_back_graph, set_movie_clock},
};
use dxrust_codec::vorbis::VorbisReader;

const BLOCK: usize = ManualSoundOutput::BLOCK_FRAMES;

/// `sound`が使う、1秒当たりの標本の数。ミキサーと同じなので、標本がそのまま出力される。
const RATE: usize = 44100;

/// `video`の1フレームに当たる標本の数。
const FRAME: usize = RATE / 10;

/// 音を鳴らさずに受け取り、時計を0で止めた`Dx`。
fn manual_with(builder: DxBuilder) -> (Dx, ManualSoundOutput) {
    let output = ManualSoundOutput::default();
    let dx = output.apply(builder).init().unwrap();
    set_movie_clock(&dx, Some(0));
    (dx, output)
}

fn manual() -> (Dx, ManualSoundOutput) {
    manual_with(common::builder())
}

fn open(dx: &Dx, bytes: &[u8]) -> Movie {
    open_with(dx, bytes, &OpenMovieOptions::default()).unwrap()
}

fn open_with(dx: &Dx, bytes: &[u8], options: &OpenMovieOptions) -> Result<Movie, Error> {
    dx.open_movie_to_graph_from_mem(bytes, options)
}

/// 時計を`milli_seconds`にして、メッセージを処理する。
#[track_caller]
fn process(dx: &Dx, milli_seconds: u64) {
    set_movie_clock(dx, Some(milli_seconds * 1000));
    assert_eq!(dx.process_message(), Ok(true));
}

/// 毎秒10フレームで、大きさが16×16の映像の設定。
fn video_config() -> theora::Config {
    let mut config = theora::small_config(1, 1);
    config.frame_rate = [10, 1];
    config
}

/// フレームごとの輝度。隣り合うフレームと異なる。
fn level(frame: u64) -> i32 {
    50 + frame as i32 * 10
}

/// 最初のフレームの書かれた時刻が`first`フレームの、1つのパケットが1ページに入る映像。
fn video(first: i64, count: u64) -> Vec<Page> {
    let config = video_config();
    let mut pages = config.pages(1, 1, &[]);
    for frame in 0..count {
        // キーフレームは4フレームごとに置く。
        let key_frame = frame / 4 * 4;
        let packet = if frame == key_frame {
            key(&config, level(frame))
        } else {
            delta(&config, level(frame) - level(frame - 1))
        };
        let granule = config.granule(first + key_frame as i64, first + frame as i64);
        pages.push(Page::new(0, granule, 1, pages.len() as u32, &[&packet]));
    }
    pages
}

fn sound_config() -> ogg::Config {
    let mut config = ogg::small_config();
    config.rate = RATE as u32;
    config
}

/// どの範囲も異なる、`blocks`×128サンプルのモノラルの音声。
fn sound(blocks: usize) -> Vec<Page> {
    sound_config().pages(2, &small_packets(&vec![1; blocks + 1]))
}

/// 1秒より少し長い音声。
const SECOND: usize = 350;

/// 同時に流れるストリームを1つにまとめる。始まりのページを先に並べる。
fn mux(streams: &[&[Page]]) -> Vec<u8> {
    let first = streams.iter().map(|pages| pages[0].clone());
    let rest = streams.iter().flat_map(|pages| pages[1..].iter().cloned());
    Page::join(&first.chain(rest).collect::<Vec<_>>())
}

/// 音声だけを読んだ標本。チャンネルの順に並ぶ。
fn samples(pages: &[Page]) -> Vec<f32> {
    let mut reader = VorbisReader::new(Cursor::new(Page::join(pages))).unwrap();
    let total = reader.total_samples() as usize;
    let mut samples = vec![0.0; total * usize::from(reader.format().channels)];
    assert_eq!(reader.read(&mut samples), Ok(total));
    samples
}

/// 続きの1ブロックが、`samples`の`start`からの標本で、`samples`の外では無音であることを確かめる。
#[track_caller]
fn assert_sound(output: &ManualSoundOutput, samples: &[f32], start: isize) {
    for (position, block) in (start..).zip(output.render(1)) {
        let expected = usize::try_from(position)
            .ok()
            .and_then(|position| samples.get(position))
            .copied()
            .unwrap_or(0.0);
        assert_eq!(block, [expected; 2], "{position}");
    }
}

/// 再生中の動画を`frame`に移し、そこから2フレーム分の音声が、`samples`と同じことを確かめる。
///
/// 位置を変えるたびに、これより長い音声が溜まるまで待つので、復号の速さによらない。
#[track_caller]
fn assert_sound_from(
    dx: &Dx,
    output: &ManualSoundOutput,
    movie: &Movie,
    samples: &[f32],
    frame: usize,
) {
    dx.seek_movie_to_graph_to_frame(movie, frame as u64)
        .unwrap();
    for block in 0..2 * FRAME / BLOCK {
        assert_sound(output, samples, (frame * FRAME + block * BLOCK) as isize);
    }
}

#[track_caller]
fn assert_silent(output: &ManualSoundOutput) {
    assert_eq!(output.render(1), [[0.0; 2]; BLOCK]);
}

/// 仕様の4.2節と4.3節の式で変換した、赤、緑、青の値。
fn rgb([y, u, v]: [u8; 3]) -> [f64; 3] {
    let [y, u, v] = [y, u, v].map(f64::from);
    let (y, pb, pr) = ((y - 16.0) / 219.0, (u - 128.0) / 224.0, (v - 128.0) / 224.0);
    [
        y + 1.402 * pr,
        y - (1.772 * 0.114 * pb + 1.402 * 0.299 * pr) / 0.587,
        y + 1.772 * pb,
    ]
    .map(|value| (value * 255.0).clamp(0.0, 255.0))
}

/// `actual`が`expected`に最も近い整数かを確かめる。加えた値は、固定小数点数で計算することによる誤差の上限。
#[track_caller]
fn assert_nearest(actual: u8, expected: f64) {
    assert!(
        (f64::from(actual) - expected).abs() <= 0.500_001,
        "{actual} {expected}"
    );
}

/// 再生位置と、一様な画像の輝度を確かめる。色差は、どちらも128ではないので、緑の値で比べる。
#[track_caller]
fn assert_frame(dx: &Dx, movie: &Movie, frame: u64) {
    assert_eq!(dx.tell_movie_to_graph_to_frame(movie), Ok(frame));
    assert_level(dx, movie, level(frame));
}

/// どの面も`level`の、一様な画像であることを確かめる。
#[track_caller]
fn assert_level(dx: &Dx, movie: &Movie, level: i32) {
    let image = read_back_graph(dx, movie.graph(), 0).unwrap();
    assert_eq!((image.width, image.height), (16, 16));
    let first = image.pixel(0, 0);
    common::assert_pixels(&image, |_, _| first);
    for (actual, expected) in first.into_iter().zip(rgb([level as u8; 3])) {
        assert_nearest(actual, expected);
    }
    assert_eq!(first[3], 255);
}

/// 公式の符号化器で作った動画と、その復号結果。
struct Encoded {
    movie: &'static [u8],
    yuv: &'static [u8],
    width: usize,
    height: usize,
    /// 色差の面で、横と縦の画素を半分に間引いていれば1。
    halves: [usize; 2],
}

macro_rules! encoded {
    ($name:literal, $width:literal, $height:literal, $halves:expr) => {
        Encoded {
            movie: include_bytes!(concat!(
                "../../dxrust-codec/tests/data/theora/",
                $name,
                ".ogv"
            )),
            yuv: include_bytes!(concat!(
                "../../dxrust-codec/tests/data/theora/",
                $name,
                ".yuv"
            )),
            width: $width,
            height: $height,
            halves: $halves,
        }
    };
}

const ENCODED: [Encoded; 3] = [
    encoded!("yuv420", 64, 48, [1, 1]),
    encoded!("yuv422", 48, 64, [1, 0]),
    encoded!("yuv444", 48, 32, [0, 0]),
];

impl Encoded {
    /// 色差の面の、幅と高さ。
    fn chroma(&self) -> [usize; 2] {
        [self.width >> self.halves[0], self.height >> self.halves[1]]
    }

    /// 1つのフレームのバイト数。
    fn frame_len(&self) -> usize {
        let [width, height] = self.chroma();
        self.width * self.height + 2 * width * height
    }

    /// `frame`番目の画像の、位置(x, y)の赤、緑、青。
    fn pixel(&self, frame: usize, x: usize, y: usize) -> [f64; 3] {
        let [width, height] = self.chroma();
        let image = &self.yuv[frame * self.frame_len()..][..self.frame_len()];
        let (luma, rest) = image.split_at(self.width * self.height);
        let (u, v) = rest.split_at(width * height);
        let at = (y >> self.halves[1]) * width + (x >> self.halves[0]);
        rgb([luma[y * self.width + x], u[at], v[at]])
    }
}

#[test]
fn 公式の復号結果と同じ画像を表示する() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    for encoded in ENCODED {
        let bytes = encoded.movie;
        let (width, height) = (encoded.width as u32, encoded.height as u32);
        assert_eq!(dx.movie_image_size_mem(bytes), Ok((width, height)));
        // この設定は、無圧縮の動画だけに働く。
        let options = OpenMovieOptions {
            color_a8r8g8b8: true,
            ..OpenMovieOptions::default()
        };
        let movie = open_with(&dx, bytes, &options).unwrap();
        assert_eq!(dx.graph_size(movie.graph()), Ok((width, height)));
        let total = dx.movie_total_frame_to_graph(&movie).unwrap();
        assert_eq!(total as usize, encoded.yuv.len() / encoded.frame_len());
        for frame in (0..total).chain((0..total).rev()) {
            dx.seek_movie_to_graph_to_frame(&movie, frame).unwrap();
            let (base, updated) = dx.movie_base_image_to_graph(&movie).unwrap();
            assert!(updated);
            assert_eq!(base.color_data(), ColorData::XRGB8);
            let image = read_back_graph(&dx, movie.graph(), 0).unwrap();
            assert_eq!((image.width, image.height), (width, height));
            for y in 0..encoded.height {
                for x in 0..encoded.width {
                    let actual = image.pixel(x as u32, y as u32);
                    let expected = encoded.pixel(frame as usize, x, y);
                    for (actual, expected) in actual.into_iter().zip(expected) {
                        assert_nearest(actual, expected);
                    }
                    assert_eq!(actual[3], 255);
                    let base = base.get_pixel(x as i32, y as i32).unwrap();
                    assert_eq!([base.r, base.g, base.b], actual[..3]);
                }
            }
        }
    }
}

#[test]
fn 右半分をアルファにする() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let options = OpenMovieOptions {
        right_image_alpha: true,
        ..OpenMovieOptions::default()
    };
    for encoded in ENCODED {
        let movie = open_with(&dx, encoded.movie, &options).unwrap();
        let half = encoded.width / 2;
        for frame in [0, 3, 5] {
            dx.seek_movie_to_graph_to_frame(&movie, frame as u64)
                .unwrap();
            let image = read_back_graph(&dx, movie.graph(), 0).unwrap();
            assert_eq!(
                (image.width as usize, image.height as usize),
                (half, encoded.height)
            );
            for y in 0..encoded.height {
                for x in 0..half {
                    let pixel = |x| encoded.pixel(frame, x, y);
                    let [red, green, blue] = pixel(x);
                    let [alpha, ..] = pixel(half + x);
                    let actual = image.pixel(x as u32, y as u32);
                    for (actual, expected) in actual.into_iter().zip([red, green, blue, alpha]) {
                        assert_nearest(actual, expected);
                    }
                }
            }
            // 全体の画像は、右半分を含む。
            let (base, _) = dx.movie_base_image_to_graph(&movie).unwrap();
            assert_eq!(
                (base.width(), base.height()),
                (encoded.width as u32, encoded.height as u32)
            );
        }
    }

    let mut config = video_config();
    config.picture = [1, 16, 3, 0];
    let result = open_with(&dx, &config.file(&[key(&config, 1)]), &options);
    assert_eq!(
        result.unwrap_err(),
        ImageError::InvalidSize {
            width: 0,
            height: 16
        }
        .into()
    );
}

#[test]
fn ファイルから開いて時計に合わせて進む() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let dir = TempDir::new();
    // 名前ではなく、内容で形式を決める。
    let path = dir.0.join("movie.mp4");
    std::fs::write(&path, mux(&[&video(0, 10)])).unwrap();
    assert_eq!(dx.movie_image_size_file(&path), Ok((16, 16)));
    let movie = dx.open_movie_to_graph(&path).unwrap();
    assert_eq!(dx.movie_total_frame_to_graph(&movie), Ok(10));
    assert_eq!(dx.one_frame_time_movie_to_graph(&movie), Ok(100_000));
    assert_frame(&dx, &movie, 0);
    dx.play_movie_to_graph(&movie, PlayType::Loop).unwrap();
    // 飛ばしたフレームを含めて復号し、終わりの次に先頭へ戻る。
    for (time, frame) in [
        (99, 0),
        (100, 1),
        (250, 2),
        (799, 7),
        (999, 9),
        (1000, 0),
        (1350, 3),
    ] {
        process(&dx, time);
        assert_frame(&dx, &movie, frame);
        assert_eq!(dx.movie_state_to_graph(&movie), Ok(true));
    }
    dx.pause_movie_to_graph(&movie).unwrap();
    dx.add_movie_frame_to_graph(&movie, 5).unwrap();
    assert_frame(&dx, &movie, 8);
    dx.add_movie_frame_to_graph(&movie, 3).unwrap();
    assert_frame(&dx, &movie, 1);
    dx.seek_movie_to_graph(&movie, 650).unwrap();
    assert_frame(&dx, &movie, 6);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    process(&dx, 1350 + 400);
    assert_frame(&dx, &movie, 9);
    assert_eq!(dx.movie_state_to_graph(&movie), Ok(false));
}

#[test]
fn 分数のフレームレートを使う() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let mut config = video_config();
    config.frame_rate = [30000, 1001];
    let packets: Vec<_> = (0..4).map(|frame| key(&config, level(frame))).collect();
    let movie = open(&dx, &config.file(&packets));
    assert_eq!(dx.one_frame_time_movie_to_graph(&movie), Ok(33_366));
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    for (time, frame) in [(33, 0), (34, 1), (66, 1), (67, 2), (100, 2), (101, 3)] {
        process(&dx, time);
        assert_frame(&dx, &movie, frame);
    }
}

#[test]
fn 画像が変わらないフレームでは更新とみなさない() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let config = video_config();
    let mut unchanged = Frame::inter(&config, 0, 0, &[]);
    unchanged.coded.fill(false);
    unchanged.modes.clear();
    let packets = [
        key(&config, 60),
        Vec::new(),
        unchanged.write(&config, uniform(0)),
        delta(&config, 5),
        delta(&config, 5),
    ];
    let mut pages = config.pages(1, 1, &packets);
    // 3番目のフレームは欠けている。
    pages.remove(2 + 3);
    let movie = open(&dx, &Page::join(&pages));
    assert!(dx.movie_base_image_to_graph(&movie).unwrap().1);
    dx.play_movie_to_graph(&movie, PlayType::Loop).unwrap();
    for (time, level, last_update) in [
        (100, 60, None),
        (200, 60, None),
        (300, 60, None),
        (400, 65, Some(400)),
        (450, 65, Some(400)),
        // 先頭に戻ると、同じ画像でも復号し直す。
        (500, 60, Some(500)),
        (800, 60, Some(500)),
    ] {
        process(&dx, time);
        assert_level(&dx, &movie, level);
        assert_eq!(
            dx.last_update_time_movie_to_graph(&movie),
            Ok(last_update),
            "{time}"
        );
        let (_, updated) = dx.movie_base_image_to_graph(&movie).unwrap();
        assert_eq!(updated, last_update == Some(time), "{time}");
    }
}

#[test]
fn 音声を映像と同じ位置から鳴らす() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = sound(SECOND);
    let samples = samples(&sound);
    assert!(samples.len() > 10 * FRAME);
    let expected = &samples[..10 * FRAME];
    assert_ne!(expected[..BLOCK], expected[FRAME..][..BLOCK]);
    let movie = open(&dx, &mux(&[&video(0, 10), &sound]));
    assert_silent(&output);
    dx.play_movie_to_graph(&movie, PlayType::Loop).unwrap();
    assert_sound(&output, expected, 0);
    // 位置を変えると、そのフレームの始まりから鳴る。音声が映像より長くても、動画の長さで終わる。
    for frame in (0..10).chain([7, 1, 9, 4]) {
        assert_sound_from(&dx, &output, &movie, expected, frame);
        assert_frame(&dx, &movie, frame as u64);
    }
    dx.seek_movie_to_graph_to_frame(&movie, 0).unwrap();
    // 映像が先頭に戻ると、音声も先頭から鳴る。
    process(&dx, 1050);
    assert_frame(&dx, &movie, 0);
    assert_sound(&output, expected, FRAME as isize / 2);
    // 止めると、音も止まる。
    process(&dx, 1230);
    dx.pause_movie_to_graph(&movie).unwrap();
    assert_silent(&output);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    assert_sound(&output, expected, 2 * FRAME as isize);
}

#[test]
fn 左右の異なるステレオの音声を鳴らす() {
    let _lock = common::lock();
    let (dx, output) = manual();
    // 毎秒44100標本の、9000標本の音声。
    let mut sound = Page::parse_all(include_bytes!(
        "../../dxrust-codec/tests/data/vorbis/stereo.ogg"
    ));
    for page in &mut sound {
        page.serial = 2;
    }
    let samples = samples(&sound);
    let (expected, _) = samples.as_chunks::<2>();
    assert_eq!(expected.len(), 9000);
    assert!(expected.iter().any(|[left, right]| left != right));
    let movie = open(&dx, &mux(&[&video(0, 3), &sound]));
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    // 最初に溜まるのを待つ8820標本まで。
    for (number, expected) in expected[..2 * FRAME].chunks(BLOCK).enumerate() {
        assert_eq!(output.render(1), expected, "{number}");
    }
}

#[test]
fn 書かれた時刻に音声を合わせる() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let whole = sound(SECOND);
    let samples = samples(&whole);
    // 映像が2フレーム(8820サンプル)遅れて始まる。音声の先頭は、映像より前にある。
    let movie = open(&dx, &mux(&[&video(2, 5), &whole]));
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    assert_sound(&output, &samples[2 * FRAME..], 0);
    dx.seek_movie_to_graph_to_frame(&movie, 3).unwrap();
    assert_sound(&output, &samples, 5 * FRAME as isize);
    drop(movie);

    // 音声が、映像より1000サンプル遅れて始まる。
    let mut late = whole.clone();
    shift(&mut late, 1000);
    let movie = open(&dx, &mux(&[&video(0, 10), &late]));
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    for block in 0..5 {
        assert_sound(&output, &samples, block * BLOCK as isize - 1000);
    }
    dx.seek_movie_to_graph_to_frame(&movie, 6).unwrap();
    assert_sound(&output, &samples, 6 * FRAME as isize - 1000);
    drop(movie);

    // ページが1つ失われる。その範囲だけが無音になり、後の音の時刻は変わらない。
    let mut lost = whole.clone();
    lost.remove(20);
    // 20番のページは、2番の128サンプルと、3番から19番の256サンプルずつの後にある。
    let gap = 128 + 17 * 256..128 + 18 * 256;
    let movie = open(&dx, &mux(&[&video(0, 10), &lost]));
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    let rendered: Vec<_> = (0..20).flat_map(|_| output.render(1)).collect();
    for (position, block) in rendered.into_iter().enumerate() {
        // 欠けた範囲の直後のブロックは、前のブロックと正しく重ねられない。
        if (gap.end..gap.end + 128).contains(&position) {
            continue;
        }
        let expected = if gap.contains(&position) {
            0.0
        } else {
            samples[position]
        };
        assert_eq!(block, [expected; 2], "{position}");
    }
}

#[test]
fn つながれた動画を続けて再生する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    // 1つ目の音声は映像より長く、2つ目の音声は短い。
    let (long, short) = (sound(80), sound(10));
    let bytes = [
        mux(&[&video(0, 2), &long]),
        mux(&[&video(0, 3), &short]),
        mux(&[&video(0, 2), &long]),
    ]
    .concat();
    let movie = open(&dx, &bytes);
    assert_eq!(dx.movie_total_frame_to_graph(&movie), Ok(7));
    let (long, short) = (samples(&long), samples(&short));
    assert!(long.len() > 2 * FRAME && short.len() < 3 * FRAME);
    let mut expected = long[..2 * FRAME].to_vec();
    expected.extend(&short);
    expected.resize(5 * FRAME, 0.0);
    expected.extend(&long[..2 * FRAME]);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    for frame in 0..7 {
        assert_sound_from(&dx, &output, &movie, &expected, frame);
    }
    dx.seek_movie_to_graph_to_frame(&movie, 0).unwrap();
    for (time, value) in [(100, 1), (200, 0), (450, 2), (500, 0), (650, 1)] {
        process(&dx, time);
        assert_level(&dx, &movie, level(value));
    }
}

#[test]
fn 音を使わない設定では映像だけを再生する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, output) = manual_with(
        common::builder()
            .not_sound(true)
            .out_application_log_valid_flag(true)
            .application_log_save_directory(&dir.0),
    );
    let movie = open(&dx, &mux(&[&video(0, 3), &sound(4)]));
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    process(&dx, 100);
    assert_frame(&dx, &movie, 1);
    assert_eq!(output.attempts(), 0);
    drop(movie);
    dx.end().unwrap();
    // 設定のとおりなので、使えない原因として出力しない。
    let log = std::fs::read_to_string(dir.0.join("Log.txt")).unwrap();
    assert!(!log.contains("音声を使えません"), "{log}");
}

#[test]
fn キャプチャの間に開いた動画の音声を元に戻した後に鳴らす() {
    let _lock = common::lock();
    let (dx, output) = manual();
    dx.set_enable_sound_capture_flag(true).unwrap();
    let sound = sound(SECOND);
    let samples = samples(&sound);
    let movie = open(&dx, &mux(&[&video(0, 3), &sound]));
    dx.set_enable_sound_capture_flag(false).unwrap();
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    assert_sound(&output, &samples[..3 * FRAME], 0);
}

#[test]
fn 音声だけを使えなければ原因をログに出力する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, output) = manual_with(
        common::builder()
            .out_application_log_valid_flag(true)
            .application_log_save_directory(&dir.0),
    );
    let mut fast = sound_config();
    fast.rate = 768_001;
    let mut broken = sound(4);
    let len = broken[1].body.len();
    broken[1].body[len - 10..].fill(0xFF);
    for sound in [fast.pages(2, &small_packets(&[1; 4])), broken] {
        let movie = open(&dx, &mux(&[&video(0, 3), &sound]));
        dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
        assert_silent(&output);
        process(&dx, 100);
        assert_frame(&dx, &movie, 1);
        set_movie_clock(&dx, Some(0));
    }
    // 音声がないだけなら、何も出力しない。
    let movie = open(&dx, &mux(&[&video(0, 3)]));
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    assert_silent(&output);
    drop(movie);
    dx.end().unwrap();
    let log = std::fs::read_to_string(dir.0.join("Log.txt")).unwrap();
    let lines: Vec<_> = (log.lines())
        .filter(|line| line.contains("音声を使えません"))
        .collect();
    assert_eq!(lines.len(), 2, "{log}");
    assert!(lines[0].contains("768001Hz"), "{}", lines[0]);
    assert!(lines[1].contains("Ogg Vorbis"), "{}", lines[1]);
}

#[test]
fn 音声が扱える周波数の上限() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let mut fast = sound_config();
    fast.rate = 768_000;
    let sound = fast.pages(2, &small_packets(&[1; 100]));
    let movie = open(&dx, &mux(&[&video(0, 3), &sound]));
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    assert_ne!(output.render(1), [[0.0; 2]; BLOCK]);
}

#[test]
fn 映像を読めないファイルを開けない() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let options = OpenMovieOptions::default();
    let error = |bytes: &[u8]| {
        let error = open_with(&dx, bytes, &options).unwrap_err();
        assert_eq!(dx.movie_image_size_mem(bytes), Err(error.clone()));
        error
    };
    // ヘッダーだけで、フレームがない。
    let empty = mux(&[&video(0, 0), &sound(4)]);
    assert_eq!(error(&empty), MovieError::NoVideoStream.into());
    // 設定ヘッダーが途中で終わっている。
    let mut config = video_config();
    let mut pages = config.pages(1, 1, &[key(&config, 1)]);
    pages[1].flags = 0;
    pages.remove(2);
    let [_, comment, setup] = config.headers();
    pages[1] = Page::new(0, 0, 1, 1, &[&comment, &setup[..20]]);
    let result = error(&Page::join(&pages));
    assert!(
        matches!(
            result,
            Error::Movie(MovieError::Open(MovieDecodeError::Theora(
                TheoraError::InvalidData { .. }
            )))
        ),
        "{result:?}"
    );
    config.version = [3, 3, 0];
    let result = error(&config.file(&[]));
    assert!(
        matches!(
            result,
            Error::Movie(MovieError::Open(MovieDecodeError::Theora(
                TheoraError::Unsupported { .. }
            )))
        ),
        "{result:?}"
    );
    // 音声だけのファイルは、Ogg Theoraの動画ではない。
    let result = error(&Page::join(&sound(4)));
    assert!(
        matches!(
            result,
            Error::Movie(MovieError::Open(MovieDecodeError::Os(_)) | MovieError::NoVideoStream)
        ),
        "{result:?}"
    );
}

/// 読み取りを途中から失敗させられる、メモリにあるファイル。
struct Switchable {
    data: Arc<[u8]>,
    fails: Arc<AtomicU32>,
    /// 開いていて、まだ破棄されていないストリームの数。
    streams: Arc<AtomicU32>,
}

/// すべて読める。
const NORMAL: u32 = 0;
/// すべて失敗する。
const FAIL: u32 = 1;
/// 2つ目に開かれたストリームだけが失敗する。1つの動画では、音声に当たる。
const FAIL_SOUND: u32 = 2;

struct SwitchableStream {
    file: Cursor<Arc<[u8]>>,
    fails: Arc<AtomicU32>,
    streams: Arc<AtomicU32>,
    is_sound: bool,
}

impl StreamFunction for Switchable {
    fn open(&self, _: &Path) -> io::Result<Box<dyn Stream>> {
        Ok(Box::new(SwitchableStream {
            file: Cursor::new(Arc::clone(&self.data)),
            fails: Arc::clone(&self.fails),
            is_sound: self.streams.fetch_add(1, Ordering::SeqCst) == 1,
            streams: Arc::clone(&self.streams),
        }))
    }

    fn current_dir(&self) -> io::Result<std::path::PathBuf> {
        Ok("C:\\".into())
    }

    fn find(&self, _: &Path) -> io::Result<FindIterator> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl Drop for SwitchableStream {
    fn drop(&mut self) {
        self.streams.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Read for SwitchableStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.fails.load(Ordering::SeqCst) {
            FAIL => Err(io::ErrorKind::PermissionDenied.into()),
            FAIL_SOUND if self.is_sound => Err(io::ErrorKind::PermissionDenied.into()),
            _ => self.file.read(buffer),
        }
    }
}

impl Seek for SwitchableStream {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.file.seek(position)
    }
}

/// `data`を返す読み込み方法に変え、失敗の設定と、開いているストリームの数を返す。
fn switchable(dx: &Dx, data: Vec<u8>) -> (Arc<AtomicU32>, Arc<AtomicU32>) {
    let (fails, streams) = (Arc::default(), Arc::default());
    dx.change_stream_function(Some(Arc::new(Switchable {
        data: data.into(),
        fails: Arc::clone(&fails),
        streams: Arc::clone(&streams),
    })));
    (fails, streams)
}

/// 大きすぎて、一度に先読みできない動画。フレームの画像は、すべて異なる。
fn large_video() -> Vec<Page> {
    let mut config = theora::small_config(8, 8);
    config.frame_rate = [10, 1];
    let mut random = ogg::Random(1);
    let packets: Vec<_> = (0..40)
        .map(|_| {
            Frame::intra(&config, 0).write_tokens(&config, |_| theora::Token {
                kind: 20,
                extra: random.below(32),
            })
        })
        .collect();
    let pages = config.pages(1, 1, &packets);
    assert!(Page::join(&pages).len() > 1 << 20);
    pages
}

fn is_denied(error: &MovieDecodeError) -> bool {
    matches!(error, MovieDecodeError::Read(source) if source.kind() == io::ErrorKind::PermissionDenied)
}

#[test]
fn 曲が終わるのを待つ間に動画の読み取りに失敗すると曲を止める() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let music = dx
        .load_music_mem_by_mem_image(&common::sound::mono(&[1; RATE]))
        .unwrap();
    let (fails, _) = switchable(&dx, Page::join(&large_video()));
    let movie = dx.open_movie_to_graph("a.ogv").unwrap();
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    fails.store(FAIL, Ordering::SeqCst);
    set_movie_clock(&dx, Some(3_000_000));
    // 音を受け取らないので、失敗しなければ戻らない。
    assert!(matches!(
        dx.play_music_mem(&music, PlayType::Normal),
        Err(Error::Movie(MovieError::Decode { .. }))
    ));
    assert_eq!(dx.check_music_mem(&music), Ok(false));
}

#[test]
fn 映像の読み取りに失敗すると止まり読めるようになれば続けられる() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let (fails, streams) = switchable(&dx, Page::join(&large_video()));
    let movie = dx.open_movie_to_graph("a.ogv").unwrap();
    // 音声がないので、開いているのは映像だけ。
    assert_eq!(streams.load(Ordering::SeqCst), 1);
    dx.seek_movie_to_graph_to_frame(&movie, 30).unwrap();
    let (expected, _) = dx.movie_base_image_to_graph(&movie).unwrap();
    dx.seek_movie_to_graph_to_frame(&movie, 0).unwrap();
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    fails.store(FAIL, Ordering::SeqCst);
    set_movie_clock(&dx, Some(3_000_000));
    let Err(Error::Movie(MovieError::Decode { path, source })) = dx.process_message() else {
        panic!("失敗しません");
    };
    assert_eq!(path.as_deref(), Some(Path::new("a.ogv")));
    assert!(is_denied(&source), "{source:?}");
    assert_eq!(dx.movie_state_to_graph(&movie), Ok(false));
    fails.store(NORMAL, Ordering::SeqCst);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    assert_eq!(dx.tell_movie_to_graph_to_frame(&movie), Ok(30));
    let (actual, _) = dx.movie_base_image_to_graph(&movie).unwrap();
    assert_eq!(BaseImage::data(&actual), expected.data());
    drop(movie);
    assert_eq!(streams.load(Ordering::SeqCst), 0);

    fails.store(FAIL, Ordering::SeqCst);
    let Err(Error::Movie(MovieError::Open(source))) = dx.open_movie_to_graph("a.ogv") else {
        panic!("失敗しません");
    };
    assert!(is_denied(&source), "{source:?}");
    assert_eq!(source.to_string(), "動画ファイルを読み取れません");
    assert_eq!(streams.load(Ordering::SeqCst), 0);
}

#[test]
fn 音声だけを読めなくなっても映像は続く() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, output) = manual_with(
        common::builder()
            .out_application_log_valid_flag(true)
            .application_log_save_directory(&dir.0),
    );
    // 4秒の音声。約1秒より先は、鳴らすまで復号しない。
    let mut sound = sound(4 * SECOND);
    let samples = samples(&sound);
    // 音声の間に映像を挟み、先読みで残りの音声を読み終えないようにする。
    let video = large_video();
    let mut pages = vec![
        video[0].clone(),
        sound.remove(0),
        video[1].clone(),
        sound.remove(0),
    ];
    let per_frame = sound.len().div_ceil(40);
    for (frame, sound) in video[2..].iter().zip(sound.chunks(per_frame)) {
        pages.push(frame.clone());
        pages.extend_from_slice(sound);
    }
    let (fails, streams) = switchable(&dx, Page::join(&pages));
    let movie = dx.open_movie_to_graph("a.ogv").unwrap();
    assert_eq!(streams.load(Ordering::SeqCst), 2);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    assert_sound(&output, &samples, 0);
    fails.store(FAIL_SOUND, Ordering::SeqCst);
    let text = "動画`a.ogv`の音声を途中から使えません: ";
    let read_log = || std::fs::read_to_string(dir.0.join("Log.txt")).unwrap();
    let start = Instant::now();
    while !read_log().contains(text) {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(2));
        output.render(1);
        assert_eq!(dx.process_message(), Ok(true));
    }
    // 溜めた分を使い切ると、無音になる。
    output.render(200);
    assert_silent(&output);
    assert_eq!(dx.movie_state_to_graph(&movie), Ok(true));
    fails.store(NORMAL, Ordering::SeqCst);
    dx.seek_movie_to_graph_to_frame(&movie, 20).unwrap();
    assert_sound(&output, &samples, 20 * FRAME as isize);
    dx.end().unwrap();
    let log = read_log();
    let mut lines = log.lines().filter(|line| line.contains(text));
    let source = FileIoError::from(io::Error::from(io::ErrorKind::PermissionDenied));
    let line = lines.next().unwrap();
    assert!(
        line.ends_with(&format!("{text}動画ファイルを読み取れません: {source}")),
        "{line}"
    );
    assert_eq!(lines.next(), None);
}

#[test]
fn エラーの原因を区別する() {
    let file_error = FileIoError::from(io::Error::from(io::ErrorKind::PermissionDenied));
    let read = MovieDecodeError::Read(file_error.clone());
    let theora = TheoraError::Read {
        source: file_error.clone(),
    };
    assert_eq!(MovieDecodeError::from(theora), read);
    let sound = SoundDataError::Read { source: file_error };
    assert_eq!(MovieDecodeError::from(sound), read);
    assert_eq!(
        MovieDecodeError::from(TheoraError::OutOfMemory),
        MovieDecodeError::Theora(TheoraError::OutOfMemory)
    );
    assert_eq!(
        MovieDecodeError::from(SoundDataError::OutOfMemory),
        MovieDecodeError::Sound(SoundDataError::OutOfMemory)
    );
}
