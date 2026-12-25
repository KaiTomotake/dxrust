//! `Dx`を使う試験の共通処理。
//!
//! 画素の読み戻しはライブラリの内部に触れるため、`dxrust::testing`にある。

#![allow(dead_code, reason = "試験の実行ファイルごとに、使う関数が異なるため")]

pub mod async_load;
pub mod constants;
pub mod device;
pub mod font;
pub mod font_data;
pub mod graph;
pub mod input;
pub mod joypad;
pub mod model;
pub mod movie;
pub mod scene;
pub mod shader;
pub mod sound;
pub mod sound_codec;
pub mod sprite;
pub mod window;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        MutexGuard,
        PoisonError,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use dxrust::{
    DxBuilder,
    testing::Image,
    windows::{
        Win32::{
            Foundation::{HMODULE, LPARAM, RECT, WPARAM},
            System::LibraryLoader::{
                BeginUpdateResourceW,
                EndUpdateResourceW,
                LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE,
                LoadLibraryExW,
                UpdateResourceW,
            },
            UI::WindowsAndMessaging::{
                GetClientRect,
                MSG,
                PM_REMOVE,
                PeekMessageW,
                PostMessageW,
                WM_QUIT,
            },
        },
        core::{HSTRING, PCWSTR},
    },
};

static LOCK: Mutex<()> = Mutex::new(());

/// `Dx`やOSの共有の状態を使う試験を、1つずつ実行するためのロックを得る。
///
/// ほかの試験が失敗した後も使える。`Dx`より先に宣言し、後に破棄されるようにする。
pub fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 試験用の設定。WARPで描画し、ウィンドウが前面になくても止まらず、垂直同期を待たない。ログは出力しない。
pub fn builder() -> DxBuilder {
    dxrust::Dx::builder()
        .window_mode(true)
        .graph_mode(320, 240)
        .always_run_flag(true)
        .wait_vsync_flag(false)
        .use_direct3d11_warp_driver(true)
        .out_application_log_valid_flag(false)
}

/// 全画素が`expected(x, y)`と完全に一致することを確かめる。
#[track_caller]
pub fn assert_pixels(image: &Image, expected: impl Fn(u32, u32) -> [u8; 4]) {
    assert_eq!(
        image.pixels.len(),
        image.width as usize * image.height as usize
    );
    for y in 0..image.height {
        for x in 0..image.width {
            assert_eq!(image.pixel(x, y), expected(x, y), "画素({x}, {y})");
        }
    }
}

/// クライアント領域の大きさを返す。
pub fn client_size(dx: &dxrust::Dx) -> (i32, i32) {
    let mut rect = RECT::default();
    // SAFETY: `rect`は書き込み可能である。
    unsafe { GetClientRect(dx.main_window_handle().unwrap(), &mut rect) }.unwrap();
    (rect.right, rect.bottom)
}

/// `dx`のウィンドウのキューにメッセージを入れる。
pub fn post(dx: &dxrust::Dx, message: u32, wparam: usize) {
    let hwnd = dx.main_window_handle().unwrap();
    // SAFETY: ポインターを含まないメッセージだけを送る。
    unsafe { PostMessageW(Some(hwnd), message, WPARAM(wparam), LPARAM(0)) }.unwrap();
}

/// 別のスレッドから、`dx`のウィンドウのキューにメッセージを入れる関数を作る。
pub fn poster(dx: &dxrust::Dx, message: u32, wparam: usize) -> impl FnOnce() + Send + 'static {
    repeated_poster(dx, message, wparam)
}

/// [`poster`]と同じで、何度も呼べる関数を作る。
pub fn repeated_poster(dx: &dxrust::Dx, message: u32, wparam: usize) -> impl Fn() + Send + 'static {
    // `HWND`は`Send`ではないが、数値として渡してよい。
    let hwnd = dx.main_window_handle().unwrap().0 as usize;
    move || {
        let hwnd = dxrust::windows::Win32::Foundation::HWND(hwnd as *mut _);
        // SAFETY: ポインターを含まないメッセージだけを送る。
        unsafe { PostMessageW(Some(hwnd), message, WPARAM(wparam), LPARAM(0)) }.unwrap();
    }
}

/// `delay`の後に、別のスレッドから`dx`のウィンドウのキューにメッセージを入れる。
pub fn post_later(
    dx: &dxrust::Dx,
    delay: Duration,
    message: u32,
    wparam: usize,
) -> std::thread::JoinHandle<()> {
    let post = poster(dx, message, wparam);
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        post();
    })
}

/// このスレッドのキューに`WM_QUIT`があれば取り除き、あったかを返す。
pub fn take_quit_message() -> bool {
    let mut message = MSG::default();
    // SAFETY: `message`は書き込み可能である。
    unsafe { PeekMessageW(&mut message, None, WM_QUIT, WM_QUIT, PM_REMOVE) }.as_bool()
}

/// 破棄すると削除する、試験ごとのフォルダー。
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "dxrust-試験-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    pub fn write(&self, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, data).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let result = fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            result.unwrap();
        }
    }
}

/// 1つのリソースを加えた実行ファイルを`dir`に作り、データとして読み込む。使い終わったら`FreeLibrary`で解放する。
pub fn resource_module(dir: &Path, kind: PCWSTR, name: PCWSTR, data: &[u8]) -> HMODULE {
    let file = dir.join("module.exe");
    fs::copy(std::env::current_exe().unwrap(), &file).unwrap();
    let path = HSTRING::from(file.as_path());
    // SAFETY: 名前と種類は終端付きの文字列で、データは呼び出しの間有効である。
    // 読み込んだファイルは、データとして読むだけで、コードは実行しない。
    unsafe {
        let update = BeginUpdateResourceW(&path, true).unwrap();
        let address = data.as_ptr().cast();
        UpdateResourceW(update, kind, name, 0, Some(address), data.len() as u32).unwrap();
        EndUpdateResourceW(update, false).unwrap();
        LoadLibraryExW(&path, None, LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE).unwrap()
    }
}

/// 破棄すると、カレントディレクトリを元に戻す。`lock`を持つ間に使う。
pub struct RestoreDir(PathBuf);

impl RestoreDir {
    /// カレントディレクトリを`dir`にする。
    pub fn change(dir: &Path) -> Self {
        let current = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir).unwrap();
        Self(current)
    }
}

impl Drop for RestoreDir {
    fn drop(&mut self) {
        std::env::set_current_dir(&self.0).unwrap();
    }
}
