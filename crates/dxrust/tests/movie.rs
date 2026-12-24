//! 動画の再生の試験。
//!
//! 画素と標本は、無圧縮のAVIで正確に確かめる。再生の時刻は、時計を止めて1つずつ進める。
#![cfg(windows)]

mod common;

use std::{
    cell::Cell,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use common::{
    TempDir,
    graph::{Rgba, clear, screen},
    movie::{SAMPLES_PER_SEC, Source},
};
use dxrust::{
    ColorData,
    CoreError,
    DrawScreen,
    Dx,
    DxBuilder,
    Error,
    FileError,
    FindIterator,
    HandleType,
    Movie,
    MovieError,
    MoviePlayType,
    OpenMovieOptions,
    PlayType,
    Rect,
    Stream,
    StreamFunction,
    testing::{
        ManualSoundOutput,
        read_back_graph,
        set_message_hook,
        set_movie_clock,
        sound_count,
        use_missing_sound_device,
    },
    windows::Win32::UI::{
        Input::KeyboardAndMouse::{SetKeyboardState, VK_Z},
        WindowsAndMessaging::{WM_ACTIVATE, WM_APP, WM_CLOSE},
    },
};

const BLOCK: usize = ManualSoundOutput::BLOCK_FRAMES;

/// 試験用の動画の大きさ。縦横の入れ替わりが分かるように、違う大きさにする。
const SIZE: (u32, u32) = (32, 18);

/// フレームと位置によって異なる色。
fn pixel(frame: u32, x: u32, y: u32) -> Rgba {
    [
        (10 + frame * 20) as u8,
        (x * 7) as u8,
        (y * 13) as u8,
        (frame * 3 + x + y * 4) as u8,
    ]
}

/// 毎秒10フレームで、10フレームの動画。
const SILENT: Source = Source {
    size: SIZE,
    rate: (10, 1),
    frame_num: 10,
    pixel,
    sound: None,
};

/// 左は位置に比例し、右は一定の音声が付いた、1秒の動画。
const WITH_SOUND: Source = Source {
    sound: Some(|position| [(position / 2) as i16, -4000]),
    ..SILENT
};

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

fn open(dx: &Dx, source: &Source) -> Movie {
    open_with(dx, source, &OpenMovieOptions::default())
}

fn open_with(dx: &Dx, source: &Source, options: &OpenMovieOptions) -> Movie {
    dx.open_movie_to_graph_from_mem(source.avi(32), options)
        .unwrap()
}

/// 時計を`milli_seconds`にして、メッセージを処理する。
#[track_caller]
fn process(dx: &Dx, milli_seconds: u64) {
    set_movie_clock(dx, Some(milli_seconds * 1000));
    assert_eq!(dx.process_message(), Ok(true));
}

fn position(dx: &Dx, movie: &Movie) -> (u64, bool) {
    (
        dx.tell_movie_to_graph_to_frame(movie).unwrap(),
        dx.movie_state_to_graph(movie).unwrap(),
    )
}

/// 再生位置が`frame`で、画像もそのフレームであることを確かめる。
#[track_caller]
fn assert_frame(dx: &Dx, movie: &Movie, frame: u32) {
    assert_eq!(dx.tell_movie_to_graph_to_frame(movie), Ok(u64::from(frame)));
    let image = read_back_graph(dx, movie.graph(), 0).unwrap();
    assert_eq!((image.width, image.height), SIZE);
    common::assert_pixels(&image, |x, y| opaque(pixel(frame, x, y)));
}

fn opaque([red, green, blue, _]: Rgba) -> Rgba {
    [red, green, blue, 255]
}

#[track_caller]
fn invalid_argument<T: std::fmt::Debug>(result: Result<T, Error>, expected: &str) {
    let Err(Error::Core(CoreError::InvalidArgument { name, .. })) = result else {
        panic!("{result:?}");
    };
    assert_eq!(name, expected);
}

#[test]
fn 開くと最初のフレームで止まっている() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &SILENT);
    assert_frame(&dx, &movie, 0);
    assert_eq!(dx.graph_size(movie.graph()), Ok(SIZE));
    assert_eq!(dx.movie_state_to_graph(&movie), Ok(false));
    assert_eq!(dx.tell_movie_to_graph(&movie), Ok(0));
    assert_eq!(dx.movie_total_frame_to_graph(&movie), Ok(10));
    assert_eq!(dx.one_frame_time_movie_to_graph(&movie), Ok(100_000));
    assert_eq!(dx.last_update_time_movie_to_graph(&movie), Ok(None));
    // 止まっている間は、時間が過ぎても進まない。
    process(&dx, 5000);
    assert_frame(&dx, &movie, 0);
    assert_eq!(dx.last_update_time_movie_to_graph(&movie), Ok(None));
}

#[test]
fn フレームレートを分数で扱う() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(
        &dx,
        &Source {
            rate: (30000, 1001),
            frame_num: 7,
            ..SILENT
        },
    );
    assert_eq!(dx.movie_total_frame_to_graph(&movie), Ok(7));
    assert_eq!(dx.one_frame_time_movie_to_graph(&movie), Ok(33_366));
    dx.seek_movie_to_graph_to_frame(&movie, 6).unwrap();
    // 6 × 1001 / 30 = 200.2
    assert_eq!(dx.tell_movie_to_graph(&movie), Ok(200));
    assert_frame(&dx, &movie, 6);
}

#[test]
fn メッセージの処理で時計に合わせて進む() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &SILENT);
    process(&dx, 700);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    assert_eq!(position(&dx, &movie), (0, true));
    process(&dx, 799);
    assert_frame(&dx, &movie, 0);
    assert_eq!(dx.last_update_time_movie_to_graph(&movie), Ok(None));
    process(&dx, 800);
    assert_frame(&dx, &movie, 1);
    assert_eq!(dx.last_update_time_movie_to_graph(&movie), Ok(Some(800)));
    process(&dx, 850);
    assert_eq!(dx.last_update_time_movie_to_graph(&movie), Ok(Some(800)));
    // 途中のフレームを飛ばす。
    process(&dx, 1230);
    assert_frame(&dx, &movie, 5);
    assert_eq!(dx.tell_movie_to_graph(&movie), Ok(500));
    assert_eq!(dx.last_update_time_movie_to_graph(&movie), Ok(Some(1230)));

    // 最後のフレームも、1フレームの時間だけ表示する。
    process(&dx, 1699);
    assert_eq!(position(&dx, &movie), (9, true));
    process(&dx, 1700);
    assert_eq!(position(&dx, &movie), (9, false));
    process(&dx, 9000);
    assert_frame(&dx, &movie, 9);
}

#[test]
fn 描いた動画が画面に出る() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &SILENT);
    // 画像の一部を使う画像も、一緒に更新される。
    let part = dx
        .derivation_graph(movie.graph(), Rect::new(4, 2, 12, 8))
        .unwrap();
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    process(&dx, 300);
    clear(&dx, [1, 2, 3, 0]);
    // 透過を有効にしても、アルファのない動画は不透明になる。
    dx.draw_graph(20, 10, movie.graph(), true).unwrap();
    dx.draw_graph(100, 100, &part, false).unwrap();
    common::assert_pixels(&screen(&dx), |x, y| {
        let inside = |left: u32, top: u32, width: u32, height: u32| {
            (left..left + width).contains(&x) && (top..top + height).contains(&y)
        };
        if inside(20, 10, 32, 18) {
            opaque(pixel(3, x - 20, y - 10))
        } else if inside(100, 100, 8, 6) {
            opaque(pixel(3, x - 96, y - 98))
        } else {
            [1, 2, 3, 0]
        }
    });
}

#[test]
fn 更新は先に呼んだ描画に影響しない() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &SILENT);
    clear(&dx, [0, 0, 0, 0]);
    dx.draw_graph(0, 0, movie.graph(), false).unwrap();
    dx.seek_movie_to_graph_to_frame(&movie, 4).unwrap();
    dx.draw_graph(50, 0, movie.graph(), false).unwrap();
    let image = screen(&dx);
    assert_eq!(image.pixel(3, 5), opaque(pixel(0, 3, 5)));
    assert_eq!(image.pixel(53, 5), opaque(pixel(4, 3, 5)));
}

#[test]
fn 繰り返し再生する() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &SILENT);
    dx.play_movie_to_graph(&movie, PlayType::Loop).unwrap();
    process(&dx, 950);
    assert_frame(&dx, &movie, 9);
    process(&dx, 1000);
    assert_frame(&dx, &movie, 0);
    assert_eq!(dx.last_update_time_movie_to_graph(&movie), Ok(Some(1000)));
    process(&dx, 1210);
    assert_frame(&dx, &movie, 2);
    // 1周を越えて、前より先のフレームに進む。
    process(&dx, 3550);
    assert_frame(&dx, &movie, 5);
    assert_eq!(dx.movie_state_to_graph(&movie), Ok(true));
}

#[test]
fn 止めた位置から続ける() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &SILENT);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    // 止めるときに、今の時刻まで進める。
    set_movie_clock(&dx, Some(250_000));
    dx.pause_movie_to_graph(&movie).unwrap();
    assert_eq!(position(&dx, &movie), (2, false));
    assert_frame(&dx, &movie, 2);
    process(&dx, 2000);
    assert_frame(&dx, &movie, 2);
    dx.play_movie_to_graph(&movie, PlayType::Normal).unwrap();
    process(&dx, 2100);
    assert_frame(&dx, &movie, 3);

    // 再生中に呼んでも、続きを再生し、繰り返しにもならない。
    process(&dx, 2150);
    dx.play_movie_to_graph(&movie, PlayType::Loop).unwrap();
    process(&dx, 2200);
    assert_frame(&dx, &movie, 4);
    process(&dx, 5000);
    assert_eq!(position(&dx, &movie), (9, false));
    // 終わった後は、最後のフレームだけを再生する。
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    process(&dx, 5099);
    assert_eq!(position(&dx, &movie), (9, true));
    process(&dx, 5100);
    assert_eq!(position(&dx, &movie), (9, false));
}

#[test]
fn 位置を変える() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &SILENT);
    for frame in [7, 3, 3, 9, 0] {
        dx.seek_movie_to_graph_to_frame(&movie, frame.into())
            .unwrap();
        assert_frame(&dx, &movie, frame);
    }
    for (time, frame) in [(999, 9), (0, 0), (199, 1), (200, 2)] {
        dx.seek_movie_to_graph(&movie, time).unwrap();
        assert_frame(&dx, &movie, frame);
    }
    assert_eq!(dx.movie_state_to_graph(&movie), Ok(false));
    invalid_argument(dx.seek_movie_to_graph(&movie, 1000), "time");
    invalid_argument(dx.seek_movie_to_graph(&movie, u64::MAX), "time");
    invalid_argument(dx.seek_movie_to_graph_to_frame(&movie, 10), "frame");
    assert_frame(&dx, &movie, 2);

    // 再生中は、移った先のフレームの始まりから続ける。
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    process(&dx, 50);
    dx.seek_movie_to_graph(&movie, 680).unwrap();
    assert_frame(&dx, &movie, 6);
    // 範囲の外を指定しても、再生は続く。
    invalid_argument(dx.seek_movie_to_graph_to_frame(&movie, 10), "frame");
    process(&dx, 149);
    assert_frame(&dx, &movie, 6);
    process(&dx, 150);
    assert_frame(&dx, &movie, 7);
    assert_eq!(dx.movie_state_to_graph(&movie), Ok(true));
}

#[test]
fn 止まっている動画を1フレームずつ進める() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &SILENT);
    for (add, frame) in [(1, 1), (0, 1), (5, 6), (3, 9), (1, 0), (12, 2), (9, 1)] {
        dx.add_movie_frame_to_graph(&movie, add).unwrap();
        assert_frame(&dx, &movie, frame);
    }
    dx.add_movie_frame_to_graph(&movie, u32::MAX).unwrap();
    // (1 + 4294967295) % 10
    assert_frame(&dx, &movie, 6);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    assert_eq!(
        dx.add_movie_frame_to_graph(&movie, 1),
        Err(MovieError::Playing.into())
    );
    // 失敗しても、再生は続く。
    process(&dx, 100);
    assert_frame(&dx, &movie, 7);
    assert_eq!(dx.movie_state_to_graph(&movie), Ok(true));
}

#[test]
fn 速度を変える() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &SILENT);
    dx.set_play_speed_rate_movie_to_graph(&movie, 0.5).unwrap();
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    process(&dx, 399);
    assert_frame(&dx, &movie, 1);
    process(&dx, 400);
    assert_frame(&dx, &movie, 2);
    dx.set_play_speed_rate_movie_to_graph(&movie, 2.0).unwrap();
    process(&dx, 449);
    assert_frame(&dx, &movie, 2);
    process(&dx, 450);
    assert_frame(&dx, &movie, 3);
    for invalid in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let result = dx.set_play_speed_rate_movie_to_graph(&movie, invalid);
        invalid_argument(result, "speed_rate");
    }
    process(&dx, 500);
    assert_frame(&dx, &movie, 4);
}

#[test]
fn 自分で更新する() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let [updated, other] = [(); 2].map(|()| open(&dx, &SILENT));
    for movie in [&updated, &other] {
        dx.play_movie_to_graph(movie, PlayType::Back).unwrap();
    }
    set_movie_clock(&dx, Some(300_000));
    dx.update_movie_to_graph(&updated).unwrap();
    assert_frame(&dx, &updated, 3);
    assert_frame(&dx, &other, 0);
    process(&dx, 300);
    assert_frame(&dx, &other, 3);
}

#[test]
fn フレームの画像を取得する() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &SILENT);
    let check = |frame: u32, updated: bool| {
        let (image, is_updated) = dx.movie_base_image_to_graph(&movie).unwrap();
        assert_eq!((image.width(), image.height()), SIZE);
        assert_eq!(image.color_data(), ColorData::XRGB8);
        assert_eq!(is_updated, updated);
        let full = dx.full_color_image(&movie).unwrap();
        assert_eq!((full.width(), full.height()), SIZE);
        assert_eq!(full.color_data(), ColorData::ARGB8);
        for (x, y) in (0..18).flat_map(|y| (0..32).map(move |x| (x, y))) {
            let expected = opaque(pixel(frame, x, y));
            for image in [&*image, &full] {
                let color = image.get_pixel(x as i32, y as i32).unwrap();
                assert_eq!(common::graph::rgba(color), expected, "({x}, {y})");
            }
        }
    };
    check(0, true);
    check(0, false);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    process(&dx, 50);
    check(0, false);
    process(&dx, 250);
    check(2, true);
    check(2, false);
    dx.seek_movie_to_graph_to_frame(&movie, 5).unwrap();
    check(5, true);
}

#[test]
fn 右半分をアルファにする() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let options = OpenMovieOptions {
        right_image_alpha: true,
        ..OpenMovieOptions::default()
    };
    let movie = open_with(
        &dx,
        &Source {
            pixel: |frame, x, y| [(frame * 20 + x * 5) as u8, x as u8, y as u8, 7],
            ..SILENT
        },
        &options,
    );
    let expected = |frame: u32, x: u32, y: u32| {
        let red = |x: u32| (frame * 20 + x * 5) as u8;
        [red(x), x as u8, y as u8, red(x + 16)]
    };
    dx.add_movie_frame_to_graph(&movie, 2).unwrap();
    let image = read_back_graph(&dx, movie.graph(), 0).unwrap();
    assert_eq!((image.width, image.height), (16, 18));
    common::assert_pixels(&image, |x, y| expected(2, x, y));
    let full = dx.full_color_image(&movie).unwrap();
    assert_eq!((full.width(), full.height()), (16, 18));
    let color = full.get_pixel(15, 7).unwrap();
    assert_eq!(common::graph::rgba(color), expected(2, 15, 7));
    // 元の画像は、右半分も含む。
    let (base, _) = dx.movie_base_image_to_graph(&movie).unwrap();
    assert_eq!((base.width(), base.height()), SIZE);
    let color = base.get_pixel(31, 7).unwrap();
    assert_eq!(common::graph::rgba(color), [195, 31, 7, 255]);

    // 背景が黒なので、色にアルファを掛けた値になる。
    clear(&dx, [0, 0, 0, 0]);
    dx.set_draw_blend_mode(dxrust::BlendMode::Alpha, 255);
    dx.draw_graph(0, 0, movie.graph(), true).unwrap();
    let [red, .., alpha] = expected(2, 10, 3);
    let drawn = screen(&dx).pixel(10, 3)[0];
    let blended = u32::from(red) * u32::from(alpha) / 255;
    assert!(u32::from(drawn).abs_diff(blended) <= 1, "{drawn} {blended}");
}

#[test]
fn 無圧縮の動画のアルファを使う() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let options = OpenMovieOptions {
        color_a8r8g8b8: true,
        ..OpenMovieOptions::default()
    };
    let movie = open_with(&dx, &SILENT, &options);
    dx.seek_movie_to_graph_to_frame(&movie, 3).unwrap();
    let image = read_back_graph(&dx, movie.graph(), 0).unwrap();
    common::assert_pixels(&image, |x, y| pixel(3, x, y));
    let (base, _) = dx.movie_base_image_to_graph(&movie).unwrap();
    assert_eq!(base.color_data(), ColorData::ARGB8);
    let color = base.get_pixel(20, 10).unwrap();
    assert_eq!(common::graph::rgba(color), pixel(3, 20, 10));
}

#[test]
fn 動画を破棄しても画像は残る() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let count = |handle_type| dx.handle_num(handle_type);
    let movie = open(&dx, &WITH_SOUND);
    assert_eq!((count(HandleType::Movie), count(HandleType::Graph)), (1, 1));
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    process(&dx, 100);
    let clone = movie.clone();
    drop(movie);
    process(&dx, 200);
    assert_frame(&dx, &clone, 2);
    let graph = clone.graph().clone();
    drop(clone);
    assert_eq!((count(HandleType::Movie), count(HandleType::Graph)), (0, 1));
    assert_eq!(sound_count(&dx), 0);
    assert_eq!(output.render(1), [[0.0; 2]; BLOCK]);
    process(&dx, 500);
    let image = read_back_graph(&dx, &graph, 0).unwrap();
    common::assert_pixels(&image, |x, y| opaque(pixel(2, x, y)));
}

#[test]
fn 終了した後に動画を破棄できる() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &WITH_SOUND);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    dx.end().unwrap();
    let (dx, _output) = manual();
    let results = [
        dx.play_movie_to_graph(&movie, PlayType::Back),
        dx.pause_movie_to_graph(&movie),
        dx.add_movie_frame_to_graph(&movie, 1),
        dx.seek_movie_to_graph(&movie, 0),
        dx.seek_movie_to_graph_to_frame(&movie, 0),
        dx.set_play_speed_rate_movie_to_graph(&movie, 1.0),
        dx.update_movie_to_graph(&movie),
        dx.movie_state_to_graph(&movie).map(drop),
        dx.tell_movie_to_graph(&movie).map(drop),
        dx.tell_movie_to_graph_to_frame(&movie).map(drop),
        dx.movie_total_frame_to_graph(&movie).map(drop),
        dx.one_frame_time_movie_to_graph(&movie).map(drop),
        dx.last_update_time_movie_to_graph(&movie).map(drop),
        dx.movie_base_image_to_graph(&movie).map(drop),
        dx.full_color_image(&movie).map(drop),
        dx.set_movie_volume_to_graph(0, &movie),
        dx.change_movie_volume_to_graph(0, &movie),
        dx.movie_volume_to_graph(&movie).map(drop),
        dx.movie_volume_to_graph2(&movie).map(drop),
    ];
    for result in results {
        assert_eq!(result, Err(Error::HandleOwnerMismatch));
    }
    drop(movie);
}

#[test]
fn 動画でないものを開けない() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    assert!(matches!(
        dx.open_movie_to_graph("存在しない動画.avi"),
        Err(Error::Core(CoreError::File(FileError::Open { .. })))
    ));
    assert!(matches!(
        dx.movie_image_size_file("存在しない動画.avi"),
        Err(Error::Core(CoreError::File(FileError::Open { .. })))
    ));
    let options = OpenMovieOptions::default();
    for data in [&b""[..], b"This is not a movie.", &[0x5A; 5000]] {
        let result = dx.open_movie_to_graph_from_mem(data, &options);
        let Err(Error::Movie(MovieError::Open(_))) = result else {
            panic!("{result:?}");
        };
        let result = dx.movie_image_size_mem(data);
        assert!(matches!(result, Err(Error::Movie(MovieError::Open(_)))));
    }
    assert_eq!(dx.handle_num(HandleType::Graph), 0);
}

#[test]
fn 映像の大きさを調べる() {
    let _lock = common::lock();
    // 描画を使わない設定でも、大きさは調べられる。
    let (dx, _output) = manual_with(common::builder().not_draw(true));
    let dir = TempDir::new();
    let path = dir.0.join("動画.avi");
    std::fs::write(&path, SILENT.avi(32)).unwrap();
    assert_eq!(dx.movie_image_size_file(&path), Ok(SIZE));
    assert_eq!(dx.movie_image_size_mem(SILENT.avi(32)), Ok(SIZE));
    assert_eq!(
        dx.open_movie_to_graph(&path).unwrap_err(),
        dxrust::GraphicsError::Disabled.into()
    );
}

/// 指定した回数だけ読める、メモリにあるファイル。
struct Limited {
    data: Arc<[u8]>,
    /// 残りの回数。0になると失敗する。`PANIC`ならpanicする。
    reads: Arc<AtomicU32>,
}

const PANIC: u32 = u32::MAX;
const UNLIMITED: u32 = u32::MAX - 1;

struct LimitedStream {
    file: io::Cursor<Arc<[u8]>>,
    reads: Arc<AtomicU32>,
}

impl StreamFunction for Limited {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        assert_eq!(path, Path::new("架空の動画.avi"));
        Ok(Box::new(LimitedStream {
            file: io::Cursor::new(Arc::clone(&self.data)),
            reads: Arc::clone(&self.reads),
        }))
    }

    fn current_dir(&self) -> io::Result<std::path::PathBuf> {
        Ok("C:\\".into())
    }

    fn find(&self, _: &Path) -> io::Result<FindIterator> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl Read for LimitedStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.reads.load(Ordering::SeqCst) {
            PANIC => panic!("読み込みでのpanic"),
            0 => Err(io::ErrorKind::BrokenPipe.into()),
            _ => self.file.read(buffer),
        }
    }
}

impl Seek for LimitedStream {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.file.seek(position)
    }
}

/// OSが先に読む量より十分に長い動画。
const LONG: Source = Source {
    size: (320, 240),
    frame_num: 60,
    ..SILENT
};

#[test]
fn 途中で読めなくなると再生を止める() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let reads = Arc::new(AtomicU32::new(UNLIMITED));
    let default = dx.stream_function();
    dx.change_stream_function(Some(Arc::new(Limited {
        data: LONG.avi(32).into(),
        reads: Arc::clone(&reads),
    })));
    let [first, last] = [(); 2].map(|()| open(&dx, &SILENT));
    let broken = dx.open_movie_to_graph("架空の動画.avi").unwrap();
    let after = open(&dx, &SILENT);
    drop(last);
    for movie in [&first, &broken, &after] {
        dx.play_movie_to_graph(movie, PlayType::Back).unwrap();
    }
    reads.store(0, Ordering::SeqCst);
    set_movie_clock(&dx, Some(500_000));
    let mut clock = 500;
    // OSが先に読んだ分は、復号できる。
    let error = loop {
        match dx.process_message() {
            Ok(running) => assert!(running),
            Err(error) => break error,
        }
        clock += 500;
        assert!(clock < 6000, "読み込みの失敗が伝わらない");
        set_movie_clock(&dx, Some(clock * 1000));
    };
    let Error::Movie(MovieError::Decode { path, .. }) = &error else {
        panic!("{error:?}");
    };
    assert_eq!(path.as_deref(), Some(Path::new("架空の動画.avi")));
    assert_eq!(dx.movie_state_to_graph(&broken), Ok(false));
    // ほかの動画は、同じ呼び出しで進む。エラーは1回だけ返る。
    let frame = (clock / 100).min(9);
    assert_eq!(position(&dx, &first).0, frame);
    assert_eq!(position(&dx, &after).0, frame);
    assert_eq!(dx.process_message(), Ok(true));
    // 位置を変えたときの失敗も返す。
    assert!(matches!(
        dx.seek_movie_to_graph_to_frame(&broken, 59),
        Err(Error::Movie(MovieError::Decode { .. }))
    ));
    // 再び読めるようになれば、開き直せる。
    reads.store(UNLIMITED, Ordering::SeqCst);
    let reopened = dx.open_movie_to_graph("架空の動画.avi").unwrap();
    dx.seek_movie_to_graph_to_frame(&reopened, 59).unwrap();
    assert_eq!(position(&dx, &reopened).0, 59);
    dx.change_stream_function(Some(default));
}

#[test]
fn 読み込み方法のpanicを呼び出し側に伝える() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let reads = Arc::new(AtomicU32::new(PANIC));
    dx.change_stream_function(Some(Arc::new(Limited {
        data: SILENT.avi(32).into(),
        reads: Arc::clone(&reads),
    })));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        dx.open_movie_to_graph("架空の動画.avi")
    }));
    assert_eq!(
        result.unwrap_err().downcast_ref::<&str>(),
        Some(&"読み込みでのpanic")
    );
    reads.store(UNLIMITED, Ordering::SeqCst);
    let movie = dx.open_movie_to_graph("架空の動画.avi").unwrap();
    assert_frame(&dx, &movie, 0);
}

/// 続きの1ブロックを受け取り、16ビットの整数で表した標本を返す。
fn next_block(output: &ManualSoundOutput) -> Vec<[f32; 2]> {
    let mut block = output.render(1);
    for value in block.as_flattened_mut() {
        *value *= 32768.0;
    }
    block
}

/// 左が、`start`から1標本ごとに`step`ずつ増える位置の音であることを確かめる。
#[track_caller]
fn assert_sound(output: &ManualSoundOutput, start: f64, step: f64) {
    for (i, [left, right]) in next_block(output).into_iter().enumerate() {
        let position = start + i as f64 * step;
        // 整数の位置の間は、前後の標本から補う。標本は、位置の半分を切り捨てたもの。
        let expected = position / 2.0;
        assert!(
            (f64::from(left) - expected).abs() <= 1.0,
            "{i}: {left} {expected}"
        );
        assert_eq!(right, -4000.0);
    }
}

#[track_caller]
fn assert_silent(output: &ManualSoundOutput) {
    assert_eq!(next_block(output), [[0.0; 2]; BLOCK]);
}

#[test]
fn 音声を映像と同じ位置から鳴らす() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let movie = open(&dx, &WITH_SOUND);
    assert_silent(&output);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    assert_sound(&output, 0.0, 1.0);
    assert_sound(&output, 441.0, 1.0);
    // 止めると、音も止まる。続きは、止めたフレームの始まりから鳴る。
    set_movie_clock(&dx, Some(230_000));
    dx.pause_movie_to_graph(&movie).unwrap();
    assert_silent(&output);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    assert_sound(&output, 8820.0, 1.0);
    dx.seek_movie_to_graph_to_frame(&movie, 7).unwrap();
    assert_sound(&output, 30870.0, 1.0);
    dx.pause_movie_to_graph(&movie).unwrap();
    dx.seek_movie_to_graph(&movie, 500).unwrap();
    assert_silent(&output);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    assert_sound(&output, 22050.0, 1.0);
}

#[test]
fn 音声は動画の終わりまで鳴る() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let movie = open(&dx, &WITH_SOUND);
    dx.seek_movie_to_graph(&movie, 900).unwrap();
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    for i in 0..5 {
        assert_sound(&output, 39690.0 + f64::from(i) * 441.0, 1.0);
    }
    // 映像が先に終わっても、残りを鳴らす。
    process(&dx, 100);
    assert_eq!(position(&dx, &movie), (9, false));
    for i in 5..10 {
        assert_sound(&output, 39690.0 + f64::from(i) * 441.0, 1.0);
    }
    assert_silent(&output);
}

#[test]
fn 繰り返すと音声も先頭に戻る() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let movie = open(&dx, &WITH_SOUND);
    dx.play_movie_to_graph(&movie, PlayType::Loop).unwrap();
    assert_sound(&output, 0.0, 1.0);
    process(&dx, 1050);
    // 過ぎた時間の分だけ、先に進める。
    assert_sound(&output, 2205.0, 1.0);
    process(&dx, 1060);
    assert_sound(&output, 2646.0, 1.0);
}

#[test]
fn 速度に合わせて音声も速くなる() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let movie = open(&dx, &WITH_SOUND);
    dx.set_play_speed_rate_movie_to_graph(&movie, 2.0).unwrap();
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    assert_sound(&output, 0.0, 2.0);
    dx.set_play_speed_rate_movie_to_graph(&movie, 0.5).unwrap();
    assert_sound(&output, 882.0, 0.5);
}

#[test]
fn 音量を設定する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let movie = open(&dx, &WITH_SOUND);
    let volumes = || {
        (
            dx.movie_volume_to_graph(&movie).unwrap(),
            dx.movie_volume_to_graph2(&movie).unwrap(),
        )
    };
    assert_eq!(volumes(), (10000, 255));
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    let right = |expected: f32| {
        let [_, right] = next_block(&output)[0];
        assert!((right - expected).abs() < 1.0, "{right} {expected}");
    };
    right(-4000.0);
    // -20デシベル
    dx.set_movie_volume_to_graph(8000, &movie).unwrap();
    assert_eq!(volumes().0, 8000);
    right(-400.0);
    dx.set_movie_volume_to_graph(0, &movie).unwrap();
    assert_eq!(volumes(), (0, 0));
    right(0.0);
    // log10(128 / 255) × 50 × 100 = -1496.5…
    dx.change_movie_volume_to_graph(128, &movie).unwrap();
    assert_eq!(volumes(), (8504, 128));
    right(-4000.0 * 10_f32.powf(-14.96 / 20.0));
    dx.change_movie_volume_to_graph(0, &movie).unwrap();
    assert_eq!(volumes(), (0, 0));
    dx.change_movie_volume_to_graph(255, &movie).unwrap();
    assert_eq!(volumes(), (10000, 255));

    // 音声がない動画でも、設定した値を返す。
    let silent = open(&dx, &SILENT);
    dx.set_movie_volume_to_graph(3000, &silent).unwrap();
    assert_eq!(dx.movie_volume_to_graph(&silent), Ok(3000));
}

#[test]
fn 音の出力機器がなくても映像を再生する() {
    let _lock = common::lock();
    let dx = use_missing_sound_device(common::builder()).init().unwrap();
    set_movie_clock(&dx, Some(0));
    let movie = open(&dx, &WITH_SOUND);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    process(&dx, 400);
    assert_frame(&dx, &movie, 4);
    process(&dx, 1000);
    assert_eq!(position(&dx, &movie), (9, false));
}

#[test]
fn 映像がない音声ファイルは開けない() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    // 8ビット、毎秒8000標本、モノラルの、1秒のWAVファイル。
    let mut wav = b"RIFF\x64\x1F\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1F\0\0\x40\x1F\0\0\x01\0\x08\0data\x40\x1F\0\0".to_vec();
    wav.resize(44 + 8000, 0x80);
    assert_eq!(
        dx.movie_image_size_mem(wav.clone()),
        Err(MovieError::NoVideoStream.into())
    );
    assert_eq!(
        dx.open_movie_to_graph_from_mem(wav, &OpenMovieOptions::default())
            .unwrap_err(),
        MovieError::NoVideoStream.into()
    );
}

/// 圧縮した動画の色は、元の色と少し異なる。
#[track_caller]
fn assert_near(actual: Rgba, expected: Rgba) {
    let near = std::iter::zip(actual, expected).all(|(a, b)| a.abs_diff(b) <= 12);
    assert!(near, "{actual:?} {expected:?}");
}

/// フレームごとの色で塗り、左上の4分の1だけを白くした画像。
fn encoded_pixel(frame: u32, x: u32, y: u32) -> Rgba {
    const COLORS: [Rgba; 4] = [
        [200, 30, 30, 255],
        [30, 180, 60, 255],
        [40, 60, 200, 255],
        [180, 170, 40, 255],
    ];
    if x < 50 && y < 34 {
        [235, 235, 235, 255]
    } else {
        COLORS[(frame / 5) as usize % 4]
    }
}

#[test]
fn 圧縮した動画を再生する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let dir = TempDir::new();
    let path = dir.0.join("圧縮.mp4");
    let source = Source {
        // 16の倍数でない大きさでは、復号した画像に余白が付く。
        size: (100, 68),
        rate: (30, 1),
        frame_num: 60,
        pixel: encoded_pixel,
        // 100Hzの正弦波。
        sound: Some(|position| {
            let phase = f64::from(position) * 100.0 / f64::from(SAMPLES_PER_SEC);
            let sample = (phase * std::f64::consts::TAU).sin() * 10000.0;
            [sample as i16; 2]
        }),
    };
    source.write_mp4(&path).unwrap();
    assert_eq!(dx.movie_image_size_file(&path), Ok((100, 68)));
    let movie = dx.open_movie_to_graph(&path).unwrap();
    assert_eq!(dx.graph_size(movie.graph()), Ok((100, 68)));
    assert_eq!(dx.one_frame_time_movie_to_graph(&movie), Ok(33_333));
    let total = dx.movie_total_frame_to_graph(&movie).unwrap();
    // 音声の長さは、符号化の単位に合わせて少し延びる。
    assert!((60..=63).contains(&total), "{total}");
    let check = |frame: u32| {
        assert_eq!(
            dx.tell_movie_to_graph_to_frame(&movie),
            Ok(u64::from(frame))
        );
        let image = read_back_graph(&dx, movie.graph(), 0).unwrap();
        for (x, y) in [(5, 5), (40, 25), (90, 5), (5, 60), (97, 65), (70, 50)] {
            assert_near(image.pixel(x, y), encoded_pixel(frame, x, y));
        }
    };
    check(0);
    for frame in [4, 5, 33, 9, 10, 59, 0] {
        dx.seek_movie_to_graph_to_frame(&movie, frame.into())
            .unwrap();
        check(frame);
    }
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    process(&dx, 180);
    check(5);
    process(&dx, 990);
    check(29);
    let sound = output.render(20);
    let amplitude = sound.iter().map(|[left, _]| left.abs()).fold(0.0, f32::max);
    let expected = 10000.0 / 32768.0;
    assert!((amplitude - expected).abs() < expected * 0.1, "{amplitude}");
}

/// 位置だけで色が決まる動画。どのフレームを表示していても、同じ画素になる。
const STILL: Source = Source {
    rate: (50, 1),
    pixel: |_, x, y| pixel(0, x, y),
    ..SILENT
};

#[test]
fn 動画を画面の中央に表示して終わるまで待つ() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    set_movie_clock(&dx, None);
    let dir = TempDir::new();
    let path = dir.write("movie.avi", STILL.avi(32));
    let target = dx.make_screen(64, 64, false).unwrap();
    dx.set_draw_screen(&target).unwrap();
    dx.set_background_color(9, 8, 7, 0);
    let start = Instant::now();
    dx.play_movie(&path, 2, MoviePlayType::Normal).unwrap();
    // 毎秒50フレームで10フレーム。
    assert!(start.elapsed() >= Duration::from_millis(200));
    let DrawScreen::Graph(restored) = dx.draw_screen() else {
        panic!("描画先が元に戻っていない");
    };
    assert_eq!(dx.graph_size(&restored), Ok((64, 64)));
    assert_eq!(dx.handle_num(HandleType::Movie), 0);

    dx.set_draw_screen(DrawScreen::Back).unwrap();
    let image = screen(&dx);
    assert_eq!((image.width, image.height), (320, 240));
    // (320 - 64) / 2 = 128、(240 - 36) / 2 = 102
    for (x, y) in [(127, 110), (192, 110), (140, 101), (140, 138), (0, 0)] {
        assert_eq!(&image.pixel(x, y)[..3], [9, 8, 7], "({x}, {y})");
    }
    for (x, y, source) in [
        (128, 102, (0, 0)),
        (191, 102, (31, 0)),
        (128, 137, (0, 17)),
        (191, 137, (31, 17)),
    ] {
        // 拡大の補間で、端の画素の色は変わらない。
        let expected = opaque(pixel(0, source.0, source.1));
        assert_eq!(image.pixel(x, y), expected, "({x}, {y})");
    }
}

#[test]
fn 表示できない指定では描画先を変えない() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let dir = TempDir::new();
    let path = dir.write("movie.avi", STILL.avi(32));
    dx.set_draw_screen(DrawScreen::Front).unwrap();
    for ex_rate in [0, u32::MAX] {
        let result = dx.play_movie(&path, ex_rate, MoviePlayType::Normal);
        invalid_argument(result, "ex_rate");
        assert!(matches!(dx.draw_screen(), DrawScreen::Front));
    }
    assert!(matches!(
        dx.play_movie(dir.0.join("ない.avi"), 1, MoviePlayType::Normal),
        Err(Error::Core(CoreError::File(FileError::Open { .. })))
    ));
    assert_eq!(dx.handle_num(HandleType::Graph), 0);
}

/// 試験で送る、キーの状態を変えるメッセージ。
const RELEASE: u32 = WM_APP + 1;
const PRESS: u32 = WM_APP + 2;

/// このスレッドで、Zキーを押したか、離した状態にする。
fn set_key(pressed: bool) {
    let mut state = [0; 256];
    state[usize::from(VK_Z.0)] = if pressed { 0x80 } else { 0 };
    // SAFETY: このスレッドの状態を変えるだけで、前提条件はない。
    unsafe { SetKeyboardState(&state) }.unwrap();
}

/// 時計を止めたまま動画を表示し、`messages`を150ミリ秒ごとに送る。
///
/// 動画は終わらないので、中断したときだけ戻る。戻るまでに届いた、`WM_ACTIVATE`以外のメッセージの数を返す。
fn play_with_messages(play_type: MoviePlayType, messages: &[(u32, usize)]) -> usize {
    let (dx, _output) = manual();
    let dir = TempDir::new();
    let path = dir.write("movie.avi", STILL.avi(32));
    assert_eq!(dx.process_message(), Ok(true));
    common::post(&dx, WM_ACTIVATE, 1);
    assert_eq!(dx.process_message(), Ok(true));
    let count = Rc::new(Cell::new(0));
    let counter = Rc::clone(&count);
    set_message_hook(&dx, move |message, _| {
        match message {
            RELEASE => set_key(false),
            PRESS => set_key(true),
            WM_CLOSE => {}
            _ => return,
        }
        counter.set(counter.get() + 1);
    });
    let posts: Vec<_> = messages
        .iter()
        .map(|&(message, wparam)| common::poster(&dx, message, wparam))
        .collect();
    let thread = std::thread::spawn(move || {
        for post in posts {
            std::thread::sleep(Duration::from_millis(150));
            post();
        }
    });
    dx.play_movie(&path, 1, play_type).unwrap();
    let received = count.get();
    assert!(matches!(dx.draw_screen(), DrawScreen::Back));
    thread.join().unwrap();
    set_key(false);
    received
}

#[test]
fn キーを押し直すと表示を中断する() {
    let _lock = common::lock();
    // 呼んだときに押されていたキーは、離して押し直すまで判定しない。
    set_key(true);
    let messages = [(PRESS, 0), (RELEASE, 0), (PRESS, 0), (WM_CLOSE, 0)];
    assert_eq!(play_with_messages(MoviePlayType::BCancel, &messages), 3);
}

#[test]
fn 非アクティブの間は表示を中断しない() {
    let _lock = common::lock();
    let messages = [
        (WM_ACTIVATE, 0),
        (PRESS, 0),
        (RELEASE, 0),
        (WM_ACTIVATE, 1),
        (PRESS, 0),
        (WM_CLOSE, 0),
    ];
    assert_eq!(play_with_messages(MoviePlayType::BCancel, &messages), 3);
}

#[test]
fn 中断できない指定ではウィンドウが閉じるまで表示する() {
    let _lock = common::lock();
    let messages = [(PRESS, 0), (RELEASE, 0), (WM_CLOSE, 0)];
    assert_eq!(play_with_messages(MoviePlayType::Normal, &messages), 3);
}

#[test]
fn ウィンドウが非アクティブの間は時計を止める() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    set_movie_clock(&dx, None);
    let source = Source {
        rate: (2, 1),
        ..SILENT
    };
    let movie = open(&dx, &source);
    common::post(&dx, WM_ACTIVATE, 1);
    assert_eq!(dx.process_message(), Ok(true));
    dx.set_always_run_flag(false);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    common::post(&dx, WM_ACTIVATE, 0);
    let thread = common::post_later(&dx, Duration::from_millis(2500), WM_ACTIVATE, 1);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(2400) {
        assert_eq!(dx.process_message(), Ok(true));
    }
    thread.join().unwrap();
    assert_eq!(dx.process_message(), Ok(true));
    // 止めなければ、5フレーム目まで進む。
    let (frame, playing) = position(&dx, &movie);
    assert!(frame <= 2, "{frame}");
    assert!(playing);
}
