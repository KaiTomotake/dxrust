//! 動画の再生の試験。
//!
//! 画素と標本は、無圧縮のAVIで正確に確かめる。再生の時刻は、時計を止めて1つずつ進める。
#![cfg(windows)]

mod common;

use std::{
    cell::{Cell, RefCell},
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use common::{
    TempDir,
    graph::{Rgba, base_image, clear, screen},
    movie::{Sound, Source},
};
use dxrust::{
    BaseImage,
    ColorData,
    CoreError,
    DrawScreen,
    Dx,
    DxBuilder,
    Error,
    FileError,
    FindIterator,
    HandleType,
    ImageError,
    InputError,
    Movie,
    MovieError,
    MoviePlayType,
    OpenMovieOptions,
    PlayType,
    Rect,
    Stream,
    StreamFunction,
    now_count,
    testing::{
        ManualSoundOutput,
        presentation,
        read_back_graph,
        replace_movie_decoder,
        set_message_hook,
        set_movie_clock,
        sound_count,
        use_missing_sound_device,
    },
    windows::Win32::{
        Foundation::{ERROR_DISK_FULL, POINT},
        Graphics::Gdi::ClientToScreen,
        UI::{
            Input::KeyboardAndMouse::{SetKeyboardState, VK_LBUTTON, VK_Z},
            WindowsAndMessaging::{SetCursorPos, WM_ACTIVATE, WM_APP, WM_CLOSE},
        },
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

/// 左は位置に比例し、右は一定の音声。
const RAMP: Sound = Sound {
    samples_per_sec: 44100,
    channels: 2,
    bits: 16,
    channel_mask: None,
    len: None,
    sample: |position, channel| {
        if channel == 0 {
            (position / 2) as i16
        } else {
            -4000
        }
    },
};

/// 音声が付いた、1秒の動画。
const WITH_SOUND: Source = Source {
    sound: Some(RAMP),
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
fn 再生による更新の時刻だけを返す() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &SILENT);
    dx.seek_movie_to_graph_to_frame(&movie, 4).unwrap();
    dx.add_movie_frame_to_graph(&movie, 1).unwrap();
    assert_eq!(dx.last_update_time_movie_to_graph(&movie), Ok(None));
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    process(&dx, 100);
    set_movie_clock(&dx, Some(150_000));
    dx.seek_movie_to_graph_to_frame(&movie, 2).unwrap();
    assert_eq!(dx.last_update_time_movie_to_graph(&movie), Ok(Some(100)));

    // `now_count`と同じ時計を使う。非アクティブで待った時間も含む。
    set_movie_clock(&dx, None);
    common::post(&dx, WM_ACTIVATE, 1);
    assert_eq!(dx.process_message(), Ok(true));
    dx.set_always_run_flag(false);
    common::post(&dx, WM_ACTIVATE, 0);
    let thread = common::post_later(&dx, Duration::from_millis(1100), WM_ACTIVATE, 1);
    while !thread.is_finished() {
        assert_eq!(dx.process_message(), Ok(true));
    }
    thread.join().unwrap();
    dx.set_always_run_flag(true);
    dx.pause_movie_to_graph(&movie).unwrap();
    dx.seek_movie_to_graph_to_frame(&movie, 0).unwrap();
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    // 速度を変えても、待っていた時間の分は進まない。
    dx.set_play_speed_rate_movie_to_graph(&movie, 1.0).unwrap();
    std::thread::sleep(Duration::from_millis(120));
    let before = now_count();
    dx.update_movie_to_graph(&movie).unwrap();
    let after = now_count();
    let updated = dx.last_update_time_movie_to_graph(&movie).unwrap().unwrap();
    // 待っていた1秒の分も進むと、終わりに達して止まる。
    let (frame, playing) = position(&dx, &movie);
    assert!((1..=9).contains(&frame) && playing, "{frame} {playing}");
    assert!(
        (before..=after).contains(&updated),
        "{before} {updated} {after}"
    );
}

#[allow(dead_code)]
fn 動画の情報をログに出力する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, _output) = manual_with(
        common::builder()
            .out_application_log_valid_flag(true)
            .application_log_save_directory(&dir.0),
    );
    let path = dir.write("動画.avi", SILENT.avi(32));
    let file = dx.open_movie_to_graph(&path).unwrap();
    // 毎秒100万標本の音声は、扱わない。
    let sound = Sound {
        samples_per_sec: 1_000_000,
        ..RAMP
    };
    let unsupported = Source {
        sound: Some(sound),
        ..SILENT
    };
    let options = OpenMovieOptions::default();
    let memory = dx
        .open_movie_to_graph_from_mem(unsupported.avi(32), &options)
        .unwrap();
    assert_eq!(sound_count(&dx), 0);
    dx.seek_movie_to_graph_to_frame(&memory, 9).unwrap();
    assert_frame(&dx, &memory, 9);
    dx.dump_handle_info(HandleType::Movie).unwrap();
    drop((file, memory));
    dx.end().unwrap();
    let log = std::fs::read_to_string(dir.0.join("Log.txt")).unwrap();
    let info = "大きさ 32×18、フレームの数 10";
    assert_eq!(log.matches(info).count(), 2, "{log}");
    let with_path = format!("{info}、ファイル `{}`", path.display());
    assert_eq!(log.matches(&with_path).count(), 1, "{log}");
    // 原因の、OSのエラーコードまで出力する。
    let mut lines = log
        .lines()
        .filter(|line| line.contains("動画の音声を使えません: "));
    assert!(lines.next().unwrap().contains("(0x"), "{log}");
    assert_eq!(lines.next(), None);
}

#[allow(dead_code)]
fn 途中で音声だけを読めなくなると原因をログに出力し再生し直せば鳴る() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, output) = manual_with(
        common::builder()
            .out_application_log_valid_flag(true)
            .application_log_save_directory(&dir.0),
    );
    let reading = Reading::new(&dx, &LONG);
    reading.set(FAIL_LATER);
    let movie = dx.open_movie_to_graph("a.avi").unwrap();
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    // 音声だけを進めて溜めた分を使い切り、復号のスレッドの失敗が記録されるのを待つ。
    let text = "動画`a.avi`の音声を途中から使えません: ";
    let read_log = || std::fs::read_to_string(dir.0.join("Log.txt")).unwrap();
    let start = Instant::now();
    while !read_log().contains(text) {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(2));
        output.render(1);
        assert_eq!(dx.process_message(), Ok(true));
    }
    for _ in 0..3 {
        assert_eq!(dx.process_message(), Ok(true));
    }
    // 溜めた1秒分を使い切ると、無音になる。
    output.render(100);
    assert_eq!(output.render(1), [[0.0; 2]; BLOCK]);
    assert_eq!(dx.movie_state_to_graph(&movie), Ok(true));
    // 読めるようになってから再生し直すと、音も戻る。
    reading.set(NORMAL);
    dx.seek_movie_to_graph_to_frame(&movie, 10).unwrap();
    assert_sound(&output, 44100.0, 1.0);
    dx.end().unwrap();
    let log = read_log();
    let mut lines = log.lines().filter(|line| line.contains(text));
    // OSの一般的なエラーではなく、読み込みの失敗を出力する。
    let line = lines.next().unwrap();
    assert!(line.contains("動画ファイルの読み込み"), "{line}");
    assert!(line.contains("0x80070070"), "{line}");
    assert_eq!(lines.next(), None);
}

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
fn アルファの設定を組み合わせる() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let options = OpenMovieOptions {
        right_image_alpha: true,
        color_a8r8g8b8: true,
    };
    // 幅が奇数なら、右端の1画素は使わない。
    let source = Source {
        size: (33, 18),
        ..SILENT
    };
    let movie = open_with(&dx, &source, &options);
    let image = read_back_graph(&dx, movie.graph(), 0).unwrap();
    assert_eq!((image.width, image.height), (16, 18));
    // 赤は、位置によらず10になる。
    common::assert_pixels(&image, |x, y| {
        let [red, green, blue, _] = pixel(0, x, y);
        [red, green, blue, 10]
    });
    let (base, _) = dx.movie_base_image_to_graph(&movie).unwrap();
    let color = base.get_pixel(32, 17).unwrap();
    assert_eq!(common::graph::rgba(color), pixel(0, 32, 17));

    let options = OpenMovieOptions {
        color_a8r8g8b8: true,
        ..OpenMovieOptions::default()
    };
    let movie = open_with(&dx, &SILENT, &options);
    let full = dx.full_color_image(&movie).unwrap();
    let color = full.get_pixel(7, 9).unwrap();
    assert_eq!(common::graph::rgba(color), pixel(0, 7, 9));

    let options = OpenMovieOptions {
        right_image_alpha: true,
        ..OpenMovieOptions::default()
    };
    let narrow = Source {
        size: (1, 18),
        ..SILENT
    };
    let result = dx.open_movie_to_graph_from_mem(narrow.avi(32), &options);
    let Err(Error::Core(CoreError::Image(ImageError::InvalidSize { width, height }))) = result
    else {
        panic!("{result:?}");
    };
    assert_eq!((width, height), (0, 18));
}

#[allow(dead_code)]
fn 画素が24ビットの動画を開く() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    for size in [(31, 17), (32, 18)] {
        for color_a8r8g8b8 in [false, true] {
            let options = OpenMovieOptions {
                color_a8r8g8b8,
                ..OpenMovieOptions::default()
            };
            let source = Source { size, ..SILENT };
            let movie = dx
                .open_movie_to_graph_from_mem(source.avi(24), &options)
                .unwrap();
            dx.seek_movie_to_graph_to_frame(&movie, 4).unwrap();
            let image = read_back_graph(&dx, movie.graph(), 0).unwrap();
            assert_eq!((image.width, image.height), size);
            common::assert_pixels(&image, |x, y| opaque(pixel(4, x, y)));
            let (base, _) = dx.movie_base_image_to_graph(&movie).unwrap();
            assert_eq!(base.color_data(), ColorData::XRGB8);
        }
    }
}

#[allow(dead_code)]
fn 映像の画像を描画先にできない() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &SILENT);
    assert!(dx.set_draw_screen(movie.graph()).is_err());
}

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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
    // フレームが1つもない動画。
    let empty = Source {
        frame_num: 0,
        ..SILENT
    };
    let result = dx.open_movie_to_graph_from_mem(empty.avi(32), &options);
    assert!(
        matches!(result, Err(Error::Movie(MovieError::Open(_)))),
        "{result:?}"
    );
    assert_eq!(dx.handle_num(HandleType::Graph), 0);
}

#[allow(dead_code)]
fn 途中で切れた動画でもpanicしない() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let data = SILENT.avi(32);
    // 5フレームほどと、見出しの途中まで。
    for len in [data.len() / 2, 100] {
        let options = OpenMovieOptions::default();
        match dx.open_movie_to_graph_from_mem(data[..len].to_vec(), &options) {
            Ok(movie) => {
                assert_frame(&dx, &movie, 0);
                let last = dx.movie_total_frame_to_graph(&movie).unwrap() - 1;
                let result = dx.seek_movie_to_graph_to_frame(&movie, last);
                assert!(matches!(
                    result,
                    Ok(()) | Err(Error::Movie(MovieError::Decode { .. }))
                ));
            }
            Err(error) => assert!(matches!(error, Error::Movie(MovieError::Open(_)))),
        }
    }
}

#[allow(dead_code)]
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

/// 読み方を途中で変えられる、メモリにあるファイル。どの名前でも、同じ内容を返す。
struct Switchable {
    data: Arc<[u8]>,
    mode: Arc<AtomicU32>,
    /// 開いていて、まだ破棄されていないストリームの数。
    streams: Arc<AtomicU32>,
    starts: Arc<AtomicU32>,
}

/// 正しく読む。
const NORMAL: u32 = 0;
/// `ERROR_DISK_FULL`で失敗する。
const FAIL: u32 = 1;
/// panicする。
const PANIC: u32 = 2;
/// ほかの読み方に変わるまで戻らない。
const BLOCK_READING: u32 = 3;
/// `LONG`の後ろのほう(`UNREADABLE_FRAMES`)を読むと、`ERROR_DISK_FULL`で失敗する。
///
/// OSは、動画を開いた直後から先を読み、すぐにファイルのほぼ全体を読み終えることがある。
/// 途中で確実に失敗させるときは、開く前からこの読み方にする。
const FAIL_LATER: u32 = 4;
/// 映像の後に開かれる、音声のストリームだけがpanicする。
const PANIC_SOUND: u32 = 5;
/// 後ろのほうを読むと、読み方が変わるまで待つ。
const HOLD_LATER: u32 = 6;
static READS: AtomicU32 = AtomicU32::new(0);

/// `FAIL_LATER`で読めないフレーム。
///
/// 索引があるファイルの終わりは、開くときに必要なので、読めるままにする。始まりは、開き終わる前に先読みが
/// 達しないように、後ろにする。
const UNREADABLE_FRAMES: std::ops::Range<usize> = 45..57;

struct SwitchableStream {
    file: io::Cursor<Arc<[u8]>>,
    mode: Arc<AtomicU32>,
    streams: Arc<AtomicU32>,
    starts: Arc<AtomicU32>,
    /// ほかのストリームが1つ開いているときに開かれたか。1つの動画だけを開く試験では、音声に当たる。
    is_sound: bool,
}

impl StreamFunction for Switchable {
    fn open(&self, _: &Path) -> io::Result<Box<dyn Stream>> {
        let opened = self.streams.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(SwitchableStream {
            file: io::Cursor::new(Arc::clone(&self.data)),
            mode: Arc::clone(&self.mode),
            streams: Arc::clone(&self.streams),
            starts: Arc::clone(&self.starts),
            is_sound: opened == 1,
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
        READS.fetch_add(1, Ordering::SeqCst);
        while self.mode.load(Ordering::SeqCst) == BLOCK_READING {
            std::thread::sleep(Duration::from_millis(5));
        }
        let frame =
            self.file.position() as usize * LONG.frame_num as usize / self.file.get_ref().len();
        let is_unreadable = UNREADABLE_FRAMES.contains(&frame);
        while is_unreadable && self.mode.load(Ordering::SeqCst) == HOLD_LATER {
            std::thread::sleep(Duration::from_millis(1));
        }
        let mode = self.mode.load(Ordering::SeqCst);
        if mode == PANIC || mode == PANIC_SOUND && self.is_sound {
            // OSは何度も読み直すので、`panic!`では、出力が数万行になる。
            std::panic::resume_unwind(Box::new("読み込みでのpanic"));
        }
        match mode {
            FAIL => Err(io::Error::from_raw_os_error(ERROR_DISK_FULL.0 as i32)),
            FAIL_LATER if is_unreadable => {
                Err(io::Error::from_raw_os_error(ERROR_DISK_FULL.0 as i32))
            }
            _ => {
                // 最初の64キビバイトは、`FileRead`の先読みに残っていることがある。
                if self.file.position() < 1 << 18 {
                    self.starts.fetch_add(1, Ordering::SeqCst);
                }
                self.file.read(buffer)
            }
        }
    }
}

impl Seek for SwitchableStream {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.file.seek(position)
    }
}

/// 読み込み方法を`Switchable`に変える。
struct Reading {
    mode: Arc<AtomicU32>,
    streams: Arc<AtomicU32>,
    /// ファイルの先頭の近くを読んだ回数。
    starts: Arc<AtomicU32>,
}

impl Reading {
    fn new(dx: &Dx, source: &Source) -> Self {
        let reading = Self {
            mode: Arc::default(),
            streams: Arc::default(),
            starts: Arc::default(),
        };
        dx.change_stream_function(Some(Arc::new(Switchable {
            data: source.avi(32).into(),
            mode: Arc::clone(&reading.mode),
            streams: Arc::clone(&reading.streams),
            starts: Arc::clone(&reading.starts),
        })));
        reading
    }

    fn set(&self, mode: u32) {
        self.mode.store(mode, Ordering::SeqCst);
    }
}

/// 6秒の動画。
const LONG: Source = Source {
    size: (320, 240),
    frame_num: 60,
    ..WITH_SOUND
};

/// 途中で読めなくなったときの、`path`の動画のエラーであることを確かめる。
#[track_caller]
fn assert_decode_error<T: std::fmt::Debug>(result: Result<T, Error>, expected: &str) {
    let Err(Error::Movie(MovieError::Decode { path, source })) = result else {
        panic!("{result:?}");
    };
    assert_eq!(path.as_deref(), Some(Path::new(expected)));
    assert_eq!(source.operation(), "動画ファイルの読み込み");
    assert_eq!(source.code(), ERROR_DISK_FULL.to_hresult().0);
}

#[allow(dead_code)]
fn 途中で読めなくなると再生を止める() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let reading = Reading::new(&dx, &LONG);
    reading.set(FAIL_LATER);
    let first = open(&dx, &SILENT);
    let broken = dx.open_movie_to_graph("a.avi").unwrap();
    let broken2 = dx.open_movie_to_graph("b.avi").unwrap();
    let last = open(&dx, &SILENT);
    for movie in [&first, &broken, &broken2, &last] {
        dx.play_movie_to_graph(movie, PlayType::Back).unwrap();
    }
    assert_ne!(next_block(&output)[BLOCK - 1], [0.0; 2]);
    // どちらも読めない時刻まで、一度に進める。先に開いた動画のエラーを返す。
    let mut clock = 5500;
    set_movie_clock(&dx, Some(clock * 1000));
    assert_decode_error(dx.process_message(), "a.avi");
    for movie in [&broken, &broken2] {
        assert_eq!(dx.movie_state_to_graph(movie), Ok(false));
    }
    assert_silent(&output);
    // ほかの動画は、同じ呼び出しで進む。エラーは1回だけ返る。
    assert_eq!(position(&dx, &first).0, 9);
    assert_eq!(position(&dx, &last).0, 9);
    assert_eq!(dx.process_message(), Ok(true));

    // 位置を変えたときの失敗も返す。
    reading.set(FAIL);
    assert_decode_error(dx.seek_movie_to_graph_to_frame(&broken, 59), "a.avi");
    assert_decode_error(dx.add_movie_frame_to_graph(&broken2, 40), "b.avi");
    // 再び読めるようになれば、位置を変えなくても、報告された位置から続けられる。
    reading.set(NORMAL);
    let frame = position(&dx, &broken2).0;
    dx.play_movie_to_graph(&broken2, PlayType::Back).unwrap();
    let check = |frame: u64| {
        assert_eq!(position(&dx, &broken2).0, frame);
        let image = read_back_graph(&dx, broken2.graph(), 0).unwrap();
        assert_eq!(image.pixel(100, 7), opaque(pixel(frame as u32, 100, 7)));
    };
    check(frame);
    clock += 100;
    process(&dx, clock);
    check(frame + 1);
    dx.pause_movie_to_graph(&broken2).unwrap();
    // 位置を変えて続けることもできる。
    reading.set(NORMAL);
    dx.seek_movie_to_graph_to_frame(&broken, 30).unwrap();
    dx.play_movie_to_graph(&broken, PlayType::Back).unwrap();
    process(&dx, clock + 2950);
    assert_eq!(position(&dx, &broken), (59, true));
    process(&dx, clock + 3000);
    assert_eq!(position(&dx, &broken), (59, false));
}

#[allow(dead_code)]
fn 失敗した後は動画を開き直す() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let source = Source {
        sound: None,
        ..LONG
    };
    let reading = Reading::new(&dx, &source);
    // 開き直す途中の失敗の後も、もう一度開き直す。
    for failures in [1, 2] {
        reading.set(FAIL_LATER);
        let movie = dx.open_movie_to_graph("a.avi").unwrap();
        reading.set(FAIL);
        for _ in 0..failures {
            assert_decode_error(dx.seek_movie_to_graph_to_frame(&movie, 50), "a.avi");
        }
        reading.set(NORMAL);
        reading.starts.store(0, Ordering::SeqCst);
        dx.seek_movie_to_graph_to_frame(&movie, 30).unwrap();
        // OSの文書は、失敗したリーダーを使い続けないよう求めている。開き直すと、ファイルの先頭を読む。
        assert!(reading.starts.load(Ordering::SeqCst) >= 1, "{failures}");
        let image = read_back_graph(&dx, movie.graph(), 0).unwrap();
        assert_eq!(image.pixel(100, 7), opaque(pixel(30, 100, 7)));
    }
}

#[allow(dead_code)]
fn 再生中の操作で失敗しても再生を止める() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let reading = Reading::new(&dx, &LONG);
    reading.set(FAIL_LATER);
    let operations: [Operation; 3] = [
        |dx, movie| dx.seek_movie_to_graph_to_frame(movie, 50),
        |dx, movie| dx.pause_movie_to_graph(movie),
        |dx, movie| dx.update_movie_to_graph(movie),
    ];
    for operation in operations {
        set_movie_clock(&dx, Some(0));
        let movie = dx.open_movie_to_graph("a.avi").unwrap();
        dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
        assert_ne!(next_block(&output)[BLOCK - 1], [0.0; 2]);
        set_movie_clock(&dx, Some(5_500_000));
        assert_decode_error(operation(&dx, &movie), "a.avi");
        assert_eq!(dx.movie_state_to_graph(&movie), Ok(false));
        assert_silent(&output);
    }
}

fn panic_message<T>(action: impl FnOnce() -> T) -> &'static str {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(action));
    let payload = result.err().expect("panicしなかった");
    payload.downcast_ref::<&str>().unwrap()
}

#[allow(dead_code)]
fn 読み込み方法のpanicを呼び出し側に伝える() {
    const MESSAGE: &str = "読み込みでのpanic";
    let _lock = common::lock();
    let (dx, _output) = manual();
    let reading = Reading::new(&dx, &LONG);
    reading.set(PANIC);
    let open = || dx.open_movie_to_graph("a.avi");
    assert_eq!(panic_message(open), MESSAGE);
    assert_eq!(panic_message(|| dx.movie_image_size_file("a.avi")), MESSAGE);
    reading.set(NORMAL);
    let movie = open().unwrap();

    // OSがファイルの全体を先に読んでいても、先頭に戻ると再び読む。
    dx.play_movie_to_graph(&movie, PlayType::Loop).unwrap();
    reading.set(PANIC);
    let mut clock = 0;
    let message = panic_message(|| {
        for _ in 0..24 {
            clock += 500;
            process(&dx, clock);
        }
    });
    assert_eq!(message, MESSAGE);
    // 映像と音声で、1回ずつ伝わる。
    let seek = || dx.seek_movie_to_graph_to_frame(&movie, 59);
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(seek));
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dx.process_message()));
    assert_eq!(panic_message(seek), MESSAGE);
    // panicした後も、破棄できる。
    drop(movie);
    assert_eq!(dx.process_message(), Ok(true));
}

#[allow(dead_code)]
fn 音声のpanicも呼び出し側に伝える() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let reading = Reading::new(&dx, &LONG);
    let movie = dx.open_movie_to_graph("a.avi").unwrap();
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    reading.set(PANIC_SOUND);
    let message = panic_message(|| {
        dx.seek_movie_to_graph_to_frame(&movie, 30).unwrap();
        for _ in 0..600 {
            output.render(1);
            assert_eq!(dx.process_message(), Ok(true));
            std::thread::sleep(Duration::from_millis(2));
        }
    });
    assert_eq!(message, "読み込みでのpanic");
    // 1回だけ伝わり、映像は続けて使える。
    reading.set(NORMAL);
    assert_eq!(dx.process_message(), Ok(true));
    dx.seek_movie_to_graph_to_frame(&movie, 59).unwrap();
    assert_eq!(position(&dx, &movie), (59, true));
    let image = read_back_graph(&dx, movie.graph(), 0).unwrap();
    assert_eq!(image.pixel(100, 7), opaque(pixel(59, 100, 7)));
}

#[allow(dead_code)]
fn 動画を破棄するとファイルを閉じる() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let reading = Reading::new(&dx, &LONG);
    let streams = || reading.streams.load(Ordering::SeqCst);
    let movie = dx.open_movie_to_graph("a.avi").unwrap();
    // 映像と音声で、1つずつ開く。
    assert_eq!(streams(), 2);
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    drop(movie);
    assert_eq!(streams(), 0);
    assert_eq!(dx.movie_image_size_file("a.avi"), Ok(LONG.size));
    assert_eq!(streams(), 0);
}

#[allow(dead_code)]
fn 音声の用意を待つ間は再生位置が進まない() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let source = Source {
        rate: (2, 1),
        frame_num: 12,
        ..LONG
    };
    let reading = Reading::new(&dx, &source);
    let movie = dx.open_movie_to_graph("a.avi").unwrap();
    dx.seek_movie_to_graph(&movie, 3000).unwrap();
    set_movie_clock(&dx, None);
    reading.set(BLOCK_READING);
    let start = Instant::now();
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    let waited = start.elapsed();
    reading.set(NORMAL);
    dx.update_movie_to_graph(&movie).unwrap();
    // 待つ時間には上限がある。待った時間は、2フレーム分に当たる。
    assert!(waited >= Duration::from_millis(900), "{waited:?}");
    assert_eq!(position(&dx, &movie), (6, true));
    drop(output);
}

/// 動画の操作。
type Operation = fn(&Dx, &Movie) -> Result<(), Error>;

/// 続きの1ブロックを受け取り、16ビットの整数で表した標本を返す。
fn next_block(output: &ManualSoundOutput) -> Vec<[f32; 2]> {
    let mut block = output.render(1);
    for value in block.as_flattened_mut() {
        *value *= 32768.0;
    }
    block
}

/// ファイルの先頭で、音がないことを認める標本の数。
///
/// Windowsは、AVIでは、読み始めの約2ミリ秒(88標本)の音を返さない。続きの音の時刻は正しい。
const START_GAP: f64 = 100.0;

/// 左が、`start`から1標本ごとに`step`ずつ増える位置の音であることを確かめる。
#[track_caller]
fn assert_sound(output: &ManualSoundOutput, start: f64, step: f64) {
    for (i, [left, right]) in next_block(output).into_iter().enumerate() {
        let position = start + i as f64 * step;
        if position < START_GAP && [left, right] == [0.0; 2] {
            continue;
        }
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

#[allow(dead_code)]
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

#[allow(dead_code)]
fn 終わった後に残っている音は位置を変えると止まる() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let movie = open(&dx, &WITH_SOUND);
    let operations: [Operation; 3] = [
        |dx, movie| dx.seek_movie_to_graph(movie, 0),
        |dx, movie| dx.add_movie_frame_to_graph(movie, 1),
        |dx, movie| dx.pause_movie_to_graph(movie),
    ];
    for operation in operations {
        dx.seek_movie_to_graph(&movie, 900).unwrap();
        set_movie_clock(&dx, Some(0));
        dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
        process(&dx, 100);
        assert_eq!(position(&dx, &movie), (9, false));
        assert_ne!(next_block(&output)[0], [0.0; 2]);
        operation(&dx, &movie).unwrap();
        assert_silent(&output);
    }
}

#[allow(dead_code)]
fn 映像より短い音声は途中で終わる() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = Sound {
        len: Some(4410),
        ..RAMP
    };
    let movie = open(
        &dx,
        &Source {
            sound: Some(sound),
            ..SILENT
        },
    );
    dx.play_movie_to_graph(&movie, PlayType::Loop).unwrap();
    for i in 0..10 {
        assert_sound(&output, f64::from(i) * 441.0, 1.0);
    }
    assert_silent(&output);
    process(&dx, 500);
    assert_eq!(position(&dx, &movie), (5, true));
    assert_silent(&output);
    // 繰り返すと、また鳴る。
    process(&dx, 1000);
    assert_sound(&output, 0.0, 1.0);
    // 音声の終わりより後に移っても、待ち続けない。
    let start = Instant::now();
    dx.seek_movie_to_graph(&movie, 700).unwrap();
    assert!(start.elapsed() < Duration::from_millis(900));
    assert_silent(&output);
}

#[allow(dead_code)]
fn 映像より長い音声は動画の長さで終わる() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = Sound {
        // 16ビットで表せる65534標本より短くする。
        len: Some(60000),
        ..RAMP
    };
    let movie = open(
        &dx,
        &Source {
            sound: Some(sound),
            ..SILENT
        },
    );
    // ファイルの長さは、OSが、映像か、長いほうに合わせる。どちらでも、フレームの数で終わる。
    // 長いほうに合わせると、60000標本は13.6フレームで、13フレームになる。
    let end = dx.movie_total_frame_to_graph(&movie).unwrap() * 4410;
    let last = dx.movie_total_frame_to_graph(&movie).unwrap() - 1;
    dx.seek_movie_to_graph_to_frame(&movie, last).unwrap();
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    for i in 0..10 {
        assert_sound(&output, (end - 4410 + i * 441) as f64, 1.0);
    }
    assert_silent(&output);
}

#[allow(dead_code)]
fn 周波数とチャンネルの数と標本の形式が違う音声を鳴らす() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, output) = manual_with(
        common::builder()
            .out_application_log_valid_flag(true)
            .application_log_save_directory(&dir.0),
    );
    for bits in [16, 24, 32, 64] {
        let sound = Sound {
            bits,
            samples_per_sec: 22050,
            channels: 1,
            sample: |position, _| position as i16,
            ..RAMP
        };
        let movie = open(
            &dx,
            &Source {
                sound: Some(sound),
                ..SILENT
            },
        );
        // 音声だけを使えないときは、開く処理が成功するので、ログで確かめる。
        let log = std::fs::read_to_string(dir.0.join("Log.txt")).unwrap();
        assert!(!log.contains("使えません"), "{bits}: {log}");
        dx.seek_movie_to_graph(&movie, 300).unwrap();
        dx.set_play_speed_rate_movie_to_graph(&movie, 2.0).unwrap();
        dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
        // 毎秒22050の標本を2倍の速さで鳴らすので、44100Hzの出力では、1つずつ進む。
        let block = next_block(&output);
        for (i, frame) in block.iter().enumerate() {
            for value in frame {
                assert!(
                    (value - (6615 + i) as f32).abs() <= 1.0,
                    "{bits} {i}: {value}"
                );
            }
        }
    }
}

#[allow(dead_code)]
fn 音声のチャンネルの配置を使う() {
    let _lock = common::lock();
    let (dx, output) = manual();
    // 3つ目のチャンネルだけに音がある。前方左右と、このマスクでは中央。既定の配置では、低音用になる。
    let sound = Sound {
        channels: 3,
        channel_mask: Some(0x7),
        sample: |_, channel| if channel == 2 { 1000 } else { 0 },
        ..RAMP
    };
    let movie = open(
        &dx,
        &Source {
            sound: Some(sound),
            ..SILENT
        },
    );
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    // 中央の音は、左右に1/√2ずつ振り分ける。
    for value in next_block(&output)[BLOCK - 1] {
        assert!((value - 707.1).abs() < 1.0, "{value}");
    }
}

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
fn 極端な速度でも再生できる() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let movie = open(&dx, &WITH_SOUND);
    for (speed, end) in [
        (1e-300, (0, true)),
        (1000.0, (9, false)),
        (f64::MAX, (9, false)),
    ] {
        dx.seek_movie_to_graph(&movie, 0).unwrap();
        set_movie_clock(&dx, Some(0));
        dx.set_play_speed_rate_movie_to_graph(&movie, speed)
            .unwrap();
        dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
        output.render(1);
        process(&dx, 1000);
        assert_eq!(position(&dx, &movie), end, "{speed}");
    }
}

/// 全画素が`value`の、`SILENT`と同じ大きさの画像。
fn plain(value: u8) -> BaseImage {
    let pixels = vec![[value, value, value, 255]; (SIZE.0 * SIZE.1) as usize];
    base_image(ColorData::XRGB8, SIZE.0, &pixels)
}

#[allow(dead_code)]
fn 画像が変わらなければ更新とみなさない() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let movie = open(&dx, &SILENT);
    // 3フレーム目と4フレーム目は、2フレーム目と同じ画像になる。
    // 続けて再生する間は、復号器の位置を合わせ直さない。
    replace_movie_decoder(&movie, |frame, sought| {
        assert!(!sought, "{frame}");
        (!(3..=4).contains(&frame)).then(|| plain(frame as u8 + 50))
    });
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    for (time, value, last_update, is_updated) in [
        (200, 52, 200, true),
        (300, 52, 200, false),
        (450, 52, 200, false),
        (500, 55, 500, true),
    ] {
        process(&dx, time);
        assert_eq!(position(&dx, &movie), (time / 100, true));
        let image = read_back_graph(&dx, movie.graph(), 0).unwrap();
        assert_eq!(image.pixel(3, 4), [value, value, value, 255]);
        assert_eq!(
            dx.last_update_time_movie_to_graph(&movie),
            Ok(Some(last_update))
        );
        let (_, updated) = dx.movie_base_image_to_graph(&movie).unwrap();
        assert_eq!(updated, is_updated, "{time}");
    }
}

#[allow(dead_code)]
fn 復号の途中で操作すると失敗する() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let dx = Rc::new(dx);
    let movie = open(&dx, &SILENT);
    let results = Rc::new(RefCell::new(Vec::new()));
    let (inner_dx, inner_results) = (Rc::downgrade(&dx), Rc::clone(&results));
    // 動画が自分自身を持ち続けないように、後で取り除く。
    let inner_movie = Rc::new(RefCell::new(Some(movie.clone())));
    let slot = Rc::clone(&inner_movie);
    replace_movie_decoder(&movie, move |frame, _| {
        let dx = inner_dx.upgrade().unwrap();
        let slot = slot.borrow();
        let movie = slot.as_ref().unwrap();
        inner_results.borrow_mut().extend([
            dx.play_movie_to_graph(movie, PlayType::Back),
            dx.pause_movie_to_graph(movie),
            dx.seek_movie_to_graph(movie, 0),
            dx.seek_movie_to_graph_to_frame(movie, 0),
            dx.update_movie_to_graph(movie),
        ]);
        // 状態は調べられ、メッセージの処理も続けられる。
        assert_eq!(dx.tell_movie_to_graph_to_frame(movie), Ok(3));
        assert_eq!(dx.movie_state_to_graph(movie), Ok(true));
        dx.movie_base_image_to_graph(movie).unwrap();
        assert_eq!(dx.process_message(), Ok(true));
        Some(plain(frame as u8))
    });
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    process(&dx, 300);
    assert_eq!(
        results.take(),
        [(); 5].map(|()| Err(MovieError::Busy.into()))
    );
    // 元の処理は、最後まで行われる。
    assert_eq!(position(&dx, &movie), (3, true));
    let image = read_back_graph(&dx, movie.graph(), 0).unwrap();
    assert_eq!(image.pixel(0, 0), [3, 3, 3, 255]);

    // 止まっている間の操作の途中では、フレームの加算も失敗する。
    dx.pause_movie_to_graph(&movie).unwrap();
    let (inner_dx, inner_results) = (Rc::downgrade(&dx), Rc::clone(&results));
    let slot = Rc::clone(&inner_movie);
    replace_movie_decoder(&movie, move |_, _| {
        let dx = inner_dx.upgrade().unwrap();
        let result = dx.add_movie_frame_to_graph(slot.borrow().as_ref().unwrap(), 1);
        inner_results.borrow_mut().push(result);
        None
    });
    dx.add_movie_frame_to_graph(&movie, 2).unwrap();
    assert_eq!(results.take(), [Err(MovieError::Busy.into())]);
    assert_eq!(position(&dx, &movie), (5, false));
    inner_movie.take();
}

#[allow(dead_code)]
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
        let [_, right] = next_block(&output)[BLOCK - 1];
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

    // 元の音より大きくでき、上限は100デシベル。log10(510 / 255) × 50 × 100 = 1505.1…
    dx.change_movie_volume_to_graph(510, &movie).unwrap();
    assert_eq!(volumes(), (11505, 510));
    for volume in [20000, 20001, u32::MAX] {
        dx.set_movie_volume_to_graph(0, &movie).unwrap();
        dx.set_movie_volume_to_graph(volume, &movie).unwrap();
        assert_eq!(volumes().0, 20000);
    }
    dx.set_movie_volume_to_graph(0, &movie).unwrap();
    dx.change_movie_volume_to_graph(u32::MAX, &movie).unwrap();
    assert_eq!(volumes().0, 20000);
    // 古い式では、log10(128 / 255) × 10 × 100 = -299.3…
    dx.set_use_old_volume_calc_flag(true);
    dx.change_movie_volume_to_graph(128, &movie).unwrap();
    assert_eq!(volumes(), (9701, 128));
    // 10^(-1000 / 1000) × 255 = 25.5
    dx.set_movie_volume_to_graph(9000, &movie).unwrap();
    assert_eq!(volumes(), (9000, 26));
    dx.set_use_old_volume_calc_flag(false);

    // 音量は、位置を変えても、繰り返しても変わらない。-10デシベル。
    let quiet = -4000.0 * 10_f32.powf(-0.5);
    dx.seek_movie_to_graph(&movie, 500).unwrap();
    right(quiet);
    dx.pause_movie_to_graph(&movie).unwrap();
    dx.play_movie_to_graph(&movie, PlayType::Loop).unwrap();
    right(quiet);
    process(&dx, 700);
    right(quiet);

    // 音声がない動画でも、設定した値を返す。
    let silent = open(&dx, &SILENT);
    dx.set_movie_volume_to_graph(3000, &silent).unwrap();
    assert_eq!(dx.movie_volume_to_graph(&silent), Ok(3000));
}

#[allow(dead_code)]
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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
        sound: Some(Sound {
            sample: |position, _| {
                let phase = f64::from(position) * 100.0 / 44100.0;
                ((phase * std::f64::consts::TAU).sin() * 10000.0) as i16
            },
            ..RAMP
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
        for (x, y) in [
            // 四隅と、白い範囲との境目の両側。余白が混ざったり、位置がずれたりすると、色が変わる。
            (0, 0),
            (99, 0),
            (0, 67),
            (99, 67),
            (46, 5),
            (53, 5),
            (5, 30),
            (5, 37),
            (70, 50),
        ] {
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
    // AACの符号化器は、先頭に無音を加えることがあるので、0.1秒を読み飛ばす。
    output.render(10);
    // 1ブロックに、ちょうど1周期が入る。
    for _ in 0..20 {
        let block = next_block(&output);
        for channel in 0..2 {
            let samples = block.iter().map(|frame| frame[channel].abs());
            let amplitude = samples.fold(0.0, f32::max);
            assert!((amplitude - 10000.0).abs() < 1000.0, "{amplitude}");
        }
    }
}

/// 位置だけで色が決まる動画。どのフレームを表示していても、同じ画素になる。
const STILL: Source = Source {
    rate: (50, 1),
    pixel: |_, x, y| pixel(0, x, y),
    ..SILENT
};

#[allow(dead_code)]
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

    let shown = presentation(&dx).unwrap().image;
    assert_eq!(shown.pixel(128, 102), opaque(pixel(0, 0, 0)));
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

#[allow(dead_code)]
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

/// 試験で送る、入力の状態を変えるメッセージ。`PRESS`は、`wparam`のキーかボタンを押した状態にする。
const RELEASE: u32 = WM_APP + 1;
const PRESS: u32 = WM_APP + 2;
/// 動画を表示する処理が、メッセージを処理し始めたことを知るために送る。
const START: u32 = WM_APP + 3;

const KEY: usize = VK_Z.0 as usize;

/// このスレッドで、`key`のキーかボタンだけを押した状態にする。
fn set_key(key: Option<usize>) {
    let mut state = [0; 256];
    if let Some(key) = key {
        state[key] = 0x80;
    }
    // SAFETY: このスレッドの状態を変えるだけで、前提条件はない。
    unsafe { SetKeyboardState(&state) }.unwrap();
}

/// カーソルを、ウィンドウの中に置く。
fn move_cursor_inside(dx: &Dx) {
    let mut point = POINT { x: 5, y: 5 };
    // SAFETY: `point`は書き込み可能で、ほかに前提条件はない。
    unsafe {
        ClientToScreen(dx.main_window_handle().unwrap(), &mut point).unwrap();
        SetCursorPos(point.x, point.y).unwrap();
    }
}

/// 時計を止めたまま動画を表示し、`messages`を順に送る。
///
/// 前のメッセージが処理されてから300ミリ秒後に次を送るので、間に必ず表示の処理が行われる。
/// 動画は終わらないので、中断したときだけ戻る。戻るまでに処理した、`WM_ACTIVATE`以外の`messages`の数を返す。
fn play_with_messages(play_type: MoviePlayType, messages: &[(u32, usize)]) -> usize {
    let (dx, _output) = manual();
    let dir = TempDir::new();
    let path = dir.write("movie.avi", STILL.avi(32));
    assert_eq!(dx.process_message(), Ok(true));
    common::post(&dx, WM_ACTIVATE, 1);
    assert_eq!(dx.process_message(), Ok(true));
    move_cursor_inside(&dx);
    let count = Rc::new(Cell::new(0));
    let counter = Rc::clone(&count);
    let (sender, receiver) = mpsc::channel();
    // ほかのウィンドウの影響で、OSがアクティブの状態を変えたら、試験で決めた状態に戻す。
    let active = Arc::new(AtomicBool::new(true));
    let wanted = Arc::clone(&active);
    let restore = [0, 1].map(|state| common::repeated_poster(&dx, WM_ACTIVATE, state));
    set_message_hook(&dx, move |message, wparam| {
        match message {
            START => {}
            WM_ACTIVATE => {
                let wanted = wanted.load(Ordering::SeqCst);
                if (wparam & 0xFFFF != 0) != wanted {
                    restore[usize::from(wanted)]();
                }
            }
            RELEASE => set_key(None),
            PRESS => set_key(Some(wparam)),
            WM_CLOSE => {}
            _ => return,
        }
        if !matches!(message, START | WM_ACTIVATE) {
            counter.set(counter.get() + 1);
        }
        // 表示を終えた後は、受け取る側がない。
        let _ = sender.send(message);
    });
    common::post(&dx, START, 0);
    let posts: Vec<_> = messages
        .iter()
        .map(|&(message, wparam)| (message, wparam, common::poster(&dx, message, wparam)))
        .collect();
    let thread = std::thread::spawn(move || {
        let mut previous = START;
        for (message, wparam, post) in posts {
            // ほかの原因で届いた`WM_ACTIVATE`は、数えない。
            while receiver.recv().is_ok_and(|received| received != previous) {}
            std::thread::sleep(Duration::from_millis(300));
            if message == WM_ACTIVATE {
                active.store(wparam != 0, Ordering::SeqCst);
            }
            post();
            previous = message;
        }
    });
    dx.play_movie(&path, 1, play_type).unwrap();
    let received = count.get();
    assert!(matches!(dx.draw_screen(), DrawScreen::Back));
    // 送る側が待ち続けないように、フックを破棄する。
    set_message_hook(&dx, |_, _| {});
    thread.join().unwrap();
    set_key(None);
    received
}

#[allow(dead_code)]
fn キーを押し直すと表示を中断する() {
    let _lock = common::lock();
    // 呼んだときに押されていたキーは、離して押し直すまで判定しない。
    set_key(Some(KEY));
    let messages = [(PRESS, KEY), (RELEASE, 0), (PRESS, KEY), (WM_CLOSE, 0)];
    assert_eq!(play_with_messages(MoviePlayType::BCancel, &messages), 3);
}

#[allow(dead_code)]
fn マウスのボタンを押すと表示を中断する() {
    let _lock = common::lock();
    let messages = [(PRESS, VK_LBUTTON.0.into()), (WM_CLOSE, 0)];
    assert_eq!(play_with_messages(MoviePlayType::BCancel, &messages), 1);
}

#[allow(dead_code)]
fn 表示の途中で失敗しても描画先を戻す() {
    let _lock = common::lock();
    let (dx, _output) = manual_with(common::builder().not_input(true));
    let dir = TempDir::new();
    let path = dir.write("movie.avi", STILL.avi(32));
    dx.set_draw_screen(DrawScreen::Front).unwrap();
    assert_eq!(
        dx.play_movie(&path, 1, MoviePlayType::BCancel),
        Err(InputError::Disabled.into())
    );
    assert!(matches!(dx.draw_screen(), DrawScreen::Front));
    assert_eq!(dx.handle_num(HandleType::Movie), 0);
}

#[allow(dead_code)]
fn 非アクティブの間は表示を中断しない() {
    let _lock = common::lock();
    let messages = [
        (WM_ACTIVATE, 0),
        (PRESS, KEY),
        (RELEASE, 0),
        (WM_ACTIVATE, 1),
        (PRESS, KEY),
        (WM_CLOSE, 0),
    ];
    assert_eq!(play_with_messages(MoviePlayType::BCancel, &messages), 3);
}

#[allow(dead_code)]
fn 中断できない指定ではウィンドウが閉じるまで表示する() {
    let _lock = common::lock();
    let messages = [(PRESS, KEY), (RELEASE, 0), (WM_CLOSE, 0)];
    assert_eq!(play_with_messages(MoviePlayType::Normal, &messages), 3);
}

#[allow(dead_code)]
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
    // 戻った後は、続きから進む。
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1100) {
        assert_eq!(dx.process_message(), Ok(true));
        std::thread::sleep(Duration::from_millis(5));
    }
    let (after, _) = position(&dx, &movie);
    assert!(after >= frame + 2, "{frame} {after}");
}

macro_rules! say { ($($t:tt)*) => {{ use std::io::Write as _; let _ = writeln!(std::io::stderr(), "DIAG {:?} reads={} {}", BEGAN.elapsed(), READS.load(Ordering::SeqCst), format!($($t)*)); }} }
static BEGAN: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);

fn guard(name: &'static str, limit: u64, action: impl FnOnce()) {
    say!("==== {name}");
    let done = Arc::new(AtomicU32::new(0));
    let watch = Arc::clone(&done);
    let thread = std::thread::spawn(move || {
        for i in 0..limit * 10 {
            if watch.load(Ordering::SeqCst) == 1 {
                return;
            }
            if i % 20 == 19 {
                say!("{name} まだ終わらない");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        say!("{name} HANG");
        std::process::exit(3);
    });
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(action));
    done.store(1, Ordering::SeqCst);
    thread.join().unwrap();
    say!(
        "{name} {}",
        match &result {
            Ok(()) => "ok".to_owned(),
            Err(p) => format!(
                "PANIC {:?} {:?}",
                p.downcast_ref::<&str>(),
                p.downcast_ref::<String>()
            ),
        }
    );
}

fn case(name: &'static str) {
    match name {
        "later" => {
            for i in 0..3 {
                guard("後ろを読めない", 12, || {
                    let _lock = common::lock();
                    let dir = TempDir::new();
                    let (dx, output) = manual_with(
                        common::builder()
                            .out_application_log_valid_flag(true)
                            .application_log_save_directory(&dir.0),
                    );
                    let reading = Reading::new(&dx, &LONG);
                    reading.set(FAIL_LATER);
                    let a = dx.open_movie_to_graph("a.avi").unwrap();
                    std::thread::sleep(Duration::from_millis(i * 100));
                    dx.play_movie_to_graph(&a, PlayType::Back).unwrap();
                    let sound = next_block(&output)[BLOCK - 1];
                    let r = dx.process_message();
                    set_movie_clock(&dx, Some(3_000_000));
                    let r1 = dx.process_message();
                    set_movie_clock(&dx, Some(5_500_000));
                    let r2 = dx.process_message();
                    let log = std::fs::read_to_string(dir.0.join("Log.txt")).unwrap();
                    let log: Vec<_> = log.lines().filter(|l| l.contains("使えません")).collect();
                    say!("sound={sound:?} r={r:?} r1={r1:?} r2={r2:?} log={log:?}");
                });
            }
        }
        "loop_fail" | "loop_panic" => {
            let mode = if name == "loop_fail" { FAIL } else { PANIC };
            guard(name, 12, move || {
                let _lock = common::lock();
                let (dx, _output) = manual();
                let reading = Reading::new(&dx, &LONG);
                let movie = dx.open_movie_to_graph("a.avi").unwrap();
                std::thread::sleep(Duration::from_millis(300));
                dx.play_movie_to_graph(&movie, PlayType::Loop).unwrap();
                reading.set(mode);
                for k in 1..=24 {
                    set_movie_clock(&dx, Some(k * 500_000));
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dx.process_message()));
                    let is_ok = matches!(r, Ok(Ok(_)));
                    say!("{k} {:?} pos={:?}", r.map_err(|_| "panic"), position(&dx, &movie));
                    if !is_ok {
                        break;
                    }
                }
                let seek = || dx.seek_movie_to_graph_to_frame(&movie, 59);
                for _ in 0..3 {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(seek));
                    say!("seek {:?}", r.map_err(|_| "panic"));
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dx.process_message()));
                    say!("process {:?}", r.map_err(|_| "panic"));
                }
                drop(movie);
                say!("dropped");
            });
        }
        "t1" => guard("途中で読めなくなると", 25, 途中で読めなくなると再生を止める),
        "t2" => guard("失敗した後は", 25, 失敗した後は動画を開き直す),
        "t3" => guard("再生中の操作で", 25, 再生中の操作で失敗しても再生を止める),
        "t4" => guard("途中で音声だけを", 25, 途中で音声だけを読めなくなると原因をログに出力し再生し直せば鳴る),
        "t5" => guard("読み込み方法のpanic", 25, 読み込み方法のpanicを呼び出し側に伝える),
        "t6" => guard("音声のpanicも", 25, 音声のpanicも呼び出し側に伝える),
        "t7" => guard("途中で切れた", 25, 途中で切れた動画でもpanicしない),
        _ => unreachable!(),
    }
}

#[test]
fn 診断() {
    use std::io::Write as _;
    const CASES: [&str; 10] = [
        "later",
        "loop_fail",
        "loop_panic",
        "t1",
        "t2",
        "t3",
        "t4",
        "t5",
        "t6",
        "t7",
    ];
    if let Ok(name) = std::env::var("DXRUST_CASE") {
        case(CASES.into_iter().find(|case| *case == name).unwrap());
        return;
    }
    for policy in [2, 1, 3, 0] {
        for name in CASES {
            if policy == 0 && name != "loop_fail" {
                continue;
            }
            let _ = writeln!(std::io::stderr(), "DIAG 0 #### policy={policy} {name}");
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["診断", "--test-threads=1"])
                .env("DXRUST_CASE", name)
                .env("DXRUST_POLICY", policy.to_string())
                .env("DXRUST_DIAG", "1")
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&output.stderr).into_owned();
            let lines: Vec<_> = text.lines().filter(|l| l.contains("DIAG")).collect();
            for (i, line) in lines.iter().enumerate() {
                if line.starts_with("DIAG   ") && line.contains("Ok(()) flags=0 ")
                    || line.ends_with("ReadSample>") && i + 3 < lines.len()
                {
                    continue;
                }
                let _ = writeln!(std::io::stderr(), "{line}");
            }
        }
    }
    std::process::exit(4);
}
