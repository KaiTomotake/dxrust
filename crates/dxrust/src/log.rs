//! ログファイルへの出力。

use std::{
    cell::{Cell, RefCell},
    fmt::{self, Write as _},
    fs::{File, OpenOptions},
    io::Write as _,
    os::windows::fs::OpenOptionsExt as _,
    path::{Component, Path, PathBuf},
    rc::Rc,
    time::Instant,
};

use dxrust_core::Error as CoreError;
use windows::{
    Win32::{
        Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE},
        System::{Diagnostics::Debug::OutputDebugStringW, SystemInformation::GetLocalTime},
    },
    core::PCWSTR,
};

use crate::{Dx, DxBuilder, Error, LogError, app::Inner, error::OsError};

/// ログファイルの先頭に書く、UTF-8のBOM。
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// 初期化前の、ログの設定。
#[derive(Debug, Clone)]
pub(crate) struct LogConfig {
    enabled: bool,
    system: bool,
    time_stamp: bool,
    date_name: bool,
    /// 指定がなければ`None`。
    file_name: Option<PathBuf>,
    /// 空ならカレントディレクトリ。
    directory: PathBuf,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            system: true,
            time_stamp: true,
            date_name: false,
            file_name: None,
            directory: PathBuf::new(),
        }
    }
}

impl LogConfig {
    pub(crate) fn validate(&self) -> Result<(), Error> {
        let Some(name) = &self.file_name else {
            return Ok(());
        };
        let reason = if name.as_os_str().is_empty() {
            "空にはできません"
        } else if matches!(
            name.components().next(),
            Some(Component::Prefix(_) | Component::RootDir)
        ) {
            "絶対パスとドライブ名は使えません。`application_log_save_directory`で指定してください"
        } else if self.date_name {
            "`use_date_name_log_file`と同時には指定できません"
        } else {
            return Ok(());
        };
        Err(CoreError::invalid_argument("application_log_file_name", reason).into())
    }

    fn path(&self) -> PathBuf {
        let name = match &self.file_name {
            Some(name) => name.clone(),
            None if self.date_name => date_name().into(),
            None => "Log.txt".into(),
        };
        self.directory.join(name)
    }
}

/// 現在の日時を付けたファイル名を返す。原典と同じく、桁をそろえない。
fn date_name() -> String {
    // SAFETY: 前提条件はない。
    let now = unsafe { GetLocalTime() };
    format!(
        "Log{}_{}_{}_{}_{}_{}.txt",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    )
}

/// ログの状態。
pub(crate) struct LogState {
    system: Cell<bool>,
    time_stamp: Cell<bool>,
    tabs: Cell<u32>,
    /// 出力しない設定のときと、終了した後は`None`。
    writer: RefCell<Option<Rc<LogWriter>>>,
}

impl LogState {
    /// ログファイルを作る。同じ名前のファイルがあれば、内容を消す。
    pub(crate) fn open(config: &LogConfig) -> Result<Self, LogError> {
        let writer = config
            .enabled
            .then(|| LogWriter::create(&config.path()))
            .transpose()?;
        Ok(Self {
            system: Cell::new(config.system),
            time_stamp: Cell::new(config.time_stamp),
            tabs: Cell::new(0),
            writer: RefCell::new(writer.map(Rc::new)),
        })
    }

    /// 出力先を返す。出力の最中に例外ハンドラーから呼ばれてもよいように、借用を残さない。
    fn writer(&self) -> Option<Rc<LogWriter>> {
        self.writer.borrow().clone()
    }

    fn add(&self, text: &str) -> Result<(), LogError> {
        match self.writer() {
            Some(writer) => writer.write(text, self.time_stamp.get(), self.tabs.get()),
            None => Ok(()),
        }
    }

    /// 書式付きの文字列に`end`を付けて出力する。
    fn add_fmt(&self, text: fmt::Arguments<'_>, end: &str) -> Result<(), LogError> {
        if self.writer().is_none() {
            return Ok(());
        }
        let mut buffer = String::new();
        buffer.write_fmt(text).map_err(|_| LogError::Format)?;
        buffer.push_str(end);
        self.add(&buffer)
    }

    /// ライブラリ自身のログを1行出力する。利用者の行が途中なら、改行してから出力する。
    pub(crate) fn add_system(&self, text: fmt::Arguments<'_>) -> Result<(), LogError> {
        if !self.system.get() {
            return Ok(());
        }
        if self.writer().is_some_and(|writer| writer.in_line.get()) {
            self.add("\n")?;
        }
        self.add_fmt(text, "\n")
    }

    /// 初期化の失敗を記録し、そのまま返す。
    pub(crate) fn init_failed(&self, error: Error) -> Error {
        // 記録に失敗しても、先に起きた失敗を伝える。
        let _ = self.add_system(format_args!("初期化に失敗しました: {}", Chain(&error)));
        error
    }
}

/// 原因までつなげて表示する。
pub(crate) struct Chain<'a>(pub(crate) &'a Error);

impl fmt::Display for Chain<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)?;
        let mut source = std::error::Error::source(self.0);
        while let Some(error) = source {
            write!(f, ": {error}")?;
            source = error.source();
        }
        Ok(())
    }
}

/// 開いているログファイル。
struct LogWriter {
    file: File,
    start: Instant,
    /// 行の途中かどうか。途中なら、次の出力に時刻とタブを付けない。
    in_line: Cell<bool>,
}

impl LogWriter {
    fn create(path: &Path) -> Result<Self, LogError> {
        let file = create_file(path).map_err(|source| LogError::CreateFile {
            path: std::path::absolute(path).unwrap_or_else(|_| path.to_owned()),
            source,
        })?;
        Ok(Self {
            file,
            start: Instant::now(),
            in_line: Cell::new(false),
        })
    }

    fn write(&self, text: &str, time_stamp: bool, tabs: u32) -> Result<(), LogError> {
        if text.is_empty() {
            return Ok(());
        }
        let mut output = String::new();
        if !self.in_line.get() {
            if time_stamp {
                output = format!("{}:", self.start.elapsed().as_millis());
            }
            output.extend(std::iter::repeat_n('\t', tabs as usize));
        }
        push_crlf(&mut output, text);
        output_debug_string(&output);
        (&self.file)
            .write_all(output.as_bytes())
            .map_err(|error| OsError::from_io("WriteFile", &error))?;
        self.in_line.set(!text.ends_with('\n'));
        Ok(())
    }
}

/// ログファイルを作り、常に末尾へ書く設定で開く。
fn create_file(path: &Path) -> Result<File, OsError> {
    let created = |error| OsError::from_io("CreateFileW", &error);
    File::create(path)
        .map_err(created)?
        .write_all(BOM)
        .map_err(|error| OsError::from_io("WriteFile", &error))?;
    // ほかのプログラムが読めるようにする。同じフォルダーで起動した別のプロセスが作り直せるように、
    // 書き込みも許す。末尾へ書くので、互いの出力を上書きしない。
    // 書いた内容が気付かないうちに失われないように、削除は許さない。
    OpenOptions::new()
        .append(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .open(path)
        .map_err(created)
}

/// `\n`を`\r\n`に変えながら`text`を加える。すでに`\r\n`なら変えない。
fn push_crlf(output: &mut String, text: &str) {
    let mut previous = '\0';
    for c in text.chars() {
        if c == '\n' && previous != '\r' {
            output.push('\r');
        }
        output.push(c);
        previous = c;
    }
}

/// デバッガーに文字列を出力する。
fn output_debug_string(text: &str) {
    // 途中のヌル文字で打ち切られないように取り除く。
    let text: Vec<u16> = text
        .encode_utf16()
        .filter(|unit| *unit != 0)
        .chain([0])
        .collect();
    // SAFETY: `text`は終端付きのUTF-16の文字列である。
    unsafe { OutputDebugStringW(PCWSTR(text.as_ptr())) };
}

impl Inner {
    /// 初期化の結果を記録する。
    pub(crate) fn log_initialized(&self) -> Result<(), Error> {
        if let Ok(graphics) = self.graphics.get() {
            let device = &graphics.device;
            self.log.add_system(format_args!(
                "Direct3D 11: 機能レベル{:?}、WARP {}",
                device.feature_level, device.warp
            ))?;
        }
        Ok(self.log.add_system(format_args!("初期化が終わりました"))?)
    }

    /// 終了処理の結果を記録し、ログファイルを閉じる。2回目以降は何もしない。
    pub(crate) fn close_log(&self, result: Result<(), Error>) -> Result<(), Error> {
        // 保管しているpanicは、この後で`Dx::end`がエラーにするか、`Drop`が標準エラーに出力する。
        let panicked = self
            .panics
            .message()
            .map(|message| Error::CallbackPanicked { message });
        let logged = match panicked.as_ref().or(result.as_ref().err()) {
            Some(error) => self
                .log
                .add_system(format_args!("終了処理に失敗しました: {}", Chain(error))),
            None => self.log.add_system(format_args!("終了処理が終わりました")),
        };
        self.log.writer.borrow_mut().take();
        result.and(logged.map_err(Error::from))
    }
}

/// ログの設定です。
impl DxBuilder {
    /// ログファイルを作るかを設定します。`SetOutApplicationLogValidFlag`に当たります。
    ///
    /// 既定値は`true`です。[`DxBuilder::init`]のたびに作り直し、同じ名前のファイルの内容は消えます。
    /// 作れないときは、`init`が[`LogError::CreateFile`]を返します。
    /// `Program Files`のように書き込めない場所に置くアプリでは、保存先を
    /// [`DxBuilder::application_log_save_directory`]で指定するか、`false`にしてください。
    ///
    /// `false`にすると、ログの関数は何もせずに成功を返します。
    pub fn out_application_log_valid_flag(mut self, valid: bool) -> Self {
        self.log.enabled = valid;
        self
    }

    /// ライブラリ自身のログも出力するかを設定します。
    /// [`Dx::set_out_application_system_log_valid_flag`]を参照してください。
    pub fn out_application_system_log_valid_flag(mut self, valid: bool) -> Self {
        self.log.system = valid;
        self
    }

    /// ログファイルの名前を設定します。`SetApplicationLogFileName`に当たります。
    ///
    /// 既定値は`Log.txt`です。`logs/game.txt`のように、保存先からの相対パスも使えます。
    ///
    /// 空の名前、`\`やドライブ名で始まる名前、[`DxBuilder::use_date_name_log_file`]との併用は、
    /// [`DxBuilder::init`]で`Error`になります。
    pub fn application_log_file_name(mut self, name: impl Into<PathBuf>) -> Self {
        self.log.file_name = Some(name.into());
        self
    }

    /// ログファイルを保存するフォルダーを設定します。`SetApplicationLogSaveDirectory`に当たります。
    ///
    /// 既定値は、[`DxBuilder::init`]を呼んだときのカレントディレクトリです。
    /// フォルダーは作りません。なければ、`init`が[`LogError::CreateFile`]を返します。
    pub fn application_log_save_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.log.directory = directory.into();
        self
    }

    /// ログファイルの名前に日時を付けるかを設定します。`SetUseDateNameLogFile`に当たります。
    ///
    /// 既定値は`false`です。`true`にすると、`Log2026_4_1_9_30_5.txt`のような名前になります。
    pub fn use_date_name_log_file(mut self, date_name: bool) -> Self {
        self.log.date_name = date_name;
        self
    }

    /// ログの行の先頭に時刻を付けるかを設定します。
    /// [`Dx::set_use_time_stamp_flag`]を参照してください。
    pub fn use_time_stamp_flag(mut self, time_stamp: bool) -> Self {
        self.log.time_stamp = time_stamp;
        self
    }
}

/// ログの関数です。
///
/// ログファイルはBOM付きのUTF-8で、改行は`\r\n`です。同じ内容をデバッガーにも出力します。
/// 出力した内容は、すぐにほかのプログラムから読めます。
///
/// ```no_run
/// # fn main() -> Result<(), dxrust::Error> {
/// let dx = dxrust::Dx::builder()
///     .application_log_file_name("game.log")
///     .init()?;
/// dx.log_file_add("ステージを読み込みます\n")?;
/// dx.log_file_tab_add();
/// dx.log_file_fmt_add(format_args!("敵の数: {}", 12))?;
/// dx.log_file_tab_sub();
/// # dx.end()
/// # }
/// ```
impl Dx {
    /// ログファイルに文字列を出力します。`LogFileAdd`と`ErrorLogAdd`に当たります。
    ///
    /// 改行は付けません。`\n`は`\r\n`に変えます。前の出力が改行で終わっていれば、先頭に時刻とタブを付けます。
    /// `text`の途中の改行の後には付けません。
    ///
    /// # Errors
    ///
    /// 書き込めないときは[`LogError::Os`]を返します。
    pub fn log_file_add(&self, text: &str) -> Result<(), Error> {
        Ok(self.enter().log.add(text)?)
    }

    /// ログファイルに書式付きの文字列と改行を出力します。`LogFileFmtAdd`と`ErrorLogFmtAdd`に当たります。
    ///
    /// # Errors
    ///
    /// 書き込めないときは[`LogError::Os`]、引数の`Display`などが失敗したときは[`LogError::Format`]を返します。
    pub fn log_file_fmt_add(&self, text: fmt::Arguments<'_>) -> Result<(), Error> {
        Ok(self.enter().log.add_fmt(text, "\n")?)
    }

    /// ログファイルに書式付きの文字列を出力します。改行は付けません。`AppLogAdd`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::log_file_fmt_add`]と同じです。
    pub fn app_log_add(&self, text: fmt::Arguments<'_>) -> Result<(), Error> {
        Ok(self.enter().log.add_fmt(text, "")?)
    }

    /// 行の先頭に付けるタブを1つ増やします。`LogFileTabAdd`と`ErrorLogTabAdd`に当たります。
    pub fn log_file_tab_add(&self) {
        let tabs = &self.enter().log.tabs;
        tabs.set(tabs.get().saturating_add(1));
    }

    /// 行の先頭に付けるタブを1つ減らします。`LogFileTabSub`と`ErrorLogTabSub`に当たります。
    ///
    /// 0のときは何もしません。
    pub fn log_file_tab_sub(&self) {
        let tabs = &self.enter().log.tabs;
        tabs.set(tabs.get().saturating_sub(1));
    }

    /// ログの行の先頭に、初期化を始めてからの時間を付けるかを設定します。`SetUseTimeStampFlag`に当たります。
    ///
    /// 単位はミリ秒で、`1234:`のように付けます。既定値は`true`です。
    pub fn set_use_time_stamp_flag(&self, time_stamp: bool) {
        self.enter().log.time_stamp.set(time_stamp);
    }

    /// ライブラリ自身のログも出力するかを設定します。`SetOutApplicationSystemLogValidFlag`に当たります。
    ///
    /// ライブラリは、初期化と終了の経過と、失敗の原因を出力します。既定値は`true`です。
    pub fn set_out_application_system_log_valid_flag(&self, valid: bool) {
        self.enter().log.system.set(valid);
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::E_INVALIDARG;

    use super::*;

    #[test]
    fn 原因までつなげて表示する() {
        let os = OsError::new("CoInitializeEx", E_INVALIDARG);
        assert_eq!(
            Chain(&Error::Com(os.clone())).to_string(),
            format!("COMを初期化できません: {os}")
        );
        assert_eq!(
            Chain(&Error::AlreadyInitialized).to_string(),
            "dxrustはすでに初期化されています"
        );
    }
}
