//! `examples/`のサンプルの試験。
//!
//! サンプルの処理を取り込んで描いた画素を調べるほか、サンプルの実行ファイルを起動し、閉じると正常に終わることを確かめる。

#![cfg(windows)]

#[expect(dead_code, reason = "`main`は、実行ファイルを起動して試すため")]
#[path = "../examples/basic.rs"]
mod basic;
mod common;
#[expect(dead_code, reason = "`main`は、実行ファイルを起動して試すため")]
#[path = "../examples/image.rs"]
mod image;
#[expect(dead_code, reason = "`main`は、実行ファイルを起動して試すため")]
#[path = "../examples/input.rs"]
mod input;
#[expect(dead_code, reason = "`main`は、実行ファイルを起動して試すため")]
#[path = "../examples/model.rs"]
mod model;
#[expect(dead_code, reason = "`main`は、実行ファイルを起動して試すため")]
#[path = "../examples/shape3d.rs"]
mod shape3d;
#[expect(dead_code, reason = "`main`は、実行ファイルを起動して試すため")]
#[path = "../examples/sound.rs"]
mod sound;
#[expect(dead_code, reason = "`main`は、実行ファイルを起動して試すため")]
#[path = "../examples/string.rs"]
mod string;

use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use common::{
    TempDir,
    graph::{clear, screen},
    input::{foreground, settle_cursor},
};
use dxrust::{
    Dx,
    DxBuilder,
    Error,
    Vector,
    testing::{Image, ManualSoundOutput},
    windows::{
        Win32::{
            Foundation::{HWND, LPARAM, WPARAM},
            UI::{
                Input::KeyboardAndMouse::{
                    SetKeyboardState,
                    VIRTUAL_KEY,
                    VK_DOWN,
                    VK_LBUTTON,
                    VK_RIGHT,
                    VK_SPACE,
                    VK_UP,
                    VK_Z,
                },
                WindowsAndMessaging::{
                    EnumWindows,
                    GetWindowThreadProcessId,
                    IsWindowVisible,
                    PostMessageW,
                    SendMessageW,
                    WM_ACTIVATE,
                    WM_CLOSE,
                },
            },
        },
        core::BOOL,
    },
};

const BLACK: [u8; 4] = [0, 0, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];
/// 画像のサンプルの背景色。
const BLUE: [u8; 4] = [32, 64, 96, 255];

/// `assets/character.png`の色。
const SHIRT: [u8; 4] = [56, 120, 216, 255];
const SKIN: [u8; 4] = [248, 208, 160, 255];
const EYE: [u8; 4] = [24, 24, 32, 255];
const HAIR: [u8; 4] = [120, 72, 40, 255];

fn builder() -> DxBuilder {
    common::builder().graph_mode(640, 480)
}

/// `count`フレーム進め、最後のフレームの画面を返す。
fn run(
    dx: &Dx,
    count: usize,
    back: [u8; 4],
    mut update: impl FnMut(&Dx) -> Result<(), Error>,
) -> Image {
    for _ in 0..count {
        assert!(dx.process_message().unwrap());
        clear(dx, back);
        update(dx).unwrap();
        dx.screen_flip().unwrap();
    }
    screen(dx)
}

/// `[左、上、右、下]`の範囲で、条件に合う画素を囲む最小の範囲を返す。右と下は含まない。
fn bounds(
    image: &Image,
    [left, top, right, bottom]: [u32; 4],
    matches: impl Fn([u8; 4]) -> bool,
) -> Option<[u32; 4]> {
    let mut result: Option<[u32; 4]> = None;
    for y in top..bottom {
        for x in left..right {
            if matches(image.pixel(x, y)) {
                let [x0, y0, x1, y1] = result.unwrap_or([x, y, x + 1, y + 1]);
                result = Some([x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1)]);
            }
        }
    }
    result
}

/// このスレッドのキーとボタンの状態。破棄すると、すべて離す。
struct Keyboard;

impl Keyboard {
    fn press(keys: &[VIRTUAL_KEY]) -> Self {
        let mut state = [0; 256];
        for key in keys {
            state[usize::from(key.0)] = 0x80;
        }
        // SAFETY: このスレッドの状態を変えるだけで、前提条件はない。
        unsafe { SetKeyboardState(&state) }.unwrap();
        Self
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        // SAFETY: このスレッドの状態を変えるだけで、前提条件はない。
        let _ = unsafe { SetKeyboardState(&[0; 256]) };
    }
}

/// 入力を受け取れるように、アクティブな状態にする。
fn activate(dx: &Dx) {
    assert!(dx.process_message().unwrap());
    let window = dx.main_window_handle().unwrap();
    // 前面のウィンドウが、試験の途中で変わらないようにする。
    foreground(window);
    assert!(dx.process_message().unwrap());
    // SAFETY: ポインターを含まないメッセージだけを送る。
    unsafe { SendMessageW(window, WM_ACTIVATE, Some(WPARAM(1)), Some(LPARAM(0))) };
}

#[test]
fn 基本のサンプルは円を端で跳ね返す() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let mut sample = basic::Sample::new(&dx).unwrap();
    let ball = [255, 160, 0, 255];

    let image = run(&dx, 1, BLACK, |dx| sample.update(dx));
    assert_eq!(image.pixel(104, 103), ball);
    assert_eq!(image.pixel(400, 300), [24, 32, 64, 255]);
    assert_eq!(image.pixel(400, 240), WHITE);

    // 横は130フレーム目に620、縦は119フレーム目に457になり、どちらも次のフレームから逆に動く。
    let image = run(&dx, 139, BLACK, |dx| sample.update(dx));
    assert_eq!(image.pixel(580, 394), ball);
    let found = bounds(&image, [0, 260, 640, 480], |pixel| pixel == ball).unwrap();
    assert!(found[0] >= 580 - 24 && found[2] <= 580 + 25, "{found:?}");
    assert!(found[1] >= 394 - 24 && found[3] <= 394 + 25, "{found:?}");
}

#[test]
fn 画像のサンプルはコマを変形して描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let mut sample = image::Sample::new(&dx).unwrap();

    // 画像の(10, 20)は服、(20, 12)は目、(0, 0)は透明。
    let image = run(&dx, 1, BLUE, |dx| sample.update(dx));
    assert_eq!(image.pixel(48 + 10, 64 + 20), SHIRT);
    assert_eq!(image.pixel(48 + 20, 64 + 10), EYE);
    assert_eq!(image.pixel(48, 64), BLUE);
    assert_eq!(image.pixel(184 + 31 - 20, 64 + 12), EYE);
    assert_eq!(image.pixel(184 + 20, 64 + 12), HAIR);
    assert_eq!(image.pixel(288 + 3 * 20 + 1, 64 + 3 * 12 + 1), EYE);
    assert_eq!(image.pixel(288 + 3 * 10 + 1, 64 + 3 * 20 + 1), SHIRT);

    // 半透明。画素の値は、`S * A + D * (1 - A)`を丸めた値から、丸め方の違いの1までずれる。
    for (index, alpha) in [64, 128, 192, 255].into_iter().enumerate() {
        let actual = image.pixel(48 + 48 * index as u32 + 10, 288 + 20);
        for channel in 0..3 {
            let expected = (f64::from(SHIRT[channel]) * f64::from(alpha)
                + f64::from(BLUE[channel]) * f64::from(255 - alpha))
                / 255.0;
            let difference = (f64::from(actual[channel]) - expected).abs();
            assert!(difference <= 1.0, "{alpha}: {actual:?} {expected}");
        }
    }

    // 9フレーム目に2番目のコマに変わり、目が1画素下がる。
    let image = run(&dx, 8, BLUE, |dx| sample.update(dx));
    assert_eq!(image.pixel(48 + 20, 64 + 10), SKIN);
    assert_eq!(image.pixel(48 + 20, 64 + 14), EYE);

    // 40フレーム目は1番目のコマに戻り、歩くキャラクターの左端は48になる。
    let image = run(&dx, 31, BLUE, |dx| sample.update(dx));
    assert_eq!(image.pixel(48 + 20, 400 + 12), EYE);
    // 目の中心の(20, 12)は、画像の中心から(4, -12)の位置にある。2倍に拡大し、時計回りに2ラジアン回す。
    let (sin, cos) = 2.0_f64.sin_cos();
    let eye = (
        512.0 + 2.0 * (4.0 * cos + 12.0 * sin),
        136.0 + 2.0 * (4.0 * sin - 12.0 * cos),
    );
    assert_eq!(image.pixel(eye.0 as u32, eye.1 as u32), EYE);
    assert_eq!(image.pixel(512, 136), SKIN);
}

#[test]
fn 文字のサンプルは揃えと色と向きを変えて描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let mut sample = string::Sample::new(&dx).unwrap();
    let is_drawn = |pixel| pixel != BLACK;

    let first = run(&dx, 1, BLACK, |dx| sample.update(dx));
    // 題名は、中央に揃う。幅を2で割った端数と、字形の左右の余白の差を許す。
    let title = bounds(&first, [0, 40, 640, 110], is_drawn).unwrap();
    let center = (title[0] + title[2]) as i32 / 2;
    assert!((center - 320).abs() <= 6, "{title:?}");
    assert!(title[3] - title[1] >= 24, "{title:?}");
    for color in [[255, 224, 64, 255], [192, 64, 0, 255]] {
        assert!(bounds(&first, title, |pixel| pixel == color).is_some());
    }

    let green = [128, 255, 128, 255];
    let frame_text = [0, 195, 300, 230];
    assert!(bounds(&first, frame_text, |pixel| pixel == green).is_some());
    // 縦書きの文字列は、横より縦に長い。
    let vertical = bounds(&first, [560, 120, 640, 480], is_drawn).unwrap();
    assert!(
        vertical[3] - vertical[1] > 3 * (vertical[2] - vertical[0]),
        "{vertical:?}"
    );

    // 回す文字列は、左上の(320, 340)を中心に、時計回りに回る。80フレーム目では1.6ラジアンで、ほぼ真下を向く。
    let area = [200, 240, 440, 480];
    let start = bounds(&first, area, is_drawn).unwrap();
    assert!(start[2] - start[0] > start[3] - start[1], "{start:?}");
    let last = run(&dx, 79, BLACK, |dx| sample.update(dx));
    let turned = bounds(&last, area, is_drawn).unwrap();
    assert!(turned[3] - turned[1] > turned[2] - turned[0], "{turned:?}");
    assert!(turned[2] <= 330 && turned[1] >= 335, "{turned:?}");

    let is_same = (frame_text[1]..frame_text[3])
        .all(|y| (frame_text[0]..frame_text[2]).all(|x| first.pixel(x, y) == last.pixel(x, y)));
    assert!(!is_same, "フレームの数が変わっていない");
}

#[test]
fn 入力のサンプルはキーとマウスに従う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let mut sample = input::Sample::new(&dx).unwrap();
    let (blue, red) = ([64, 160, 255, 255], [255, 64, 64, 255]);
    let area = [0, 60, 640, 480];
    activate(&dx);
    // カーソルを、四角形から離しておく。
    settle_cursor(|| dx.set_mouse_point(100, 400).unwrap());

    let _keyboard = Keyboard::press(&[]);
    let image = run(&dx, 1, BLACK, |dx| sample.update(dx));
    let found = bounds(&image, area, |pixel| pixel == blue);
    assert_eq!(found, Some([304, 224, 336, 256]));
    let yellow = [255, 224, 64, 255];
    assert_eq!(image.pixel(100, 400), BLACK);
    let ring = bounds(&image, area, |pixel| pixel == yellow).unwrap();
    assert!(ring[0] < 100 && ring[2] > 100 && ring[1] < 400 && ring[3] > 400);

    let _keyboard = Keyboard::press(&[VK_RIGHT, VK_DOWN, VK_Z, VK_LBUTTON]);
    let image = run(&dx, 10, BLACK, |dx| sample.update(dx));
    let found = bounds(&image, area, |pixel| pixel == red);
    assert_eq!(found, Some([344, 264, 376, 296]));
    assert_eq!(image.pixel(100, 400), yellow);

    // 画面の外には出ない。
    let _keyboard = Keyboard::press(&[VK_RIGHT, VK_UP]);
    let image = run(&dx, 100, BLACK, |dx| sample.update(dx));
    let found = bounds(&image, [600, 0, 640, 480], |pixel| pixel == blue);
    assert_eq!(found, Some([608, 0, 640, 32]));
}

#[test]
fn 音のサンプルは曲と効果音を鳴らす() {
    let _lock = common::lock();
    let output = ManualSoundOutput::default();
    let dx = output.apply(builder()).init().unwrap();
    let mut sample = sound::Sample::new(&dx).unwrap();
    let mut update = |count, keys: &[VIRTUAL_KEY]| {
        let _keyboard = Keyboard::press(keys);
        run(&dx, count, BLACK, |dx| sample.update(dx))
    };
    // 続きの1/10秒の、音の大きさの最大値。
    let loudness = || {
        output
            .render(10)
            .into_iter()
            .flatten()
            .fold(0.0_f32, |max, value| max.max(value.abs()))
    };
    activate(&dx);

    // 曲は約4秒なので、5秒後も鳴っていれば、繰り返している。
    let bar = [64, 192, 96, 255];
    let is_bar = |pixel| pixel == bar;
    let image = update(1, &[]);
    assert_eq!(
        bounds(&image, [0, 0, 640, 480], is_bar),
        Some([40, 128, 360, 152])
    );
    assert!(loudness() > 0.0);
    output.render(500);
    assert!(loudness() > 0.0);

    // 音量は160から、1フレームに5ずつ下がる。
    let image = update(32, &[VK_DOWN]);
    assert_eq!(bounds(&image, [0, 0, 640, 480], is_bar), None);
    output.render(10);
    assert_eq!(loudness(), 0.0);

    // 効果音は0.2秒で、押し続けても1回だけ鳴る。
    update(1, &[VK_SPACE]);
    assert!(loudness() > 0.0);
    output.render(30);
    update(5, &[VK_SPACE]);
    assert_eq!(loudness(), 0.0);
    update(1, &[]);
    update(1, &[VK_SPACE]);
    assert!(loudness() > 0.0);
    output.render(30);

    let image = update(60, &[VK_UP]);
    assert_eq!(
        bounds(&image, [0, 0, 640, 480], is_bar),
        Some([40, 128, 550, 152])
    );
    assert!(loudness() > 0.0);
}

/// 3Dの座標が映る画素の色。
#[track_caller]
fn color_at(dx: &Dx, image: &Image, x: f32, y: f32, z: f32) -> [i32; 3] {
    let position = dx
        .conv_world_pos_to_screen_pos(Vector::new(x, y, z))
        .unwrap();
    let [r, g, b, _] = image.pixel(position.x as u32, position.y as u32);
    [r, g, b].map(i32::from)
}

/// `color`の中で、`channel`番目の成分がほかより明らかに強いことを確かめる。
#[track_caller]
fn assert_dominant(color: [i32; 3], channel: usize) {
    for other in (0..3).filter(|other| *other != channel) {
        assert!(color[channel] > color[other] + 30, "{color:?}");
    }
}

#[test]
fn 図形のサンプルは図形と影を描きカメラを回す() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let mut sample = shape3d::Sample::new(&dx).unwrap();
    let sky = [96, 144, 192, 255];

    let image = run(&dx, 1, sky, |dx| sample.update(dx));
    assert_eq!(image.pixel(5, 5), sky);
    // 注視点にある球、手前から見た立方体と円錐。
    let [r, g, b, _] = image.pixel(320, 240).map(i32::from);
    assert_dominant([r, g, b], 1);
    assert_dominant(color_at(&dx, &image, -150.0, 50.0, -50.0), 0);
    assert_dominant(color_at(&dx, &image, 150.0, 40.0, -42.0), 2);
    // 光は(0.5, -1, 0.5)の向きに進むので、立方体の(-120, 90, 30)の影は、床の(-75, 0, 75)に落ちる。
    let shadow = color_at(&dx, &image, -75.0, 0.0, 75.0);
    let lit = color_at(&dx, &image, -250.0, 0.0, -250.0);
    assert!(shadow[0] * 2 < lit[0], "{shadow:?} {lit:?}");

    // 1フレームに0.01ラジアン回るので、315フレーム目には、ほぼ反対側から見る。立方体は右側に映る。
    let front = dx
        .conv_world_pos_to_screen_pos(Vector::new(-150.0, 50.0, 0.0))
        .unwrap();
    // その半分では、+Xの側から見る。
    run(&dx, 157, sky, |dx| sample.update(dx));
    let camera = dx.camera_position();
    assert!(camera.x > 100.0 && camera.z.abs() < 10.0, "{camera:?}");
    let image = run(&dx, 157, sky, |dx| sample.update(dx));
    let back = dx
        .conv_world_pos_to_screen_pos(Vector::new(-150.0, 50.0, 0.0))
        .unwrap();
    assert!(front.x < 320.0 && back.x > 320.0, "{front:?} {back:?}");
    // こちら側の面には光が当たらないので、立方体の上の面と、円錐の光に向いた部分を調べる。
    assert_eq!(color_at(&dx, &image, -150.0, 50.0, 50.0), [0, 0, 0]);
    assert_dominant(color_at(&dx, &image, -150.0, 100.0, 0.0), 0);
    assert_dominant(color_at(&dx, &image, 119.7, 40.0, 30.3), 2);
}

#[test]
fn モデルのサンプルは手足を動かす() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let mut sample = model::Sample::new(&dx).unwrap();
    let back = [64, 96, 128, 255];

    let image = run(&dx, 1, back, |dx| sample.update(dx));
    assert_eq!(image.pixel(5, 200), back);
    // 胴体は赤、頭は黄色。
    assert_dominant(color_at(&dx, &image, 0.0, 16.0, -5.0), 0);
    let head = color_at(&dx, &image, 0.0, 28.0, -5.0);
    assert!(head[0] > head[2] + 60 && head[1] > head[2] + 60, "{head:?}");
    // 腕は、肩の高さの22から、8まで真下に下がっている。
    let is_back = |color: [i32; 3]| color == [64, 96, 128];
    assert!(!is_back(color_at(&dx, &image, -10.5, 9.0, -2.5)));
    assert!(is_back(color_at(&dx, &image, -14.0, 9.0, 0.0)));
    // 足の先は、床の高さの0にある。
    assert!(!is_back(color_at(&dx, &image, 4.5, 1.0, -3.0)));

    // 21フレーム目に、時刻10の姿勢になる。腕は40度振れ、手の高さは22 - 14 * cos(40°) = 11.3より上になる。
    // モデルは0.4ラジアン回っている。
    let image = run(&dx, 20, back, |dx| sample.update(dx));
    let (sin, cos) = 0.4_f32.sin_cos();
    let at =
        |x: f32, y: f32, z: f32| color_at(&dx, &image, x * cos + z * sin, y, z * cos - x * sin);
    assert!(is_back(at(-10.5, 9.0, -2.5)));
    // 肩から40度の方向へ10だけ離れた位置。左右の腕は逆に振れるので、手前と奥のどちらかにある。
    let hands = [-6.4, 6.4].map(|z| !is_back(at(-11.9, 22.0 - 7.7, z)));
    assert!(hands.contains(&true), "{hands:?}");
}

/// サンプルの実行ファイル。破棄すると終了させる。
struct Process {
    name: &'static str,
    child: Child,
}

impl Drop for Process {
    fn drop(&mut self) {
        // すでに終わっているときの失敗は、無視してよい。
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 試験の実行ファイルの近くから、`cargo`が作ったサンプルのフォルダーを探す。
fn examples_dir() -> PathBuf {
    let test = std::env::current_exe().unwrap();
    test.ancestors()
        .map(|dir| dir.join("examples"))
        .find(|dir| dir.join("basic.exe").is_file())
        .expect("サンプルがない。`cargo build --examples`で作る")
}

/// `process`の、表示しているウィンドウを探す。
fn visible_window(process: u32) -> Option<HWND> {
    struct Search {
        process: u32,
        window: Option<HWND>,
    }

    unsafe extern "system" fn check(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `search`は、`EnumWindows`を呼ぶ間だけ有効な`Search`を指し、ほかからは使われない。
        let search = unsafe { &mut *(search.0 as *mut Search) };
        let mut process = 0;
        // SAFETY: `process`は書き込み可能である。
        unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        // SAFETY: 前提条件はない。
        if process == search.process && unsafe { IsWindowVisible(window) }.as_bool() {
            search.window = Some(window);
        }
        search.window.is_none().into()
    }

    let mut search = Search {
        process,
        window: None,
    };
    // 見つけて途中でやめたときも、失敗が返る。
    // SAFETY: `check`は、`search`が有効な間だけ呼ばれる。
    let _ = unsafe { EnumWindows(Some(check), LPARAM(&raw mut search as isize)) };
    search.window
}

#[test]
fn サンプルの実行ファイルは閉じるまで動き正常に終わる() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let examples = examples_dir();
    let names = [
        "basic", "image", "string", "input", "sound", "shape3d", "model",
    ];
    for name in names {
        let child = Command::new(examples.join(format!("{name}.exe")))
            .current_dir(&dir.0)
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let mut process = Process { name, child };

        let limit = Instant::now() + Duration::from_secs(60);
        let window = loop {
            let status = process.child.try_wait().unwrap();
            assert_eq!(status, None, "{name}は、閉じる前に終わった");
            if let Some(window) = visible_window(process.child.id()) {
                break window;
            }
            assert!(Instant::now() < limit, "{name}のウィンドウが出ない");
            std::thread::sleep(Duration::from_millis(50));
        };
        // 読み込みと描画の失敗で終わらないことを確かめるため、しばらく動かす。
        std::thread::sleep(Duration::from_secs(1));
        let status = process.child.try_wait().unwrap();
        assert_eq!(status, None, "{name}は、閉じる前に終わった");
        // SAFETY: ポインターを含まないメッセージだけを送る。
        unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
        let limit = Instant::now() + Duration::from_secs(60);

        let status = loop {
            if let Some(status) = process.child.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < limit, "{name}が終わらない");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(status.success(), "{}: {status}", process.name);
    }
}
