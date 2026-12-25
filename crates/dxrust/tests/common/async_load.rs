//! 非同期読み込みの試験で使う、読み取りを止められる読み込み方法。

#![allow(dead_code, reason = "試験の実行ファイルごとに、使う関数が異なるため")]

use std::{
    collections::HashSet,
    fs::File,
    io::{self, Cursor},
    path::{Path, PathBuf},
    sync::{
        Arc,
        Condvar,
        Mutex,
        MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
    thread::{self, ThreadId},
    time::{Duration, Instant},
};

use dxrust::{AsyncLoadTask, Dx, Error, FindIterator, Stream, StreamFunction};

/// 進まなくなった試験を失敗させるまでの時間。
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Default)]
struct State {
    blocked: HashSet<PathBuf>,
    opened: Vec<(PathBuf, ThreadId)>,
    running: usize,
    max_running: usize,
}

/// 名前ごとに、開くのを止められる読み込み方法。
///
/// `panic`という名前ではpanicし、`none`という名前では見つからず、ほかの相対パスでは、名前そのものを内容とする。
/// フルパスなら、OSのファイルを開く。
#[derive(Default)]
pub struct Gate {
    state: Mutex<State>,
    changed: Condvar,
}

impl Gate {
    /// `names`を止めて、`dx`の読み込み方法にする。
    pub fn install(dx: &Dx, names: &[&str]) -> Arc<Self> {
        let gate = Arc::new(Self::default());
        gate.lock().blocked = names.iter().map(PathBuf::from).collect();
        dx.change_stream_function(Some(gate.clone()));
        gate
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn release(&self, name: &str) {
        assert!(self.lock().blocked.remove(Path::new(name)));
        self.changed.notify_all();
    }

    /// 開いた名前。止めているものも含む。
    pub fn opened(&self) -> Vec<String> {
        let state = self.lock();
        let names = state.opened.iter().map(|(path, _)| path.to_str().unwrap());
        names.map(str::to_owned).collect()
    }

    pub fn threads(&self) -> Vec<ThreadId> {
        self.lock().opened.iter().map(|&(_, id)| id).collect()
    }

    /// 同時に開いた数の最大値。
    pub fn max_running(&self) -> usize {
        self.lock().max_running
    }

    /// `num`個の名前を開き始めるまで待つ。
    #[track_caller]
    pub fn wait_opened(&self, num: usize) {
        let (state, result) = (self.changed)
            .wait_timeout_while(self.lock(), TIMEOUT, |state| state.opened.len() < num)
            .unwrap();
        assert!(!result.timed_out(), "{:?}", state.opened);
    }
}

impl StreamFunction for Gate {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        let mut state = self.lock();
        state.opened.push((path.to_owned(), thread::current().id()));
        state.running += 1;
        state.max_running = state.max_running.max(state.running);
        self.changed.notify_all();
        let (mut state, result) = (self.changed)
            .wait_timeout_while(state, TIMEOUT, |state| state.blocked.contains(path))
            .unwrap();
        state.running -= 1;
        drop(state);
        assert!(!result.timed_out(), "{}", path.display());
        if path.is_absolute() {
            return Ok(Box::new(File::open(path)?));
        }
        match path.to_str().unwrap() {
            "panic" => panic!("開けません"),
            "none" => Err(io::ErrorKind::NotFound.into()),
            name => Ok(Box::new(Cursor::new(name.as_bytes().to_vec()))),
        }
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        std::env::current_dir()
    }

    fn find(&self, _: &Path) -> io::Result<FindIterator> {
        Ok(Box::new(std::iter::empty()))
    }
}

/// 作業スレッドをふさぎ、後で始める読み込みを待たせるもの。
///
/// `release`を呼ぶまで、フォルダーや設定を変えても、待っている読み込みは始まらない。
pub struct Hold(Arc<Gate>, AsyncLoadTask<Vec<u8>>);

impl Hold {
    /// `dx`の読み込み方法は、既定のものにする。
    pub fn start(dx: &Dx) -> Self {
        dx.set_async_load_thread_num(1).unwrap();
        let gate = Gate::install(dx, &["hold"]);
        let task = dx.async_load().file_read_fully_load("hold");
        gate.wait_opened(1);
        dx.change_stream_function(None);
        Self(gate, task)
    }

    pub fn release(self, dx: &Dx) {
        self.0.release("hold");
        assert_eq!(result(dx, self.1), Ok(b"hold".to_vec()));
    }

    /// `Dx`の終了処理が作業スレッドを待ち始めるように、少し後に進める。
    pub fn release_later(self) -> impl Sized {
        let Self(gate, task) = self;
        let thread = thread::spawn(move || {
            thread::sleep(Duration::from_secs(1));
            gate.release("hold");
        });
        (thread, task)
    }
}

/// 開いたストリームがどれだけ残っているかを数える読み込み方法。OSのファイルを開く。
#[derive(Default)]
pub struct CountOpened(Arc<AtomicUsize>);

struct Counted(File, Arc<AtomicUsize>);

impl CountOpened {
    /// `dx`の読み込み方法にし、残っているストリームの数を返す。
    pub fn install(dx: &Dx) -> Arc<AtomicUsize> {
        let function = Self::default();
        let count = Arc::clone(&function.0);
        dx.change_stream_function(Some(Arc::new(function)));
        count
    }
}

impl StreamFunction for CountOpened {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        let file = File::open(path)?;
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Counted(file, Arc::clone(&self.0))))
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        std::env::current_dir()
    }

    fn find(&self, _: &Path) -> io::Result<FindIterator> {
        Ok(Box::new(std::iter::empty()))
    }
}

impl io::Read for Counted {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

impl io::Seek for Counted {
    fn seek(&mut self, position: io::SeekFrom) -> io::Result<u64> {
        self.0.seek(position)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.1.fetch_sub(1, Ordering::SeqCst);
    }
}

/// メッセージを処理しながら、`is_finished`が`true`を返すまで待つ。
#[track_caller]
pub fn process_until(dx: &Dx, mut is_finished: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_finished() {
        assert!(dx.process_message().unwrap());
        assert!(start.elapsed() < TIMEOUT);
        thread::sleep(Duration::from_millis(1));
    }
}

/// メッセージを処理しながら、`task`が終わるまで待つ。
#[track_caller]
pub fn process_task<T>(dx: &Dx, task: &AsyncLoadTask<T>) {
    process_until(dx, || !dx.check_handle_async_load(task).unwrap());
}

/// `task`が進んでいる途中であることを確かめてから、終わるまで待って結果を返す。
#[track_caller]
pub fn finish<T>(dx: &Dx, task: AsyncLoadTask<T>) -> Result<T, Error> {
    assert_eq!(dx.check_handle_async_load(&task), Ok(true));
    result(dx, task)
}

/// メッセージを処理しながら`task`が終わるまで待って、結果を返す。
#[track_caller]
pub fn result<T>(dx: &Dx, task: AsyncLoadTask<T>) -> Result<T, Error> {
    process_task(dx, &task);
    dx.wait_handle_async_load(task)
}

/// 引数の間違いで、始まる前に失敗した読み込みの結果を返す。
#[track_caller]
pub fn failed<T>(dx: &Dx, task: AsyncLoadTask<T>) -> Error {
    assert_eq!(dx.check_handle_async_load(&task), Ok(false));
    assert_eq!(dx.async_load_num(), 0);
    match dx.wait_handle_async_load(task) {
        Ok(_) => panic!("失敗しない"),
        Err(error) => error,
    }
}
