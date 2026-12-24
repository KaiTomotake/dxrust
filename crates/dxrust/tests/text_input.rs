//! 文字列入力とIMEの試験。
//!
//! 文字とキーは、ウィンドウメッセージで送る。期待する画面は、`draw_string.rs`と`shape2d.rs`で確かめた関数で、
//! 決まった位置に文字と矩形を描いて作る。変換中の文字列は、IMEから得た値の代わりに設定する。

mod common;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use common::{
    graph::{Rgba, clear, color, screen},
    post,
};
use dxrust::{
    BlendMode,
    CoreError,
    CtrlCode,
    DrawScreen,
    Dx,
    Error,
    Font,
    FontOptions,
    FontType,
    GraphicsError,
    HandleType,
    ImeInputMode,
    InputChar,
    InputError,
    KeyInputCharType,
    KeyInputEndCharaMode,
    KeyInputHandle,
    KeyInputOptions,
    KeyInputResult,
    KeyInputState,
    KeyInputStringColor,
    ObtainsStringClip,
    ObtainsStringOptions,
    ObtainsStringPosition,
    Rect,
    ShapeStyle,
    StringColor,
    StringSelect,
    check_font_name,
    testing::{self, Image, ImeComposition},
    windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::DataExchange::{CloseClipboard, OpenClipboard},
        UI::{
            Input::{
                Ime::{
                    ATTR_CONVERTED,
                    ATTR_INPUT,
                    ATTR_TARGET_CONVERTED,
                    IMN_CLOSECANDIDATE,
                    IMR_RECONVERTSTRING,
                    ImmGetContext,
                    ImmReleaseContext,
                    RECONVERTSTRING,
                },
                KeyboardAndMouse::{
                    SetKeyboardState,
                    VIRTUAL_KEY,
                    VK_A,
                    VK_CONTROL,
                    VK_DELETE,
                    VK_DOWN,
                    VK_END,
                    VK_HOME,
                    VK_LEFT,
                    VK_NEXT,
                    VK_PRIOR,
                    VK_RIGHT,
                    VK_SHIFT,
                    VK_UP,
                },
            },
            WindowsAndMessaging::{
                AppendMenuW,
                CreateMenu,
                MF_STRING,
                PostMessageW,
                SC_KEYMENU,
                SendMessageW,
                SetMenu,
                WM_ACTIVATE,
                WM_APP,
                WM_CHAR,
                WM_CLOSE,
                WM_IME_COMPOSITION,
                WM_IME_ENDCOMPOSITION,
                WM_IME_NOTIFY,
                WM_IME_REQUEST,
                WM_IME_SETCONTEXT,
                WM_IME_STARTCOMPOSITION,
                WM_KEYDOWN,
                WM_SYSCHAR,
                WM_SYSCOMMAND,
            },
        },
    },
};

const BACKGROUND: Rgba = [40, 90, 200, 255];
const WHITE: Rgba = [255, 255, 255, 255];
const BLACK: Rgba = [0, 0, 0, 255];
const RED: Rgba = [255, 0, 0, 255];
const YELLOW: Rgba = [255, 255, 0, 255];
const CYAN: Rgba = [0, 255, 255, 255];

/// 続けて届いた同じ文字も受け取る設定の`Dx`。
fn init() -> Dx {
    let dx = common::builder().init().unwrap();
    dx.set_windows10_wm_char_cancel_time(None);
    dx
}

fn hwnd(dx: &Dx) -> HWND {
    dx.main_window_handle().unwrap()
}

fn send(dx: &Dx, message: u32, wparam: usize) -> isize {
    // SAFETY: ポインターを含まないメッセージだけを送る。
    unsafe { SendMessageW(hwnd(dx), message, Some(WPARAM(wparam)), Some(LPARAM(0))) }.0
}

fn send_text(dx: &Dx, text: &str) {
    for unit in text.encode_utf16() {
        send(dx, WM_CHAR, unit.into());
    }
}

fn post_text(dx: &Dx, text: &str) {
    for unit in text.encode_utf16() {
        post(dx, WM_CHAR, unit.into());
    }
}

fn send_key(dx: &Dx, key: VIRTUAL_KEY) {
    send(dx, WM_KEYDOWN, key.0.into());
}

/// このスレッドで、`keys`だけを押した状態にする。
fn press_keys(keys: &[VIRTUAL_KEY]) {
    let mut state = [0; 256];
    for key in keys {
        state[usize::from(key.0)] = 0x80;
    }
    // SAFETY: このスレッドの状態を変えるだけで、前提条件はない。
    unsafe { SetKeyboardState(&state) }.unwrap();
}

fn process(dx: &Dx) {
    assert!(dx.process_message().unwrap());
}

/// 届いた文字をすべて取り出す。
fn take_input(dx: &Dx) -> Vec<InputChar> {
    std::iter::from_fn(|| dx.input_char(true)).collect()
}

fn chars(text: &str) -> Vec<InputChar> {
    text.chars().map(InputChar::Char).collect()
}

/// `options`の入力欄を作り、アクティブにする。
fn active(dx: &Dx, options: &KeyInputOptions) -> KeyInputHandle {
    let input = dx.make_key_input(options).unwrap();
    dx.set_active_key_input(Some(&input)).unwrap();
    input
}

#[track_caller]
fn assert_text(dx: &Dx, input: &KeyInputHandle, text: &str, cursor: usize) {
    process(dx);
    assert_eq!(dx.key_input_string(input).unwrap(), text);
    assert_eq!(dx.key_input_cursor_position(input).unwrap(), cursor);
}

#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, expected: &str) {
    assert!(
        matches!(&result, Err(Error::Core(CoreError::InvalidArgument { name, .. })) if *name == expected),
        "{result:?}"
    );
}

/// 文字の幅が半角10、全角20で、縁のない、大きさが20のフォント。
fn test_font(dx: &Dx) -> Font {
    const NAME: &str = "MS Gothic";
    assert!(check_font_name(NAME, None).unwrap(), "{NAME}がない");
    let font = dx
        .create_font_to_handle(&FontOptions {
            name: Some(NAME.into()),
            size: 20,
            thickness: 4,
            font_type: FontType::Normal,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(dx.font_char_info(&font, "a").unwrap().next_char_x, 10);
    assert_eq!(dx.font_char_info(&font, "あ").unwrap().next_char_x, 20);
    font
}

/// `init`に加えて、入力欄に`test_font`を使う。
fn init_draw() -> (Dx, Font) {
    let dx = init();
    let font = test_font(&dx);
    dx.set_key_input_string_font(Some(&font)).unwrap();
    clear(&dx, BACKGROUND);
    (dx, font)
}

/// 背景を描いてから`draw`を呼んだ後の、裏画面。
fn drawn(dx: &Dx, draw: impl FnOnce()) -> Image {
    clear(dx, BACKGROUND);
    draw();
    screen(dx)
}

/// 左上が`(x, y)`の、文字の高さの矩形を塗る。
fn cell(dx: &Dx, (x, y): (i32, i32), width: i32, fill: Rgba) {
    let rect = Rect::new(x, y, x + width, y + 20);
    dx.draw_box(rect, color(fill), ShapeStyle::Fill).unwrap();
}

/// 決まった位置に、`text`を1文字ずつ描く。
fn letters(dx: &Dx, font: &Font, (mut x, y): (i32, i32), text: &str, body: Rgba) {
    for ch in text.chars() {
        dx.draw_string_to_handle(x, y, ch, color(body), font)
            .unwrap();
        x += if ch.is_ascii() { 10 } else { 20 };
    }
}

#[track_caller]
fn assert_same(actual: &Image, expected: &Image) {
    assert!(
        expected.pixels.iter().any(|pixel| *pixel != BACKGROUND),
        "期待する画面に何もない"
    );
    common::assert_pixels(actual, |x, y| expected.pixel(x, y));
}

#[track_caller]
fn assert_background(actual: &Image) {
    common::assert_pixels(actual, |_, _| BACKGROUND);
}

/// ほかのスレッドがクリップボードを使っている間に、`operate`を呼ぶ。
fn with_clipboard(operate: impl FnOnce()) {
    let (opened, wait_opened) = mpsc::channel();
    let (release, wait_release) = mpsc::channel::<()>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            // SAFETY: 所有者のウィンドウは指定しない。開いたスレッドで閉じる。
            unsafe {
                let limit = Instant::now() + Duration::from_secs(10);
                while OpenClipboard(None).is_err() {
                    assert!(Instant::now() < limit, "クリップボードを開けない");
                    std::thread::sleep(Duration::from_millis(5));
                }
                opened.send(()).unwrap();
                // `operate`が終わるかpanicすると、送る側が破棄され、先に進む。
                let _ = wait_release.recv();
                CloseClipboard().unwrap();
            }
        });
        let _release = release;
        wait_opened.recv().unwrap();
        operate();
    });
}

#[test]
fn 文字を古い順に取り出す() {
    let _lock = common::lock();
    let dx = init();
    assert_eq!(dx.input_char(true), None);
    send_text(&dx, "aあ😀\r\u{3}\u{7F}");
    send_key(&dx, VK_LEFT);
    // 文字になるキーの`WM_KEYDOWN`は、`WM_CHAR`と重なるため、使わない。
    send_key(&dx, VK_A);

    // 取り除かなければ、同じ文字を返す。
    assert_eq!(dx.input_char(false), Some('a'.into()));
    assert_eq!(dx.input_char(false), Some('a'.into()));
    assert_eq!(
        take_input(&dx),
        [
            'a'.into(),
            'あ'.into(),
            '😀'.into(),
            CtrlCode::Enter.into(),
            CtrlCode::Copy.into(),
            CtrlCode::Left.into(),
        ]
    );
    assert_eq!(dx.input_char(false), None);
}

#[test]
fn 操作のキーを区別する() {
    let _lock = common::lock();
    let dx = init();
    let keys = [
        (VK_DELETE, CtrlCode::Delete),
        (VK_LEFT, CtrlCode::Left),
        (VK_RIGHT, CtrlCode::Right),
        (VK_UP, CtrlCode::Up),
        (VK_DOWN, CtrlCode::Down),
        (VK_HOME, CtrlCode::Home),
        (VK_END, CtrlCode::End),
        (VK_PRIOR, CtrlCode::PageUp),
        (VK_NEXT, CtrlCode::PageDown),
    ];
    for (key, _) in keys {
        send_key(&dx, key);
    }
    assert_eq!(take_input(&dx), keys.map(|(_, code)| InputChar::Ctrl(code)));
}

#[test]
fn 続けて届いた同じ文字を無視する() {
    let _lock = common::lock();
    let dx = init();
    send_text(&dx, "aab");
    assert_eq!(take_input(&dx), chars("aab"));

    dx.set_windows10_wm_char_cancel_time(Some(Duration::from_secs(3600)));
    // 直前の文字だけと比べる。`%`とVK_LEFTは、番号は同じだが、別の入力である。
    send_text(&dx, "aabba%");
    send_key(&dx, VK_LEFT);
    send_key(&dx, VK_LEFT);
    let mut expected = chars("aba%");
    expected.push(CtrlCode::Left.into());
    assert_eq!(take_input(&dx), expected);

    dx.set_windows10_wm_char_cancel_time(Some(Duration::from_millis(1)));
    send_text(&dx, "c");
    std::thread::sleep(Duration::from_millis(5));
    send_text(&dx, "c");
    assert_eq!(take_input(&dx), chars("cc"));
}

#[test]
fn 文字を加えて捨てる() {
    let _lock = common::lock();
    let dx = init();
    dx.stock_input_char('x').unwrap();
    dx.stock_input_char(CtrlCode::Home).unwrap();
    dx.stock_input_char('\u{8}').unwrap();
    assert_eq!(
        take_input(&dx),
        [
            'x'.into(),
            CtrlCode::Home.into(),
            CtrlCode::Backspace.into()
        ]
    );

    for _ in 0..1024 {
        dx.stock_input_char('y').unwrap();
    }
    let full = dx.stock_input_char('z');
    assert!(
        matches!(full, Err(Error::Input(InputError::CharBufferFull))),
        "{full:?}"
    );
    send_text(&dx, "z");
    assert_eq!(take_input(&dx), vec![InputChar::Char('y'); 1024]);

    dx.stock_input_char('x').unwrap();
    dx.clear_input_char_buf();
    assert_eq!(dx.input_char(true), None);
}

#[test]
fn 文字が入力されるまで待つ() {
    let _lock = common::lock();
    let dx = init();
    let thread = common::post_later(&dx, Duration::from_millis(30), WM_CHAR, 'a' as usize);
    assert_eq!(dx.input_char_wait(false).unwrap(), Some('a'.into()));
    thread.join().unwrap();
    // すでに保管していれば、すぐに返す。
    assert_eq!(dx.input_char_wait(true).unwrap(), Some('a'.into()));
    assert_eq!(dx.input_char(true), None);

    post(&dx, WM_CLOSE, 0);
    assert_eq!(dx.input_char_wait(true).unwrap(), None);
}

#[test]
fn システム文字を取得する() {
    let _lock = common::lock();
    let dx = init();
    assert_eq!(dx.input_system_char(true), None);
    assert_eq!(send(&dx, WM_SYSCHAR, 'a' as usize), 0);
    send(&dx, WM_SYSCHAR, 'b' as usize);
    // 最後の文字だけを保管する。
    assert_eq!(dx.input_system_char(false), Some('b'));
    assert_eq!(dx.input_system_char(true), Some('b'));
    assert_eq!(dx.input_system_char(true), None);
    assert_eq!(dx.input_char(true), None);
}

#[test]
fn キーで編集する() {
    let _lock = common::lock();
    let dx = init();
    let input = active(&dx, &KeyInputOptions::new(10));
    send_text(&dx, "aあc");
    assert_text(&dx, &input, "aあc", 5);
    // 入力欄に渡した文字は、残らない。
    assert_eq!(dx.input_char(true), None);

    send_key(&dx, VK_LEFT);
    send_text(&dx, "\u{8}😀");
    assert_text(&dx, &input, "a😀c", 5);
    send_key(&dx, VK_HOME);
    send_key(&dx, VK_DELETE);
    assert_text(&dx, &input, "😀c", 0);
    send_key(&dx, VK_RIGHT);
    assert_text(&dx, &input, "😀c", 4);
    send_key(&dx, VK_END);
    assert_text(&dx, &input, "😀c", 5);
}

#[test]
fn 文字が届いたときの修飾キーを使う() {
    let _lock = common::lock();
    let dx = init();
    let input = active(&dx, &KeyInputOptions::new(20));
    send_text(&dx, "abc");
    press_keys(&[VK_SHIFT]);
    send_key(&dx, VK_LEFT);
    send_key(&dx, VK_LEFT);
    // 処理する前に離しても、範囲を選択する。
    press_keys(&[]);
    process(&dx);
    assert_eq!(dx.key_input_select_area(&input).unwrap(), Some((3, 1)));
    assert_text(&dx, &input, "abc", 1);

    // 改行を入力できる入力欄では、Ctrl+Homeだけが先頭に戻る。
    let options = KeyInputOptions {
        enable_new_line: true,
        ..KeyInputOptions::new(20)
    };
    let input = active(&dx, &options);
    send_text(&dx, "a\rbc");
    send_key(&dx, VK_HOME);
    assert_text(&dx, &input, "a\nbc", 2);
    press_keys(&[VK_CONTROL]);
    send_key(&dx, VK_HOME);
    press_keys(&[]);
    assert_text(&dx, &input, "a\nbc", 0);
    // `stock_input_char`は、呼び出したときの状態を使う。
    press_keys(&[VK_SHIFT]);
    dx.stock_input_char(CtrlCode::Down).unwrap();
    press_keys(&[]);
    process(&dx);
    assert_eq!(dx.key_input_select_area(&input).unwrap(), Some((0, 2)));
}

#[test]
fn クリップボードを使う() {
    let _lock = common::lock();
    let dx = init();
    dx.set_clipboard_text("貼り付け\r\n1").unwrap();
    let input = active(&dx, &KeyInputOptions::new(20));
    send_text(&dx, "a\u{16}");
    assert_text(&dx, &input, "a貼り付け1", 14);

    send_text(&dx, "\u{1}");
    process(&dx);
    assert_eq!(dx.key_input_select_area(&input).unwrap(), Some((0, 14)));
    dx.set_key_input_select_area(Some((1, 4)), &input).unwrap();
    send_text(&dx, "\u{3}");
    assert_text(&dx, &input, "a貼り付け1", 14);
    assert_eq!(dx.clipboard_text().unwrap().as_deref(), Some("貼"));

    dx.set_key_input_select_area(Some((13, 4)), &input).unwrap();
    send_text(&dx, "\u{18}");
    assert_text(&dx, &input, "a貼1", 4);
    assert_eq!(dx.clipboard_text().unwrap().as_deref(), Some("り付け"));
    // 選択範囲がなければ、クリップボードを変えない。
    send_text(&dx, "\u{3}\u{18}");
    assert_text(&dx, &input, "a貼1", 4);
    assert_eq!(dx.clipboard_text().unwrap().as_deref(), Some("り付け"));

    // ほかのスレッドが使っていて格納できなければ、文字列を消さず、入力を続ける。
    dx.set_key_input_select_area(Some((0, 4)), &input).unwrap();
    with_clipboard(|| {
        send_text(&dx, "\u{18}\u{16}");
        process(&dx);
    });
    assert_eq!(dx.key_input_select_area(&input).unwrap(), Some((0, 4)));
    assert_eq!(dx.key_input_string(&input).unwrap(), "a貼1");
    send_text(&dx, "\u{18}");
    assert_text(&dx, &input, "1", 0);
}

#[test]
fn 最大の文字数を守る() {
    let _lock = common::lock();
    let dx = init();
    let input = active(&dx, &KeyInputOptions::new(3));
    send_text(&dx, "あいう");
    assert_text(&dx, &input, "あいう", 9);
    send_text(&dx, "え");
    assert_text(&dx, &input, "あいえ", 9);
    dx.set_key_input_string_end_chara_mode(KeyInputEndCharaMode::NotChange);
    send_text(&dx, "お");
    assert_text(&dx, &input, "あいえ", 9);
    // 途中への挿入は、末尾の文字を消す。
    send_key(&dx, VK_HOME);
    send_text(&dx, "お");
    assert_text(&dx, &input, "おあい", 3);

    dx.set_key_input_string("abcd", &input).unwrap();
    assert_text(&dx, &input, "abc", 3);
    assert_invalid(dx.make_key_input(&KeyInputOptions::new(0)), "max_length");
}

#[test]
fn 文字の種類を制限する() {
    let _lock = common::lock();
    let dx = init();
    for (char_type, expected) in [
        (KeyInputCharType::All, "a1.-アｱ漢"),
        (KeyInputCharType::SingleByte, "a1.-ｱ"),
        (KeyInputCharType::DoubleByte, "ア漢"),
        (KeyInputCharType::Number, "1."),
    ] {
        let options = KeyInputOptions {
            char_type,
            ..KeyInputOptions::new(10)
        };
        let input = active(&dx, &options);
        send_text(&dx, "a1.-アｱ漢");
        assert_text(&dx, &input, expected, expected.len());
    }
}

#[test]
fn 入力を終える() {
    let _lock = common::lock();
    let dx = init();
    let options = KeyInputOptions {
        cancel_valid: true,
        ..KeyInputOptions::new(10)
    };
    let input = active(&dx, &options);
    assert_eq!(
        dx.check_key_input(&input).unwrap(),
        KeyInputState::Inputting
    );
    send_text(&dx, "ab\rcd");
    assert_text(&dx, &input, "ab", 2);
    assert_eq!(dx.check_key_input(&input).unwrap(), KeyInputState::Ended);
    assert!(dx.active_key_input().is_none());
    // 終わった後の文字は、入力欄に渡さずに残す。
    assert_eq!(take_input(&dx), chars("cd"));

    // 状態を戻しても、アクティブにはならない。
    dx.re_start_key_input(&input).unwrap();
    assert_eq!(
        dx.check_key_input(&input).unwrap(),
        KeyInputState::Inputting
    );
    assert!(dx.active_key_input().is_none());

    dx.set_active_key_input(Some(&input)).unwrap();
    send_text(&dx, "e\u{1B}");
    assert_text(&dx, &input, "abe", 3);
    assert_eq!(dx.check_key_input(&input).unwrap(), KeyInputState::Canceled);
    assert!(dx.active_key_input().is_none());

    // アクティブにすると、状態も戻す。
    dx.set_active_key_input(Some(&input)).unwrap();
    assert_eq!(
        dx.check_key_input(&input).unwrap(),
        KeyInputState::Inputting
    );

    // 取り消せない入力欄では、Escキーを無視する。
    let input = active(&dx, &KeyInputOptions::new(10));
    send_text(&dx, "\u{1B}a");
    assert_text(&dx, &input, "a", 1);
    assert_eq!(
        dx.check_key_input(&input).unwrap(),
        KeyInputState::Inputting
    );
}

#[test]
fn アクティブな入力欄を替える() {
    let _lock = common::lock();
    let dx = init();
    let first = active(&dx, &KeyInputOptions::new(10));
    send_text(&dx, "abc");
    process(&dx);
    dx.set_key_input_select_area(Some((0, 2)), &first).unwrap();
    send_text(&dx, "d");
    // 同じ入力欄なら、選択範囲も、届いた文字も残す。
    dx.set_active_key_input(Some(&first)).unwrap();
    assert_eq!(dx.key_input_select_area(&first).unwrap(), Some((0, 2)));
    assert_text(&dx, &first, "dc", 1);

    dx.set_key_input_select_area(Some((0, 2)), &first).unwrap();
    send_text(&dx, "e");
    let second = active(&dx, &KeyInputOptions::new(10));
    assert_eq!(dx.key_input_select_area(&first).unwrap(), None);
    assert_text(&dx, &second, "", 0);
    send_text(&dx, "f");
    assert_text(&dx, &second, "f", 1);
    assert_text(&dx, &first, "dc", 1);

    dx.set_key_input_select_area(Some((0, 1)), &second).unwrap();
    send_text(&dx, "g");
    dx.set_active_key_input(None).unwrap();
    assert!(dx.active_key_input().is_none());
    assert_eq!(dx.key_input_select_area(&second).unwrap(), None);
    // アクティブな入力欄をなくすだけなら、届いた文字は捨てない。
    process(&dx);
    assert_eq!(take_input(&dx), chars("g"));
}

#[test]
fn 入力欄を数えて破棄する() {
    let _lock = common::lock();
    let dx = init();
    assert_eq!(dx.handle_num(HandleType::KeyInput), 0);
    let input = active(&dx, &KeyInputOptions::new(10));
    let other = input.clone();
    assert_eq!(dx.handle_num(HandleType::KeyInput), 1);
    drop(input);
    assert_eq!(dx.handle_num(HandleType::KeyInput), 1);
    // 複製は、同じ入力欄を指す。
    send_text(&dx, "a");
    assert_text(&dx, &other, "a", 1);
    drop(other);
    assert_eq!(dx.handle_num(HandleType::KeyInput), 0);
    assert!(dx.active_key_input().is_none());
    process(&dx);
    send_text(&dx, "b");
    assert_eq!(take_input(&dx), chars("b"));
}

#[test]
fn 別のdxの入力欄を使えない() {
    let _lock = common::lock();
    let dx = init();
    let input = dx.make_key_input(&KeyInputOptions::new(10)).unwrap();
    let font = test_font(&dx);
    dx.end().unwrap();

    let dx = init();
    fn check<T: std::fmt::Debug>(result: Result<T, Error>) {
        assert!(
            matches!(result, Err(Error::HandleOwnerMismatch)),
            "{result:?}"
        );
    }
    check(dx.set_active_key_input(Some(&input)));
    check(dx.check_key_input(&input));
    check(dx.re_start_key_input(&input));
    check(dx.set_key_input_select_area(None, &input));
    check(dx.key_input_select_area(&input));
    check(dx.set_key_input_draw_start_pos(0, &input));
    check(dx.key_input_draw_start_pos(&input));
    check(dx.set_key_input_cursor_position(0, &input));
    check(dx.key_input_cursor_position(&input));
    check(dx.set_key_input_draw_area(None, &input));
    check(dx.set_key_input_string("", &input));
    check(dx.set_key_input_number(0, &input));
    check(dx.set_key_input_number_to_float(0.0, &input));
    check(dx.key_input_string(&input));
    check(dx.key_input_number(&input));
    check(dx.key_input_number_to_float(&input));
    check(dx.draw_key_input_string(0, 0, &input, true));
    check(dx.draw_key_input_extend_string(0, 0, (1.0, 1.0), &input, true));
    check(dx.set_key_input_string_font(Some(&font)));
    assert!(dx.active_key_input().is_none());
}

#[test]
fn 位置を設定する() {
    let _lock = common::lock();
    let dx = init();
    let input = dx.make_key_input(&KeyInputOptions::new(10)).unwrap();
    dx.set_key_input_string("aあb", &input).unwrap();
    assert_eq!(dx.key_input_cursor_position(&input).unwrap(), 5);
    assert_eq!(dx.key_input_select_area(&input).unwrap(), None);
    assert_eq!(dx.key_input_draw_start_pos(&input).unwrap(), 0);

    dx.set_key_input_cursor_position(1, &input).unwrap();
    dx.set_key_input_draw_start_pos(4, &input).unwrap();
    dx.set_key_input_select_area(Some((5, 0)), &input).unwrap();
    assert_eq!(dx.key_input_cursor_position(&input).unwrap(), 1);
    assert_eq!(dx.key_input_draw_start_pos(&input).unwrap(), 4);
    assert_eq!(dx.key_input_select_area(&input).unwrap(), Some((5, 0)));

    for position in [2, 6] {
        assert_invalid(
            dx.set_key_input_cursor_position(position, &input),
            "position",
        );
        assert_invalid(
            dx.set_key_input_draw_start_pos(position, &input),
            "position",
        );
        for select in [(0, position), (position, 0)] {
            assert_invalid(dx.set_key_input_select_area(Some(select), &input), "select");
        }
    }
    // 失敗したら、何も変えない。
    assert_eq!(dx.key_input_cursor_position(&input).unwrap(), 1);
    assert_eq!(dx.key_input_select_area(&input).unwrap(), Some((5, 0)));

    // 範囲が空なら、選択範囲はない。
    dx.set_key_input_select_area(Some((1, 1)), &input).unwrap();
    assert_eq!(dx.key_input_select_area(&input).unwrap(), None);
    dx.set_key_input_select_area(Some((0, 1)), &input).unwrap();
    dx.set_key_input_select_area(None, &input).unwrap();
    assert_eq!(dx.key_input_select_area(&input).unwrap(), None);

    // 文字列を替えると、選択範囲をなくし、カーソルを末尾に置く。描き始める位置は、範囲に収める。
    dx.set_key_input_select_area(Some((0, 1)), &input).unwrap();
    dx.set_key_input_string("い", &input).unwrap();
    assert_eq!(dx.key_input_select_area(&input).unwrap(), None);
    assert_eq!(dx.key_input_cursor_position(&input).unwrap(), 3);
    assert_eq!(dx.key_input_draw_start_pos(&input).unwrap(), 3);
}

#[test]
fn 数値を入力する() {
    let _lock = common::lock();
    let dx = init();
    let options = KeyInputOptions {
        char_type: KeyInputCharType::Number,
        ..KeyInputOptions::new(12)
    };
    let input = active(&dx, &options);
    let numbers = |dx: &Dx| {
        (
            dx.key_input_number(&input).unwrap(),
            dx.key_input_number_to_float(&input).unwrap(),
        )
    };
    assert_eq!(numbers(&dx), (None, None));
    send_text(&dx, "-");
    process(&dx);
    assert_eq!(numbers(&dx), (None, None));
    send_text(&dx, "12-.75.");
    assert_text(&dx, &input, "-12.75", 6);
    assert_eq!(numbers(&dx), (Some(-12), Some(-12.75)));

    dx.set_key_input_number(i32::MIN, &input).unwrap();
    assert_text(&dx, &input, "-2147483648", 11);
    assert_eq!(numbers(&dx), (Some(i32::MIN), Some(-2_147_483_648.0)));
    dx.set_key_input_string("2147483648", &input).unwrap();
    assert_eq!(numbers(&dx), (None, Some(2_147_483_648.0)));
    // `i32`でも、`f32`の精度を超える桁を失わない。
    dx.set_key_input_string("16777217.9", &input).unwrap();
    assert_eq!(numbers(&dx).0, Some(16_777_217));

    // 原典の`%f`と同じく、小数点の後は6桁になる。
    dx.set_key_input_number_to_float(1.5, &input).unwrap();
    assert_text(&dx, &input, "1.500000", 8);
    dx.set_key_input_number_to_float(-0.0625, &input).unwrap();
    assert_text(&dx, &input, "-0.062500", 9);
    dx.set_key_input_number_to_float(123_456.0, &input).unwrap();
    assert_text(&dx, &input, "123456.00000", 12);
    for number in [f32::NAN, f32::INFINITY] {
        assert_invalid(dx.set_key_input_number_to_float(number, &input), "number");
    }
    // `f32`に収まらない。
    dx.set_key_input_string(&"9".repeat(10), &input).unwrap();
    assert_eq!(numbers(&dx), (None, Some(1e10)));
    let long = dx.make_key_input(&KeyInputOptions::new(50)).unwrap();
    dx.set_key_input_string(&"9".repeat(40), &long).unwrap();
    assert_eq!(dx.key_input_number_to_float(&long).unwrap(), None);
    // 数値でない文字列を設定することもできる。
    dx.set_key_input_string("1a", &input).unwrap();
    assert_eq!(numbers(&dx), (None, None));
}

#[test]
fn 呼び出しですぐに文字を渡す() {
    let _lock = common::lock();
    let dx = init();
    let input = active(&dx, &KeyInputOptions::new(10));
    dx.stock_input_char('a').unwrap();
    assert_eq!(dx.key_input_string(&input).unwrap(), "");
    dx.process_act_key_input().unwrap();
    assert_eq!(dx.key_input_string(&input).unwrap(), "a");
    dx.set_active_key_input(None).unwrap();
    dx.stock_input_char('b').unwrap();
    dx.process_act_key_input().unwrap();
    assert_eq!(dx.input_char(true), Some('b'.into()));
}

#[test]
fn 入力欄とカーソルを描く() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    let input = active(&dx, &KeyInputOptions::new(20));
    dx.set_key_input_string("aあb", &input).unwrap();
    dx.set_key_input_cursor_position(4, &input).unwrap();
    let draw = |dx: &Dx| {
        drawn(dx, || {
            dx.draw_key_input_string(30, 40, &input, true).unwrap();
        })
    };
    let expected = drawn(&dx, || {
        cell(&dx, (60, 40), 2, WHITE);
        letters(&dx, &font, (30, 40), "aあb", WHITE);
    });
    assert_same(&draw(&dx), &expected);

    // 選択範囲は、始めた位置とカーソル側の位置の、どちらが前でもよい。
    let expected = drawn(&dx, || {
        cell(&dx, (60, 40), 2, WHITE);
        letters(&dx, &font, (30, 40), "a", WHITE);
        cell(&dx, (40, 40), 20, WHITE);
        cell(&dx, (60, 40), 10, WHITE);
        letters(&dx, &font, (40, 40), "あb", BLACK);
    });
    for select in [(1, 5), (5, 1)] {
        dx.set_key_input_select_area(Some(select), &input).unwrap();
        assert_same(&draw(&dx), &expected);
    }

    // アクティブでなければ、カーソルを描かない。
    dx.set_active_key_input(None).unwrap();
    let expected = drawn(&dx, || {
        letters(&dx, &font, (30, 40), "aあb", WHITE);
    });
    assert_same(&draw(&dx), &expected);
}

#[test]
fn 入力欄の色を変える() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    let input = active(&dx, &KeyInputOptions::new(20));
    dx.set_key_input_string("ab", &input).unwrap();
    dx.set_key_input_select_area(Some((1, 2)), &input).unwrap();
    let (normal, cursor, select, back) = (
        [10, 200, 30, 255],
        [250, 100, 20, 255],
        [90, 10, 70, 255],
        [0, 60, 250, 255],
    );
    let colors = KeyInputStringColor {
        normal_str: color(normal).into(),
        normal_cursor: color(cursor),
        select_str: color(select).into(),
        select_str_back: color(back),
        ..Default::default()
    };
    dx.set_key_input_string_color(&colors);
    assert_eq!(dx.key_input_string_color(), colors);
    let actual = drawn(&dx, || {
        dx.draw_key_input_string(10, 10, &input, true).unwrap();
    });
    let expected = drawn(&dx, || {
        cell(&dx, (30, 10), 2, cursor);
        letters(&dx, &font, (10, 10), "a", normal);
        cell(&dx, (20, 10), 10, back);
        letters(&dx, &font, (20, 10), "b", select);
    });
    assert_same(&actual, &expected);
}

#[test]
fn 縁のあるフォントで入力欄を描く() {
    let _lock = common::lock();
    let dx = init();
    let font = dx
        .create_font_to_handle(&FontOptions {
            name: Some("MS Gothic".into()),
            size: 20,
            thickness: 4,
            edge_size: 1,
            ..Default::default()
        })
        .unwrap();
    dx.set_key_input_string_font(Some(&font)).unwrap();
    let input = active(&dx, &KeyInputOptions::new(20));
    dx.set_key_input_string("ab", &input).unwrap();
    dx.set_key_input_select_area(Some((1, 2)), &input).unwrap();
    let actual = drawn(&dx, || {
        dx.draw_key_input_string(10, 10, &input, true).unwrap();
    });
    // 1文字の幅は、縁を含めて12。既定の縁の色は、選択範囲の外が黒、中が灰色。
    let expected = drawn(&dx, || {
        cell(&dx, (34, 10), 2, WHITE);
        let normal = StringColor::from((color(WHITE), color(BLACK)));
        dx.draw_string_to_handle(10, 10, "a", normal, &font)
            .unwrap();
        cell(&dx, (22, 10), 12, WHITE);
        let select = StringColor::from((color(BLACK), color([128, 128, 128, 255])));
        dx.draw_string_to_handle(22, 10, "b", select, &font)
            .unwrap();
    });
    assert_same(&actual, &expected);
}

#[test]
fn 描く範囲で折り返す() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    let input = active(&dx, &KeyInputOptions::new(20));
    dx.set_key_input_string("abcdef", &input).unwrap();
    // 幅45の範囲に入るのは4文字。行の間隔は、20+20/10*3で26。
    let area = Rect::new(30, 20, 75, 200);
    let expected = drawn(&dx, || {
        cell(&dx, (50, 46), 2, WHITE);
        letters(&dx, &font, (30, 20), "abcd", WHITE);
        letters(&dx, &font, (30, 46), "ef", WHITE);
    });
    dx.set_key_input_draw_area(Some(area), &input).unwrap();
    let actual = drawn(&dx, || {
        // 範囲の左上より外なら、範囲の端から描く。
        dx.draw_key_input_string(0, 0, &input, true).unwrap();
    });
    assert_same(&actual, &expected);
    // 利用者の描く範囲は、変えない。
    assert_eq!(dx.draw_area(), Rect::new(0, 0, 320, 240));

    dx.set_key_input_draw_area(None, &input).unwrap();
    clear(&dx, BACKGROUND);
    dx.set_draw_area(area);
    dx.draw_key_input_string(0, 0, &input, true).unwrap();
    dx.set_draw_area_full();
    assert_same(&screen(&dx), &expected);

    // 描く範囲が空なら、何も描かない。
    dx.set_key_input_draw_area(Some(Rect::new(400, 0, 500, 100)), &input)
        .unwrap();
    let actual = drawn(&dx, || {
        dx.draw_key_input_string(0, 0, &input, true).unwrap();
    });
    assert_background(&actual);
}

#[test]
fn カーソルが見えるようにずらして描く() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    let input = active(&dx, &KeyInputOptions::new(20));
    dx.set_key_input_string("abcdef", &input).unwrap();
    // 1行だけの範囲。「abcdef」のうち、カーソルまでが40画素に入る「cdef」から描く。
    dx.set_key_input_draw_area(Some(Rect::new(30, 20, 72, 42)), &input)
        .unwrap();
    let draw = || dx.draw_key_input_string(30, 20, &input, true).unwrap();
    let actual = drawn(&dx, draw);
    let expected = drawn(&dx, || {
        cell(&dx, (70, 20), 2, WHITE);
        letters(&dx, &font, (30, 20), "cdef", WHITE);
    });
    assert_same(&actual, &expected);
    assert_eq!(dx.key_input_draw_start_pos(&input).unwrap(), 2);

    // カーソルが見えている間は、描き始める位置を変えない。
    dx.set_key_input_cursor_position(3, &input).unwrap();
    let actual = drawn(&dx, draw);
    let expected = drawn(&dx, || {
        cell(&dx, (40, 20), 2, WHITE);
        letters(&dx, &font, (30, 20), "cdef", WHITE);
    });
    assert_same(&actual, &expected);

    // 選択範囲も、文字列の中の位置に合わせて描く。前にはみ出した部分は描かない。
    for (select, cells) in [((3, 5), (40, 20)), ((0, 3), (30, 10))] {
        dx.set_key_input_select_area(Some(select), &input).unwrap();
        dx.set_key_input_cursor_position(6, &input).unwrap();
        let actual = drawn(&dx, draw);
        let colors = KeyInputStringColor::default();
        let expected = drawn(&dx, || {
            cell(&dx, (70, 20), 2, WHITE);
            letters(&dx, &font, (30, 20), "cdef", WHITE);
            let rect = Rect::new(cells.0, 20, cells.0 + cells.1, 40);
            dx.draw_box(rect, colors.select_str_back, ShapeStyle::Fill)
                .unwrap();
            for (index, ch) in "cdef".chars().enumerate() {
                let x = 30 + 10 * index as i32;
                if (cells.0..cells.0 + cells.1).contains(&x) {
                    dx.draw_string_to_handle(x, 20, ch, colors.select_str, &font)
                        .unwrap();
                }
            }
        });
        assert_same(&actual, &expected);
    }
    dx.set_key_input_select_area(None, &input).unwrap();

    dx.set_key_input_cursor_position(1, &input).unwrap();
    drawn(&dx, draw);
    assert_eq!(dx.key_input_draw_start_pos(&input).unwrap(), 1);
    // カーソルまでが範囲の幅にちょうど収まるときは、右端に寄せる。
    dx.set_key_input_cursor_position(6, &input).unwrap();
    dx.set_key_input_draw_area(Some(Rect::new(30, 20, 70, 42)), &input)
        .unwrap();
    let actual = drawn(&dx, draw);
    let expected = drawn(&dx, || {
        cell(&dx, (68, 20), 2, WHITE);
        letters(&dx, &font, (30, 20), "cdef", WHITE);
    });
    assert_same(&actual, &expected);
    // 次の行があれば、その左端に置く。
    dx.set_key_input_string("abcd", &input).unwrap();
    dx.set_key_input_draw_area(Some(Rect::new(30, 20, 70, 90)), &input)
        .unwrap();
    let actual = drawn(&dx, draw);
    let expected = drawn(&dx, || {
        cell(&dx, (30, 46), 2, WHITE);
        letters(&dx, &font, (30, 20), "abcd", WHITE);
    });
    assert_same(&actual, &expected);
    // すべてが入る範囲なら、先頭から描く。
    dx.set_key_input_draw_area(None, &input).unwrap();
    drawn(&dx, draw);
    assert_eq!(dx.key_input_draw_start_pos(&input).unwrap(), 0);
}

#[test]
fn 入力欄を拡大する() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    let input = active(&dx, &KeyInputOptions::new(20));
    dx.set_key_input_string("ab\nc", &input).unwrap();
    let actual = drawn(&dx, || {
        dx.draw_key_input_extend_string(10, 20, (2.0, 1.5), &input, true)
            .unwrap();
    });
    // 文字の高さは30なので、行の間隔は30+30/10*3で39。
    let expected = drawn(&dx, || {
        let fill = ShapeStyle::Fill;
        dx.draw_box(Rect::new(30, 59, 32, 89), color(WHITE), fill)
            .unwrap();
        for (x, y, text) in [(10, 20, "a"), (30, 20, "b"), (10, 59, "c")] {
            dx.draw_extend_string_to_handle(x, y, (2.0, 1.5), text, color(WHITE), &font)
                .unwrap();
        }
    });
    assert_same(&actual, &expected);

    for ex_rate in [
        (0.0, 1.0),
        (1.0, 0.0),
        (-1.0, 1.0),
        (0.04, 1.0),
        (1.0, 0.04),
        (f64::NAN, 1.0),
        (1.0, f64::INFINITY),
        // 有限でも、大きすぎると位置を計算できない。
        (1e300, 1.0),
        (1.0, 1e300),
        (f64::from(i32::MAX) / 20.0 + 1.0, 1.0),
    ] {
        assert_invalid(
            dx.draw_key_input_extend_string(0, 0, ex_rate, &input, true),
            "ex_rate",
        );
        assert_invalid(
            dx.draw_ime_input_extend_string(0, 0, ex_rate, 5, true),
            "ex_rate",
        );
    }
}

#[test]
fn カーソルが点滅する() {
    let _lock = common::lock();
    let (dx, _) = init_draw();
    let input = active(&dx, &KeyInputOptions::new(20));
    let has_cursor = |dx: &Dx| {
        let image = drawn(dx, || {
            dx.draw_key_input_string(30, 40, &input, true).unwrap();
        });
        match image.pixel(30, 40) {
            WHITE => true,
            BACKGROUND => false,
            pixel => panic!("{pixel:?}"),
        }
    };
    let wait = |expected: bool| {
        let limit = Instant::now() + Duration::from_secs(10);
        while has_cursor(&dx) != expected {
            assert!(Instant::now() < limit, "{expected}にならない");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    dx.set_key_input_cursor_brink_flag(true);
    dx.set_key_input_cursor_brink_time(Duration::from_millis(100));
    wait(false);
    wait(true);
    wait(false);
    // 間隔が長ければ、始めの間は表示する。
    dx.set_key_input_cursor_brink_time(Duration::from_secs(3600));
    assert!(has_cursor(&dx));

    // 点滅しない設定なら、常に表示する。
    dx.set_key_input_cursor_brink_time(Duration::from_secs(30));
    testing::set_cursor_brink_elapsed(&dx, Duration::from_secs(45));
    assert!(!has_cursor(&dx));
    dx.set_key_input_cursor_brink_flag(false);
    assert!(has_cursor(&dx));
}

#[test]
fn 操作するとカーソルを表示した状態からやり直す() {
    let _lock = common::lock();
    let (dx, _) = init_draw();
    let input = active(&dx, &KeyInputOptions::new(20));
    dx.set_key_input_cursor_brink_flag(true);
    dx.set_key_input_cursor_brink_time(Duration::from_secs(30));
    let operations: [(&str, &dyn Fn()); 7] = [
        ("点滅の設定", &|| {
            dx.set_key_input_cursor_brink_flag(true)
        }),
        ("間隔の設定", &|| {
            dx.set_key_input_cursor_brink_time(Duration::from_secs(30));
        }),
        ("文字の入力", &|| {
            send_text(&dx, " ");
            process(&dx);
        }),
        ("キー", &|| {
            send_key(&dx, VK_LEFT);
            process(&dx);
        }),
        ("文字列の設定", &|| {
            dx.set_key_input_string("", &input).unwrap();
        }),
        ("アクティブ化", &|| {
            dx.set_active_key_input(Some(&input)).unwrap();
        }),
        ("IME", &|| {
            send(&dx, WM_IME_ENDCOMPOSITION, 0);
        }),
    ];
    // 文字は空白だけなので、描かれるのはカーソルだけである。
    let shows_cursor = || {
        let image = drawn(&dx, || {
            dx.draw_key_input_string(30, 40, &input, true).unwrap();
        });
        image.pixels.contains(&WHITE)
    };
    for (name, operate) in operations {
        testing::set_cursor_brink_elapsed(&dx, Duration::from_secs(45));
        assert!(!shows_cursor(), "{name}");
        process(&dx);
        assert!(!shows_cursor(), "{name}");
        operate();
        assert!(shows_cursor(), "{name}");
    }

    // 入力中の文字列のカーソルも点滅する。
    testing::set_ime_composition(
        &dx,
        &ImeComposition {
            text: "\u{3000}",
            cursor: 0,
            ..Default::default()
        },
    );
    for (elapsed, expected) in [(45, false), (0, true)] {
        testing::set_cursor_brink_elapsed(&dx, Duration::from_secs(elapsed));
        let image = drawn(&dx, || {
            dx.draw_ime_input_string(30, 40, 5, true).unwrap();
        });
        assert_eq!(image.pixels.contains(&CYAN), expected);
    }
}

#[test]
fn 入力中の文字列を描く() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    let (target, converted) = (ATTR_TARGET_CONVERTED as u8, ATTR_CONVERTED as u8);
    // 「今日」「は」の2文節で、1つ目を変換している。
    let composition = ImeComposition {
        text: "今日は",
        cursor: 0,
        clauses: &[0, 2, 3],
        attributes: &[target, target, converted],
        candidates: None,
    };
    testing::set_ime_composition(&dx, &composition);
    let data = dx.ime_input_data().unwrap();
    assert_eq!(data.input_string, "今日は");
    assert_eq!(data.cursor_position, 0);
    assert_eq!(data.clauses, [0..6, 6..9]);
    assert_eq!(data.select_clause, Some(0));
    assert_eq!(data.candidates, Vec::<String>::new());
    assert_eq!(data.select_candidate, None);
    assert!(data.convert);
    // 文節の途中にあるカーソルは、文節を選んでいないとみなす。
    testing::set_ime_composition(
        &dx,
        &ImeComposition {
            cursor: 1,
            ..composition.clone()
        },
    );
    assert_eq!(dx.ime_input_data().unwrap().select_clause, None);
    testing::set_ime_composition(
        &dx,
        &ImeComposition {
            cursor: 2,
            ..composition.clone()
        },
    );
    assert_eq!(dx.ime_input_data().unwrap().select_clause, Some(1));
    testing::set_ime_composition(&dx, &composition);

    let expected = drawn(&dx, || {
        cell(&dx, (30, 40), 40, RED);
        cell(&dx, (70, 40), 20, YELLOW);
        letters(&dx, &font, (30, 40), "今日は", BLACK);
        cell(&dx, (30, 40), 2, CYAN);
        // 下線は、文字の下に2画素を空けて引く。変換の対象は、太さが2倍になる。
        let fill = ShapeStyle::Fill;
        dx.draw_box(Rect::new(30, 62, 70, 66), color(WHITE), fill)
            .unwrap();
        dx.draw_box(Rect::new(70, 62, 90, 64), color(WHITE), fill)
            .unwrap();
    });
    let actual = drawn(&dx, || {
        dx.draw_ime_input_string(30, 40, 5, true).unwrap();
    });
    assert_same(&actual, &expected);

    // 描く範囲の左上より外なら、範囲の端から描く。
    let [actual, expected] = [(-5, -5), (0, 0)]
        .map(|(x, y)| drawn(&dx, || dx.draw_ime_input_string(x, y, 5, true).unwrap()));
    assert_same(&actual, &expected);

    // 入力欄では、カーソルの位置に重ねて描く。カーソルは、入力欄の範囲で折り返した位置にある。
    let input = active(&dx, &KeyInputOptions::new(20));
    dx.set_key_input_string("ab", &input).unwrap();
    dx.set_key_input_draw_area(Some(Rect::new(10, 40, 40, 90)), &input)
        .unwrap();
    testing::set_ime_composition(&dx, &composition);
    let expected = drawn(&dx, || {
        cell(&dx, (30, 40), 2, WHITE);
        letters(&dx, &font, (10, 40), "ab", WHITE);
        dx.draw_ime_input_string(30, 40, 5, true).unwrap();
    });
    let actual = drawn(&dx, || {
        dx.draw_key_input_string(10, 40, &input, true).unwrap();
    });
    assert_same(&actual, &expected);

    testing::set_ime_composition(&dx, &ImeComposition::default());
    assert_eq!(dx.ime_input_data(), None);
    let actual = drawn(&dx, || {
        dx.draw_ime_input_string(30, 40, 5, true).unwrap();
    });
    assert_background(&actual);
}

#[test]
fn 入力中の文字列を拡大する() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    testing::set_ime_composition(
        &dx,
        &ImeComposition {
            text: "あ",
            cursor: 1,
            clauses: &[0, 1],
            attributes: &[ATTR_INPUT as u8],
            candidates: Some((&["亜"], 0)),
        },
    );
    let actual = drawn(&dx, || {
        dx.draw_ime_input_extend_string(30, 40, (2.0, 1.5), 5, false)
            .unwrap();
    });
    let expected = drawn(&dx, || {
        let fill = ShapeStyle::Fill;
        dx.draw_box(Rect::new(30, 40, 70, 70), color(YELLOW), fill)
            .unwrap();
        dx.draw_extend_string_to_handle(30, 40, (2.0, 1.5), "あ", color(BLACK), &font)
            .unwrap();
        dx.draw_box(Rect::new(70, 40, 72, 70), color(CYAN), fill)
            .unwrap();
        // 高さが30なので、下線の太さも、文字との間も3になる。
        dx.draw_box(Rect::new(30, 73, 70, 76), color(WHITE), fill)
            .unwrap();
    });
    assert_same(&actual, &expected);
}

#[test]
fn 変換候補を描く() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    testing::set_ime_composition(
        &dx,
        &ImeComposition {
            text: "あ",
            cursor: 0,
            candidates: Some((&["亜", "阿", "吾a", "唖"], 2)),
            ..Default::default()
        },
    );
    let data = dx.ime_input_data().unwrap();
    assert_eq!(data.candidates, ["亜", "阿", "吾a", "唖"]);
    assert_eq!(data.select_candidate, Some(2));
    assert!(!data.convert);

    let window = |select_back: Option<Rgba>| {
        drawn(&dx, || {
            dx.draw_ime_input_string(30, 40, 2, false).unwrap();
            // 文字の下に、高さの半分の隙間を空ける。余白は6で、幅は「1:吾a」の50。高さは2つの候補と番号の3行。
            let rect = Rect::new(30, 70, 92, 142);
            dx.draw_box(rect, color(BLACK), ShapeStyle::Fill).unwrap();
            dx.draw_box(rect, color(YELLOW), ShapeStyle::Line(1))
                .unwrap();
            if let Some(back) = select_back {
                cell(&dx, (31, 76), 60, back);
            }
            letters(&dx, &font, (36, 76), "1:吾a", RED);
            letters(&dx, &font, (36, 96), "2:唖", WHITE);
            letters(&dx, &font, (56, 116), "3/4", WHITE);
        })
    };
    let expected = window(None);
    let draw = || dx.draw_ime_input_string(30, 40, 2, true).unwrap();
    assert_same(&drawn(&dx, draw), &expected);

    let back = [20, 40, 60, 255];
    dx.set_key_input_string_color(&KeyInputStringColor {
        ime_conv_win_select_str_back: Some(color(back)),
        ..Default::default()
    });
    let expected = window(Some(back));
    assert_same(&drawn(&dx, draw), &expected);

    // 下に入らなければ、折り返した文字列の1行目の上に描く。
    dx.set_key_input_string_color(&KeyInputStringColor::default());
    testing::set_ime_composition(
        &dx,
        &ImeComposition {
            text: "あい",
            cursor: 1,
            candidates: Some((&["亜"], 0)),
            ..Default::default()
        },
    );
    let expected = drawn(&dx, || {
        dx.draw_ime_input_string(290, 180, 5, false).unwrap();
        // 2つ目の文字は2行目の左端にある。高さは2行と余白で52、1行目との隙間は10。
        let rect = Rect::new(0, 118, 52, 170);
        dx.draw_box(rect, color(BLACK), ShapeStyle::Fill).unwrap();
        dx.draw_box(rect, color(YELLOW), ShapeStyle::Line(1))
            .unwrap();
        letters(&dx, &font, (6, 124), "1:亜", RED);
        letters(&dx, &font, (16, 144), "1/1", WHITE);
    });
    let actual = drawn(&dx, || {
        dx.draw_ime_input_string(290, 180, 5, true).unwrap();
    });
    assert_same(&actual, &expected);

    // 入力欄では、5つずつ描く。
    dx.set_key_input_string_color(&KeyInputStringColor::default());
    let input = active(&dx, &KeyInputOptions::new(10));
    let candidates = ["1", "2", "3", "4", "5", "6"];
    for (selected, page) in [(4, &candidates[..5]), (5, &candidates[5..])] {
        testing::set_ime_composition(
            &dx,
            &ImeComposition {
                text: "あ",
                cursor: 0,
                candidates: Some((&candidates, selected)),
                ..Default::default()
            },
        );
        let expected = drawn(&dx, || {
            dx.draw_key_input_string(30, 40, &input, false).unwrap();
            let bottom = 70 + 12 + 20 * (page.len() as i32 + 1);
            let rect = Rect::new(30, 70, 72, bottom);
            dx.draw_box(rect, color(BLACK), ShapeStyle::Fill).unwrap();
            dx.draw_box(rect, color(YELLOW), ShapeStyle::Line(1))
                .unwrap();
            for (index, text) in page.iter().enumerate() {
                let y = 76 + 20 * index as i32;
                let is_selected = *text == candidates[selected];
                let body = if is_selected { RED } else { WHITE };
                letters(&dx, &font, (36, y), &format!("{}:{text}", index + 1), body);
            }
            let number = format!("{}/6", selected + 1);
            letters(&dx, &font, (36, bottom - 26), &number, WHITE);
        });
        let actual = drawn(&dx, || {
            dx.draw_key_input_string(30, 40, &input, true).unwrap();
        });
        assert_same(&actual, &expected);
    }
}

#[test]
fn 入力中の文字列の縁の色を選ぶ() {
    let _lock = common::lock();
    let dx = init();
    let font = dx
        .create_font_to_handle(&FontOptions {
            name: Some("MS Gothic".into()),
            size: 20,
            thickness: 4,
            edge_size: 1,
            ..Default::default()
        })
        .unwrap();
    dx.set_key_input_string_font(Some(&font)).unwrap();
    testing::set_ime_composition(
        &dx,
        &ImeComposition {
            text: "ab",
            cursor: 2,
            attributes: &[ATTR_INPUT as u8, ATTR_TARGET_CONVERTED as u8],
            ..Default::default()
        },
    );
    let (green, blue) = ([0, 255, 0, 255], [0, 0, 255, 255]);
    // 既定では、縁を背景と同じ色にする。
    for (edges, expected) in [
        ((None, None), (YELLOW, RED)),
        ((Some(green), Some(blue)), (green, blue)),
    ] {
        dx.set_key_input_string_color(&KeyInputStringColor {
            ime_str_edge: edges.0.map(color),
            ime_select_str_edge: edges.1.map(color),
            ..Default::default()
        });
        let actual = drawn(&dx, || {
            dx.draw_ime_input_string(30, 40, 5, true).unwrap();
        });
        let expected = drawn(&dx, || {
            cell(&dx, (30, 40), 12, YELLOW);
            cell(&dx, (42, 40), 12, RED);
            for (x, text, edge) in [(30, "a", expected.0), (42, "b", expected.1)] {
                let color = StringColor::from((color(BLACK), color(edge)));
                dx.draw_string_to_handle(x, 40, text, color, &font).unwrap();
            }
            cell(&dx, (54, 40), 2, CYAN);
        });
        assert_same(&actual, &expected);
    }
}

#[test]
fn 入力モードの名前を描く() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    // IMEを使っていなければ、モードはない。
    assert_eq!(dx.ime_input_mode_str(), None);
    let actual = drawn(&dx, || dx.draw_key_input_mode_string(30, 40).unwrap());
    assert_background(&actual);

    let body = [255, 255, 20, 255];
    // 幅は120。右下をはみ出すと、右端と、下端から2画素上に寄せる。
    for (position, expected) in [((30, 40), (30, 40)), ((320, 240), (200, 218))] {
        let actual = drawn(&dx, || {
            testing::draw_ime_mode(&dx, position.0, position.1, ImeInputMode::Hiragana).unwrap();
        });
        let expected = drawn(&dx, || {
            letters(&dx, &font, expected, "全角ひらがな", body);
        });
        assert_same(&actual, &expected);
    }
}

/// ウィンドウに、入力コンテキストが関連付けられているか。
fn has_ime_context(dx: &Dx) -> bool {
    // SAFETY: このスレッドのウィンドウである。得た値は、すぐに返す。
    unsafe {
        let context = ImmGetContext(hwnd(dx));
        if context.is_invalid() {
            return false;
        }
        assert!(ImmReleaseContext(hwnd(dx), context).as_bool());
    }
    true
}

#[test]
fn 必要な間だけimeを使えるようにする() {
    let _lock = common::lock();
    let dx = init();
    assert!(!dx.use_ime_flag());
    assert!(!has_ime_context(&dx));
    dx.set_use_ime_flag(true);
    assert!(dx.use_ime_flag());
    assert!(has_ime_context(&dx));
    dx.set_use_ime_flag(false);
    assert!(!dx.use_ime_flag());
    assert!(!has_ime_context(&dx));

    for (char_type, uses_ime) in [
        (KeyInputCharType::All, true),
        (KeyInputCharType::SingleByte, false),
        (KeyInputCharType::DoubleByte, true),
        (KeyInputCharType::Number, false),
    ] {
        let options = KeyInputOptions {
            char_type,
            ..KeyInputOptions::new(10)
        };
        let input = active(&dx, &options);
        assert_eq!(has_ime_context(&dx), uses_ime, "{char_type:?}");
        // 利用者の設定は変えない。
        assert!(!dx.use_ime_flag());
        if uses_ime {
            // 入力が終わっても、入力欄を破棄しても、使えなくする。
            send_text(&dx, "\r");
            process(&dx);
            assert!(!has_ime_context(&dx));
            dx.set_active_key_input(Some(&input)).unwrap();
            assert!(has_ime_context(&dx));
            drop(input);
            process(&dx);
            assert!(!has_ime_context(&dx));
        }
    }

    // 利用者が使う設定にしていれば、入力欄によらない。
    dx.set_use_ime_flag(true);
    let _input = active(&dx, &KeyInputOptions::new(10));
    dx.set_active_key_input(None).unwrap();
    assert!(has_ime_context(&dx));
}

#[test]
fn imeのメッセージを受け取る() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_ime_flag(true);
    let input = active(&dx, &KeyInputOptions::new(10));

    // 入力中のキーは、IMEが使う。
    dx.set_key_input_string("xy", &input).unwrap();
    assert_eq!(send(&dx, WM_IME_STARTCOMPOSITION, 0), 0);
    send_text(&dx, "a");
    send_key(&dx, VK_LEFT);
    assert_text(&dx, &input, "xy", 2);
    dx.set_key_input_string("", &input).unwrap();
    assert_eq!(dx.input_char(true), None);
    // 入力中の文字列がなければ、何も変わらない。
    assert_eq!(send(&dx, WM_IME_COMPOSITION, 0), 0);
    assert_eq!(dx.ime_input_data(), None);
    dx.set_ime_input_string("あ");
    assert_eq!(send(&dx, WM_IME_ENDCOMPOSITION, 0), 0);
    send_text(&dx, " ");
    assert_text(&dx, &input, " ", 1);

    testing::set_ime_composition(
        &dx,
        &ImeComposition {
            text: "か",
            ..Default::default()
        },
    );
    assert!(dx.ime_input_data().is_some());
    // 新しく始まると、前の文字列を捨てる。
    send(&dx, WM_IME_STARTCOMPOSITION, 0);
    assert_eq!(dx.ime_input_data(), None);
    // 終わると、入力中の文字列を捨てる。
    let composition = ImeComposition {
        text: "か",
        candidates: Some((&["蚊", "科"], 1)),
        ..Default::default()
    };
    testing::set_ime_composition(&dx, &composition);
    send(&dx, WM_IME_ENDCOMPOSITION, 0);
    assert_eq!(dx.ime_input_data(), None);
    // 候補を閉じると、文字列は残る。
    testing::set_ime_composition(&dx, &composition);
    assert_eq!(dx.ime_input_data().unwrap().select_candidate, Some(1));
    send(&dx, WM_IME_NOTIFY, IMN_CLOSECANDIDATE as usize);
    let data = dx.ime_input_data().unwrap();
    assert_eq!(data.input_string, "か");
    assert_eq!(data.candidates, Vec::<String>::new());
    assert_eq!(data.select_candidate, None);
    send(&dx, WM_IME_ENDCOMPOSITION, 0);
    send(&dx, WM_IME_SETCONTEXT, 1);

    // アクティブになった後に開き直しても、入力欄は変わらない。
    send(&dx, WM_ACTIVATE, 0);
    send(&dx, WM_ACTIVATE, 1);
    assert_text(&dx, &input, " ", 1);

    // 使えなくすると、入力中の文字列を捨てる。
    testing::set_ime_composition(
        &dx,
        &ImeComposition {
            text: "か",
            ..Default::default()
        },
    );
    dx.set_use_ime_flag(false);
    assert!(dx.ime_input_data().is_some());
    dx.set_active_key_input(None).unwrap();
    assert_eq!(dx.ime_input_data(), None);
}

#[test]
fn imeで確定した文字列を入力する() {
    let _lock = common::lock();
    let dx = init();
    let input = active(&dx, &KeyInputOptions::new(10));
    let first = ImeComposition {
        text: "きょう",
        cursor: 3,
        candidates: Some((&["今日", "京"], 0)),
        ..Default::default()
    };
    testing::set_ime_composition(&dx, &first);
    // 途中までを確定すると、残りの変換が続く。
    let rest = ImeComposition {
        text: "は",
        cursor: 1,
        ..Default::default()
    };
    testing::receive_ime_composition(&dx, Some("今日😀"), &rest);
    let data = dx.ime_input_data().unwrap();
    assert_eq!(data.input_string, "は");
    assert_eq!(data.cursor_position, 3);
    assert_eq!(data.candidates, Vec::<String>::new());
    assert_text(&dx, &input, "今日😀", 10);

    // 確定した文字列がなければ、入力中の文字列だけが変わり、候補は残る。
    testing::set_ime_composition(&dx, &first);
    testing::receive_ime_composition(&dx, None, &rest);
    let data = dx.ime_input_data().unwrap();
    assert_eq!(data.input_string, "は");
    assert_eq!(data.candidates, ["今日", "京"]);
    assert_text(&dx, &input, "今日😀", 10);

    // 選択範囲は、確定した文字列に置き換わる。
    dx.set_key_input_select_area(Some((0, 6)), &input).unwrap();
    testing::receive_ime_composition(&dx, Some("京"), &ImeComposition::default());
    assert_eq!(dx.ime_input_data(), None);
    assert_text(&dx, &input, "京😀", 3);
}

#[test]
fn 入力中の文字数の上限を設定する() {
    let _lock = common::lock();
    let dx = init();
    let input = active(&dx, &KeyInputOptions::new(2));
    dx.set_input_string_max_length_ime_sync(true);
    dx.set_ime_input_string_max_length(Some(1));
    // 実際のIMEの入力がないので、文字列は変わらない。切り詰める文字数の計算は、単体試験で確かめる。
    testing::set_ime_composition(
        &dx,
        &ImeComposition {
            text: "あいう",
            ..Default::default()
        },
    );
    process(&dx);
    // 確定した文字列は、入力欄の上限に収まる。
    testing::receive_ime_composition(&dx, Some("あいう"), &ImeComposition::default());
    assert_text(&dx, &input, "あう", 6);
    dx.set_input_string_max_length_ime_sync(false);
    dx.set_ime_input_string_max_length(None);
    process(&dx);
}

#[test]
fn 再変換する文字列を渡す() {
    let _lock = common::lock();
    let dx = init();
    const HEADER: usize = size_of::<RECONVERTSTRING>();
    let request = |buffer: Option<&mut [u32]>| {
        let pointer = buffer.map_or(0, |buffer| {
            buffer[0] = size_of_val(buffer) as u32;
            buffer.as_mut_ptr() as isize
        });
        let wparam = WPARAM(IMR_RECONVERTSTRING as usize);
        // SAFETY: `pointer`は0か、先頭の`dwSize`に大きさを書いた、処理が終わるまで有効なメモリを指す。
        unsafe {
            SendMessageW(
                hwnd(&dx),
                WM_IME_REQUEST,
                Some(wparam),
                Some(LPARAM(pointer)),
            )
        }
        .0 as usize
    };
    let input = active(&dx, &KeyInputOptions::new(10));
    dx.set_key_input_string("aあ😀", &input).unwrap();
    dx.set_key_input_cursor_position(1, &input).unwrap();
    // UTF-16の4単位と、終端。
    assert_eq!(request(None), HEADER + 10);

    // 足りなければ、何も書かずに0を返す。
    let mut buffer = [0; (HEADER + 8) / 4];
    assert_eq!(request(Some(&mut buffer)), 0);
    assert!(buffer[1..].iter().all(|value| *value == 0));

    // ちょうどの大きさなら、終端まで書く。
    dx.set_key_input_string("aあい", &input).unwrap();
    let mut buffer = [u32::MAX; HEADER / 4 + 2];
    assert_eq!(request(Some(&mut buffer)), HEADER + 8);
    let text = [0x61u16, 0x3042, 0x3044, 0].map(u32::from);
    assert_eq!(
        buffer[HEADER / 4..],
        [text[0] | text[1] << 16, text[2] | text[3] << 16]
    );
    dx.set_key_input_string("aあ😀", &input).unwrap();

    let read = |select: Option<(usize, usize)>| {
        dx.set_key_input_cursor_position(1, &input).unwrap();
        dx.set_key_input_select_area(select, &input).unwrap();
        let mut buffer = [u32::MAX; HEADER / 4 + 4];
        let size = request(Some(&mut buffer));
        // `RECONVERTSTRING`の、大きさ、版、文字列の長さと位置、変換する範囲の長さと位置、対象の長さと位置。
        let (header, text) = buffer.split_at(HEADER / 4);
        let text = text
            .iter()
            .flat_map(|value| [*value as u16, (*value >> 16) as u16])
            .take((size - HEADER) / 2)
            .collect::<Vec<_>>();
        (<[u32; 8]>::try_from(header).unwrap(), text)
    };
    let units = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let size = (HEADER + 16) as u32;
    let offset = HEADER as u32;
    assert_eq!(
        read(None),
        ([size, 0, 4, offset, 3, 2, 0, 0], units("aあ😀"))
    );
    assert_eq!(
        read(Some((8, 1))),
        ([size, 0, 3, offset, 3, 0, 0, 0], units("あ😀"))
    );
}

#[test]
fn 変換候補の取得元を選ぶ() {
    let _lock = common::lock();
    let dx = common::builder().use_tsf_flag(false).init().unwrap();
    assert!(!testing::uses_tsf(&dx));
    dx.end().unwrap();
    let dx = common::builder().init().unwrap();
    assert!(testing::uses_tsf(&dx));
    // 何度でも、使い始めて終えられる。
    dx.end().unwrap();
    let dx = common::builder().init().unwrap();
    assert!(testing::uses_tsf(&dx));
}

#[test]
fn tsfの変換候補を使う() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_ime_flag(true);
    let composition = ImeComposition {
        text: "か",
        ..Default::default()
    };
    testing::set_ime_composition(&dx, &composition);
    let select = |dx: &Dx| {
        let data = dx.ime_input_data().unwrap();
        (data.candidates, data.select_candidate)
    };
    let expected = (vec!["蚊".to_owned(), "科".to_owned()], Some(1));
    testing::set_tsf_candidates(&dx, &["蚊", "科"], 1);
    assert_eq!(select(&dx), expected);
    // 候補を閉じるか、確定すると、候補だけを捨てる。
    send(&dx, WM_IME_NOTIFY, IMN_CLOSECANDIDATE as usize);
    assert_eq!(select(&dx), (vec![], None));
    testing::set_tsf_candidates(&dx, &["蚊", "科"], 1);
    assert_eq!(select(&dx), expected);
    testing::receive_ime_composition(&dx, Some("蚊"), &composition);
    assert_eq!(select(&dx), (vec![], None));
    // 空の一覧は、候補がないとみなす。
    testing::set_tsf_candidates(&dx, &[], 0);
    assert_eq!(select(&dx), (vec![], None));
}

#[test]
fn 入力した文字列をログに出さない() {
    let _lock = common::lock();
    let directory = common::TempDir::new();
    let dx = common::builder()
        .out_application_log_valid_flag(true)
        .application_log_save_directory(&directory.0)
        .init()
        .unwrap();
    let input = active(&dx, &KeyInputOptions::new(12));
    dx.set_key_input_string("secret", &input).unwrap();
    dx.dump_handle_info(HandleType::KeyInput).unwrap();
    let read = || std::fs::read_to_string(directory.0.join("Log.txt")).unwrap();
    assert!(read().contains("最大12文字"));

    // クリップボードを使えなかったことは、ログに出す。
    dx.set_key_input_select_area(Some((0, 6)), &input).unwrap();
    assert!(!read().contains("クリップボードを使えません"));
    with_clipboard(|| {
        send_text(&dx, "\u{3}");
        process(&dx);
    });
    let log = read();
    assert!(log.contains("クリップボードを使えません"));
    assert!(!log.contains("secret"));
}

#[test]
fn メニューがあればシステム文字をosにも渡す() {
    let _lock = common::lock();
    let dx = init();
    // OSは、受け取った文字を`WM_SYSCOMMAND`で知らせる。メニューの操作は始めさせない。
    dx.set_sys_command_off_flag(true).unwrap();
    let commands = Rc::new(Cell::new(0));
    let counter = Rc::clone(&commands);
    testing::set_message_hook(&dx, move |message, wparam| {
        if message == WM_SYSCOMMAND && wparam == SC_KEYMENU as usize {
            counter.set(counter.get() + 1);
        }
    });
    let passes = |ch: char| {
        // Altキーを押している状態を表す。
        let lparam = LPARAM(1 << 29);
        // SAFETY: ポインターを含まないメッセージである。
        unsafe {
            SendMessageW(
                hwnd(&dx),
                WM_SYSCHAR,
                Some(WPARAM(ch as usize)),
                Some(lparam),
            )
        };
        assert_eq!(dx.input_system_char(true), Some(ch));
        commands.take() != 0
    };
    // メニューがなければ、ウィンドウのメニューを開く空白だけを渡す。
    assert!(!passes('q'));
    assert!(passes(' '));
    // SAFETY: メニューは、ウィンドウに付けると、ウィンドウとともに破棄される。
    unsafe {
        let menu = CreateMenu().unwrap();
        AppendMenuW(menu, MF_STRING, 1, dxrust::windows::core::w!("(&F)")).unwrap();
        SetMenu(hwnd(&dx), Some(menu)).unwrap();
    }
    assert!(passes('q'));
}

fn position(x: i32, y: i32, line_count: usize) -> ObtainsStringPosition {
    ObtainsStringPosition { x, y, line_count }
}

#[test]
fn 描く範囲で文字列を折り返す() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    let area = Rect::new(20, 10, 75, 200);
    let body = [30, 220, 90, 255];
    type Expected<'a> = (&'a [(i32, i32, &'a str)], ObtainsStringPosition);
    // 幅55の範囲に、間隔24で描く。
    let cases: [(ObtainsStringClip, &str, Expected<'_>); 4] = [
        // 右端をまたぐ文字は、次の行の左端に続きを描く。
        (
            ObtainsStringClip::None,
            "abcdef",
            (&[(30, 15, "abcde"), (15, 39, "ef")], position(35, 39, 2)),
        ),
        (
            ObtainsStringClip::Char,
            "abcdef",
            (&[(30, 15, "abcd"), (30, 39, "ef")], position(50, 39, 2)),
        ),
        // 「cde」は1行目に、「f」は2行目に入らない。
        (
            ObtainsStringClip::Word,
            "ab cde f",
            (
                &[(30, 15, "ab"), (30, 39, "cde"), (30, 63, "f")],
                position(40, 63, 3),
            ),
        ),
        // 改行すると、描き始めたX座標に戻る。
        (
            ObtainsStringClip::Char,
            "a\nあ",
            (&[(30, 15, "a"), (30, 39, "あ")], position(50, 39, 2)),
        ),
    ];
    for (clip, text, (runs, end)) in cases {
        let options = ObtainsStringOptions {
            clip,
            ..ObtainsStringOptions::new(24)
        };
        let expected = drawn(&dx, || {
            dx.set_draw_area(area);
            for (x, y, text) in runs {
                letters(&dx, &font, (*x, *y), text, body);
            }
            dx.set_draw_area_full();
        });
        let actual = drawn(&dx, || {
            dx.set_draw_area(area);
            assert_eq!(
                dx.draw_obtains_string(30, 15, text, color(body), Some(&font), &options)
                    .unwrap(),
                end
            );
            assert_eq!(
                dx.obtains_string_char_position(30, 15, text, Some(&font), &options)
                    .unwrap(),
                end
            );
            dx.set_draw_area_full();
        });
        assert_same(&actual, &expected);
    }
}

#[test]
fn 文字列の範囲を強調する() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    let mut options = ObtainsStringOptions {
        clip: ObtainsStringClip::Char,
        select: Some(StringSelect {
            range: 1..4,
            color: color(BLACK).into(),
            back_color: color(YELLOW),
        }),
        ..ObtainsStringOptions::new(24)
    };
    let draw = |options: &ObtainsStringOptions| {
        dx.draw_obtains_string(30, 40, "aあb", color(WHITE), Some(&font), options)
    };
    let actual = drawn(&dx, || {
        draw(&options).unwrap();
    });
    let expected = drawn(&dx, || {
        letters(&dx, &font, (30, 40), "a", WHITE);
        cell(&dx, (40, 40), 20, YELLOW);
        letters(&dx, &font, (40, 40), "あ", BLACK);
        letters(&dx, &font, (60, 40), "b", WHITE);
    });
    assert_same(&actual, &expected);

    clear(&dx, BACKGROUND);
    #[expect(clippy::reversed_empty_ranges, reason = "逆の範囲を渡すため")]
    let ranges = [0..2, 2..4, 4..1, 0..6];
    for range in ranges {
        if let Some(select) = &mut options.select {
            select.range = range;
        }
        assert_invalid(draw(&options), "select");
    }
    for add_y in [0, -1] {
        let options = ObtainsStringOptions::new(add_y);
        assert_invalid(draw(&options), "add_y");
        assert_invalid(
            dx.obtains_string_char_position(0, 0, "a", Some(&font), &options),
            "add_y",
        );
        assert_invalid(
            dx.draw_obtains_box(Rect::new(0, 0, 9, 9), add_y, color(WHITE), true),
            "add_y",
        );
    }
    assert_background(&screen(&dx));
}

#[test]
fn 既定のフォントで折り返す() {
    let _lock = common::lock();
    let (dx, _) = init_draw();
    let font = dx.default_font_handle().unwrap();
    let options = ObtainsStringOptions::new(24);
    let draw = |font: Option<&Font>| {
        drawn(&dx, || {
            dx.draw_obtains_string(300, 40, "あいう", color(WHITE), font, &options)
                .unwrap();
        })
    };
    let expected = draw(Some(&font));
    assert_same(&draw(None), &expected);

    // 入力欄も、フォントを設定しなければ、既定のフォントで描く。
    let input = dx.make_key_input(&KeyInputOptions::new(10)).unwrap();
    dx.set_key_input_string("あいう", &input).unwrap();
    let draw = || {
        drawn(&dx, || {
            dx.draw_key_input_string(30, 40, &input, true).unwrap();
        })
    };
    dx.set_key_input_string_font(Some(&font)).unwrap();
    let expected = draw();
    dx.set_key_input_string_font(Some(&test_font(&dx))).unwrap();
    assert_ne!(draw().pixels, expected.pixels);
    dx.set_key_input_string_font(None).unwrap();
    assert_same(&draw(), &expected);
}

#[test]
fn 描く範囲が空なら文字列を描かない() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    dx.set_draw_area(Rect::new(50, 50, 50, 100));
    let options = ObtainsStringOptions::new(24);
    for x in [-5, 500] {
        assert_eq!(
            dx.draw_obtains_string(x, 7, "a\nb", color(WHITE), Some(&font), &options)
                .unwrap(),
            position(x, 7, 1)
        );
        assert_eq!(
            dx.obtains_string_char_position(x, 7, "a\nb", Some(&font), &options)
                .unwrap(),
            position(x, 7, 1)
        );
    }
    dx.draw_obtains_box(Rect::new(0, 0, 300, 200), 24, color(WHITE), true)
        .unwrap();
    assert_background(&screen(&dx));
}

#[test]
fn 描く範囲で矩形を折り返す() {
    let _lock = common::lock();
    let dx = init();
    let area = Rect::new(20, 10, 120, 200);
    let draw = |rect: Rect, fill: bool| {
        drawn(&dx, || {
            dx.set_draw_area(area);
            dx.draw_obtains_box(rect, 26, color(RED), fill).unwrap();
            dx.set_draw_area_full();
        })
    };
    // 100から始めて幅50なので、30画素が次の行に続く。
    let is_in = |x: u32, y: u32| {
        (100..120).contains(&x) && (30..40).contains(&y)
            || (20..50).contains(&x) && (56..66).contains(&y)
    };
    let expected = |inside: bool| if inside { RED } else { BACKGROUND };
    for rect in [Rect::new(100, 30, 150, 40), Rect::new(150, 40, 100, 30)] {
        common::assert_pixels(&draw(rect, true), |x, y| expected(is_in(x, y)));
    }
    common::assert_pixels(&draw(Rect::new(100, 30, 150, 40), false), |x, y| {
        let is_edge = x == 100 || x == 49 || matches!(y, 30 | 39 | 56 | 65);
        expected(is_in(x, y) && is_edge)
    });
    // とても長い矩形は、描く範囲の下端まで描く。
    let long = Rect::new(20, 10, i32::MAX, 36);
    common::assert_pixels(&draw(long, true), |x, y| {
        expected((20..120).contains(&x) && (10..200).contains(&y))
    });
}

/// 画面が条件に合うかを調べる関数と、合ったら送るメッセージ。
type Step = (fn(&Image) -> bool, &'static [(u32, usize)]);

/// 画面を表示した回数。
fn present_count(dx: &Dx) -> u32 {
    testing::presentation(dx).unwrap().present_count
}

/// 待つ関数を呼ぶ間に、10ミリ秒ごとに関数を呼ばせる。破棄すると、呼ばせるのをやめる。
struct Ticker {
    finished: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Ticker {
    /// メッセージの処理中に`tick`を呼ぶ。30秒たつと、代わりに、待つ関数を終わらせる。
    fn new(dx: &Rc<Dx>, tick: impl Fn(&Dx) + 'static) -> Self {
        let limit = Instant::now() + Duration::from_secs(30);
        let weak = Rc::downgrade(dx);
        testing::set_message_hook(dx, move |message, _| {
            if message != WM_APP {
                return;
            }
            let dx = weak.upgrade().unwrap();
            if Instant::now() > limit {
                post(&dx, WM_CLOSE, 0);
            } else {
                tick(&dx);
            }
        });
        let finished = Arc::new(AtomicBool::new(false));
        let is_finished = Arc::clone(&finished);
        let window = hwnd(dx).0 as usize;
        let thread = std::thread::spawn(move || {
            while !is_finished.load(Ordering::Relaxed) {
                // SAFETY: ポインターを含まないメッセージだけを送る。
                let result = unsafe {
                    PostMessageW(Some(HWND(window as *mut _)), WM_APP, WPARAM(0), LPARAM(0))
                };
                // ウィンドウが破棄されていれば、終える。
                if result.is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        Self {
            finished,
            thread: Some(thread),
        }
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.finished.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

/// 待つ関数を呼ぶ間に、最後に描いた画面を調べる。
struct Watch {
    dx: Rc<Dx>,
    /// 各段階の画面と、それまでに表示した回数。
    found: Rc<RefCell<Vec<(Image, u32)>>>,
    _ticker: Ticker,
}

impl Watch {
    /// `steps`の順に、条件に合う画面が描かれるのを待ち、その画面を残す。
    fn new(dx: &Rc<Dx>, steps: &'static [Step]) -> Self {
        let found = Rc::new(RefCell::new(Vec::new()));
        let stored = Rc::clone(&found);
        let ticker = Ticker::new(dx, move |dx| {
            let Some((until, messages)) = steps.get(stored.borrow().len()) else {
                return;
            };
            let image = screen(dx);
            if until(&image) {
                stored.borrow_mut().push((image, present_count(dx)));
                for (message, wparam) in *messages {
                    post(dx, *message, *wparam);
                }
            }
        });
        Self {
            dx: Rc::clone(dx),
            found,
            _ticker: ticker,
        }
    }

    /// 各段階の画面を返す。段階ごとと、終わった後に、画面を表示したことも確かめる。
    #[track_caller]
    fn finish<const NUM: usize>(self) -> [Image; NUM] {
        let (images, mut counts): (Vec<_>, Vec<_>) = self.found.take().into_iter().unzip();
        counts.push(present_count(&self.dx));
        assert!(counts.is_sorted_by(|a, b| a < b), "{counts:?}");
        images
            .try_into()
            .unwrap_or_else(|images: Vec<_>| panic!("{}段階で止まった", images.len()))
    }
}

#[test]
fn 文字列が入力されるまで待つ() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    let dx = Rc::new(dx);
    // 待つ前の画面と設定は、終わると元に戻る。
    let previous = active(&dx, &KeyInputOptions::new(5));
    let draw_background = |dx: &Dx| {
        clear(dx, BACKGROUND);
        cell(dx, (100, 100), 30, RED);
    };
    draw_background(&dx);
    let area = Rect::new(10, 10, 55, 200);
    dx.set_draw_area(area);
    dx.set_draw_blend_mode(BlendMode::Add, 77);
    // 幅45の範囲で折り返した2行を、背景に重ねて描く。
    post_text(&dx, "abcde");
    let watch = Watch::new(
        &dx,
        &[
            (
                |image| image.pixel(20, 36) == WHITE,
                &[(WM_CHAR, 8), (WM_CHAR, 8)],
            ),
            (|image| image.pixel(40, 10) == WHITE, &[(WM_CHAR, 0x0D)]),
        ],
    );
    let result = dx.key_input_string_wait(10, 10, 10, true).unwrap();
    let [wrapped, deleted] = watch.finish();
    assert_eq!(result, KeyInputResult::Ended("abc".to_owned()));

    // 混ぜた画素も含めて、元に戻っている。
    let restored = screen(&dx);
    common::assert_pixels(&restored, |x, y| {
        let is_red = (100..130).contains(&x) && (100..120).contains(&y);
        if is_red { RED } else { BACKGROUND }
    });
    assert_eq!(dx.draw_area(), area);
    assert_eq!(dx.draw_blend_mode(), (BlendMode::Add, 77));
    assert_eq!(dx.handle_num(HandleType::KeyInput), 1);
    send_text(&dx, "z");
    assert_text(&dx, &previous, "z", 1);

    dx.set_draw_area_full();
    dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
    draw_background(&dx);
    cell(&dx, (20, 36), 2, WHITE);
    letters(&dx, &font, (10, 10), "abcd", WHITE);
    letters(&dx, &font, (10, 36), "e", WHITE);
    assert_same(&wrapped, &screen(&dx));
    // 消した文字と前のカーソルは残らない。
    draw_background(&dx);
    cell(&dx, (40, 10), 2, WHITE);
    letters(&dx, &font, (10, 10), "abc", WHITE);
    assert_same(&deleted, &screen(&dx));
}

#[test]
fn 待つ関数の結果を区別する() {
    let _lock = common::lock();
    let (dx, _) = init_draw();
    // 取り消せなければ、Escキーを無視する。
    post_text(&dx, "a\u{1B}あ\r");
    assert_eq!(
        dx.key_input_string_wait(0, 0, 10, false).unwrap(),
        KeyInputResult::Ended("aあ".to_owned())
    );
    post_text(&dx, "a\u{1B}");
    assert_eq!(
        dx.key_input_string_wait(0, 0, 10, true).unwrap(),
        KeyInputResult::Canceled
    );
    post_text(&dx, "aあb\r");
    assert_eq!(
        dx.key_input_single_char_string_wait(0, 0, 10, false)
            .unwrap(),
        KeyInputResult::Ended("ab".to_owned())
    );
    post_text(&dx, "ab\u{1B}");
    assert_eq!(
        dx.key_input_single_char_string_wait(0, 0, 1, true).unwrap(),
        KeyInputResult::Canceled
    );
    // `input_string_to_custom`では、改行も入力できる。
    let options = KeyInputOptions {
        cancel_valid: true,
        enable_new_line: true,
        ..KeyInputOptions::new(10)
    };
    post_text(&dx, "a\rb\u{1B}");
    assert_eq!(
        dx.input_string_to_custom(0, 0, &options, false).unwrap(),
        KeyInputResult::Canceled
    );
    assert!(dx.active_key_input().is_none());

    assert_invalid(dx.key_input_string_wait(0, 0, 0, true), "max_length");
    assert_invalid(
        dx.key_input_single_char_string_wait(0, 0, 0, true),
        "max_length",
    );

    post_text(&dx, "a");
    post(&dx, WM_CLOSE, 0);
    assert_eq!(
        dx.key_input_string_wait(0, 0, 10, true).unwrap(),
        KeyInputResult::Quit
    );
    assert_eq!(dx.handle_num(HandleType::KeyInput), 0);
}

#[test]
fn 数値が入力されるまで待つ() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    let dx = Rc::new(dx);
    // 3桁まで入力できる。
    post_text(&dx, "1a2\r");
    assert_eq!(
        dx.key_input_number_wait(0, 0, -5..=100, false).unwrap(),
        KeyInputResult::Ended(12)
    );
    // 上限の文字数で入力すると、末尾の文字が置き換わる。
    post_text(&dx, "1000\r");
    assert_eq!(
        dx.key_input_number_wait(0, 0, -5..=100, false).unwrap(),
        KeyInputResult::Ended(100)
    );
    // 両端は、範囲に含まれる。負の数の方が長ければ、その文字数まで入力できる。
    post_text(&dx, "-10\r");
    assert_eq!(
        dx.key_input_number_wait(0, 0, -10..=5, false).unwrap(),
        KeyInputResult::Ended(-10)
    );
    post_text(&dx, "1\u{1B}");
    assert_eq!(
        dx.key_input_number_wait(0, 0, 0..=5, true).unwrap(),
        KeyInputResult::Canceled
    );
    #[expect(clippy::reversed_empty_ranges, reason = "空の範囲を渡すため")]
    let empty = 5..=4;
    assert_invalid(dx.key_input_number_wait(0, 0, empty, true), "range");

    // 小数点より後は切り捨てる。数値でなければ、入力を続ける。
    post_text(&dx, "1.9\r");
    assert_eq!(
        dx.key_input_number_wait(0, 0, 0..=100, false).unwrap(),
        KeyInputResult::Ended(1)
    );
    clear(&dx, BACKGROUND);
    post_text(&dx, "\r");
    let watch = Watch::new(
        &dx,
        &[
            (
                |image| image.pixel(0, 0) == WHITE,
                &[(WM_CHAR, '-' as usize)],
            ),
            (|image| image.pixel(10, 0) == WHITE, &[(WM_CHAR, 0x0D)]),
            (
                |image| image.pixel(0, 0) == WHITE,
                &[(WM_CHAR, '4' as usize), (WM_CHAR, 0x0D)],
            ),
        ],
    );
    assert_eq!(
        dx.key_input_number_wait(0, 0, -9..=9, false).unwrap(),
        KeyInputResult::Ended(4)
    );
    let _: [Image; 3] = watch.finish();

    // 範囲の外なら、空の入力欄からやり直す。
    clear(&dx, BACKGROUND);
    post_text(&dx, "101");
    let watch = Watch::new(
        &dx,
        &[
            (|image| image.pixel(30, 0) == WHITE, &[(WM_CHAR, 0x0D)]),
            (
                |image| image.pixel(0, 0) == WHITE,
                &[(WM_CHAR, '7' as usize), (WM_CHAR, 0x0D)],
            ),
        ],
    );
    assert_eq!(
        dx.key_input_number_wait(0, 0, -5..=100, false).unwrap(),
        KeyInputResult::Ended(7)
    );
    let [entered, cleared] = watch.finish();
    let expected = drawn(&dx, || {
        cell(&dx, (30, 0), 2, WHITE);
        letters(&dx, &font, (0, 0), "101", WHITE);
    });
    assert_same(&entered, &expected);
    let expected = drawn(&dx, || cell(&dx, (0, 0), 2, WHITE));
    assert_same(&cleared, &expected);
}

#[test]
fn 画像を描画先にして待つ() {
    let _lock = common::lock();
    let (dx, font) = init_draw();
    let dx = Rc::new(dx);
    let graph = dx.make_screen(16, 16, true).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    clear(&dx, RED);
    post_text(&dx, "a");
    let watch = Watch::new(
        &dx,
        &[(|image| image.pixel(10, 0) == WHITE, &[(WM_CHAR, 0x0D)])],
    );
    assert_eq!(
        dx.key_input_string_wait(0, 0, 10, true).unwrap(),
        KeyInputResult::Ended("a".to_owned())
    );
    let [actual] = watch.finish();
    // 画像には描かず、裏画面は元に戻る。
    assert!(matches!(dx.draw_screen(), DrawScreen::Graph(_)));
    let image = testing::read_back_graph(&dx, &graph, 0).unwrap();
    common::assert_pixels(&image, |_, _| RED);
    assert_background(&screen(&dx));
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    let expected = drawn(&dx, || {
        cell(&dx, (10, 0), 2, WHITE);
        letters(&dx, &font, (0, 0), "a", WHITE);
    });
    assert_same(&actual, &expected);
}

#[test]
fn 待つ間に変えた描画の設定を残す() {
    let _lock = common::lock();
    let (dx, _) = init_draw();
    let dx = Rc::new(dx);
    let changed = Cell::new(None);
    let _ticker = Ticker::new(&dx, move |dx| {
        let count = present_count(dx);
        match changed.get() {
            None => {
                dx.set_draw_blend_mode(BlendMode::Add, 77);
                changed.set(Some(count));
            }
            // 設定を変えた後に描いてから、調べる。
            Some(changed) if count > changed => {
                assert_eq!(dx.draw_blend_mode(), (BlendMode::Add, 77));
                post_text(dx, "\r");
            }
            Some(_) => {}
        }
    });
    assert_eq!(
        dx.key_input_string_wait(0, 0, 10, true).unwrap(),
        KeyInputResult::Ended(String::new())
    );
    assert_eq!(dx.draw_blend_mode(), (BlendMode::Add, 77));
}

#[test]
fn 待つ間に変換候補を描くかを選ぶ() {
    let _lock = common::lock();
    let (dx, _) = init_draw();
    let dx = Rc::new(dx);
    for draws in [true, false] {
        let found = Rc::new(RefCell::new(None));
        let (stored, changed) = (Rc::clone(&found), Cell::new(None));
        let _ticker = Ticker::new(&dx, move |dx| {
            let count = present_count(dx);
            match changed.get() {
                None => {
                    testing::set_ime_composition(
                        dx,
                        &ImeComposition {
                            text: "か",
                            candidates: Some((&["蚊"], 0)),
                            ..Default::default()
                        },
                    );
                    changed.set(Some(count));
                }
                Some(changed) if count > changed => {
                    stored.replace(Some(screen(dx).pixel(0, 30)));
                    dx.stock_input_char(CtrlCode::Enter).unwrap();
                }
                Some(_) => {}
            }
        });
        assert_eq!(
            dx.input_string_to_custom(0, 0, &KeyInputOptions::new(5), draws)
                .unwrap(),
            KeyInputResult::Ended(String::new())
        );
        testing::set_ime_composition(&dx, &ImeComposition::default());
        // 一覧の枠は、文字の下に10画素を空けた位置にある。
        let expected = if draws { YELLOW } else { BACKGROUND };
        assert_eq!(found.take(), Some(expected));
    }
}

#[test]
fn シャドウマップに描いている間は待てない() {
    let _lock = common::lock();
    let (dx, _) = init_draw();
    let map = dx.make_shadow_map(16, 16).unwrap();
    let result = dx.shadow_map_draw(&map, || dx.key_input_string_wait(0, 0, 10, true).map(drop));
    assert!(
        matches!(
            result,
            Err(Error::Graphics(GraphicsError::ShadowMapDrawing))
        ),
        "{result:?}"
    );
    assert!(dx.active_key_input().is_none());
}

#[test]
fn ウィンドウを使わないと待てない() {
    let _lock = common::lock();
    let dx = Dx::builder()
        .not_win(true)
        .out_application_log_valid_flag(false)
        .init()
        .unwrap();
    fn check<T: std::fmt::Debug>(result: Result<T, Error>) {
        assert!(matches!(result, Err(Error::Window(_))), "{result:?}");
    }
    check(dx.input_char_wait(true));
    check(dx.key_input_string_wait(0, 0, 10, true));
    check(dx.key_input_single_char_string_wait(0, 0, 10, true));
    check(dx.key_input_number_wait(0, 0, 0..=9, true));
    check(dx.input_string_to_custom(0, 0, &KeyInputOptions::new(1), true));

    // 入力欄は、加えた文字で使える。
    let input = active(&dx, &KeyInputOptions::new(10));
    dx.stock_input_char('a').unwrap();
    process(&dx);
    assert_eq!(dx.key_input_string(&input).unwrap(), "a");
    assert_eq!(dx.ime_input_mode_str(), None);
    dx.set_use_ime_flag(true);
    assert!(dx.use_ime_flag());
}

#[test]
fn 描画を使わないと待てない() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    let result = dx.key_input_string_wait(0, 0, 10, true);
    assert!(
        matches!(result, Err(Error::Graphics(GraphicsError::Disabled))),
        "{result:?}"
    );
    assert!(dx.active_key_input().is_none());
}
