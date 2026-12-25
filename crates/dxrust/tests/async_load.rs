//! 非同期読み込みの、進み方、待機、失敗、破棄、並列数の試験。分野ごとの読み込みは`async_load_…`で試す。
//!
//! 読み取りを止められる読み込み方法を使い、読み込みの途中の状態を作る。

#![cfg(windows)]

mod common;

use std::{
    cell::{Cell, RefCell},
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use common::{
    RestoreDir,
    TempDir,
    async_load::{CountOpened, Gate, Hold, process_task, process_until},
};
use dxrust::{
    AsyncLoadError,
    AsyncLoadTask,
    CoreError,
    Dx,
    Error,
    FileError,
    FindIterator,
    HandleType,
    Stream,
    StreamFunction,
    windows::Win32::UI::WindowsAndMessaging::{WM_ACTIVATE, WM_CLOSE},
};

fn init(thread_num: usize) -> Dx {
    (common::builder().async_load_thread_num(thread_num).init()).unwrap()
}

fn read(dx: &Dx, name: &str) -> AsyncLoadTask<Vec<u8>> {
    dx.async_load().file_read_fully_load(name)
}

/// 終わった読み込みの名前を記録する。
fn record(dx: &Dx, task: &AsyncLoadTask<Vec<u8>>, finished: &Rc<RefCell<Vec<String>>>) {
    let finished = Rc::clone(finished);
    dx.set_async_load_finish_callback(task, move |_, result| {
        let name = result.map_or_else(ToString::to_string, |data| {
            String::from_utf8(data.clone()).unwrap()
        });
        finished.borrow_mut().push(name);
    })
    .unwrap();
}

fn names(finished: &Rc<RefCell<Vec<String>>>) -> Vec<String> {
    finished.borrow().clone()
}

fn assert_not_found<T: std::fmt::Debug>(result: Result<T, Error>, expected: &Path) {
    let Err(Error::Core(CoreError::File(FileError::Open { path, source }))) = &result else {
        panic!("{result:?}");
    };
    assert_eq!(path, expected);
    assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn 別のスレッドで読み込みprocess_messageで終える() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["a"]);
    assert_eq!(dx.async_load_num(), 0);
    let task = read(&dx, "a");
    gate.wait_opened(1);
    assert_ne!(gate.threads(), [thread::current().id()]);
    for _ in 0..3 {
        assert_eq!(dx.process_message(), Ok(true));
        assert_eq!(dx.check_handle_async_load(&task), Ok(true));
        assert_eq!(dx.handle_async_load_result(&task), Ok(None));
        assert_eq!(dx.async_load_num(), 1);
    }
    gate.release("a");
    // 作業スレッドの処理が終わっても、`process_message`を呼ぶまでは終わらない。
    thread::sleep(Duration::from_millis(100));
    assert_eq!(dx.check_handle_async_load(&task), Ok(true));
    assert_eq!(dx.async_load_num(), 1);
    process_task(&dx, &task);
    assert_eq!(dx.async_load_num(), 0);
    // 取り出さずに、何度でも調べられる。
    for _ in 0..2 {
        assert_eq!(dx.handle_async_load_result(&task), Ok(Some(&b"a".to_vec())));
    }
    assert_eq!(dx.wait_handle_async_load(task), Ok(b"a".to_vec()));
    assert_eq!(gate.opened(), ["a"]);
}

#[test]
fn 始めた順に読み込む() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["0"]);
    let finished = Rc::default();
    let tasks: Vec<_> = (0..20).map(|i| read(&dx, &i.to_string())).collect();
    for task in &tasks {
        record(&dx, task, &finished);
    }
    assert_eq!(dx.async_load_num(), 20);
    gate.wait_opened(1);
    gate.release("0");
    assert_eq!(dx.wait_handle_async_load_all(), Ok(true));
    let expected: Vec<_> = (0..20).map(|i| i.to_string()).collect();
    assert_eq!(gate.opened(), expected);
    assert_eq!(names(&finished), expected);
}

#[test]
fn 同時に使うスレッドの数を設定する() {
    let _lock = common::lock();
    let blocked: Vec<_> = (0..12).map(|i| i.to_string()).collect();
    let blocked: Vec<_> = blocked.iter().map(String::as_str).collect();
    let dx = init(2);
    let gate = Gate::install(&dx, &blocked);
    let tasks: Vec<_> = blocked.iter().map(|name| read(&dx, name)).collect();
    let settle = || thread::sleep(Duration::from_millis(100));
    gate.wait_opened(2);
    settle();
    // 2つのスレッドが同時に始めるので、開く順は決まらない。
    let mut first = gate.opened();
    first.sort_unstable();
    assert_eq!(first, blocked[..2]);
    // 増やすと、待っていた読み込みも始まる。
    assert_eq!(dx.set_async_load_thread_num(5), Ok(()));
    gate.wait_opened(5);
    settle();
    assert_eq!(gate.opened().len(), 5);
    assert_eq!(gate.max_running(), 5);
    let mut threads = gate.threads();
    threads.sort_by_key(|id| format!("{id:?}"));
    threads.dedup();
    assert_eq!(threads.len(), 5);
    // 減らすと、進んでいる処理が終わってから減る。
    assert_eq!(dx.set_async_load_thread_num(1), Ok(()));
    for name in &blocked[..4] {
        gate.release(name);
    }
    settle();
    assert_eq!(gate.opened().len(), 5);
    gate.release("4");
    gate.wait_opened(6);
    settle();
    assert_eq!(gate.opened().len(), 6);
    // もう一度増やせる。
    assert_eq!(dx.set_async_load_thread_num(3), Ok(()));
    gate.wait_opened(8);
    settle();
    assert_eq!(gate.opened().len(), 8);
    for name in &blocked[5..] {
        gate.release(name);
    }
    assert_eq!(dx.wait_handle_async_load_all(), Ok(true));
    for (task, name) in tasks.into_iter().zip(blocked) {
        assert_eq!(dx.wait_handle_async_load(task), Ok(name.into()));
    }
}

#[test]
fn スレッドの数の範囲を確かめる() {
    let _lock = common::lock();
    let is_error = |result: Result<(), Error>| {
        matches!(
            result,
            Err(Error::Core(CoreError::InvalidArgument {
                name: "thread_num",
                ..
            }))
        )
    };
    for thread_num in [0, 33, usize::MAX] {
        let builder = common::builder().async_load_thread_num(thread_num);
        assert!(is_error(builder.init().map(drop)), "{thread_num}");
    }
    for thread_num in [1, 32] {
        let dx = init(thread_num);
        // 範囲の外の値では、設定は変わらない。
        assert!(is_error(dx.set_async_load_thread_num(0)));
        assert!(is_error(dx.set_async_load_thread_num(33)));
        let blocked: Vec<_> = (0..33).map(|i| i.to_string()).collect();
        let blocked: Vec<_> = blocked.iter().map(String::as_str).collect();
        let gate = Gate::install(&dx, &blocked);
        let tasks: Vec<_> = blocked.iter().map(|name| read(&dx, name)).collect();
        gate.wait_opened(thread_num);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(gate.opened().len(), thread_num);
        assert_eq!(dx.set_async_load_thread_num(1), Ok(()));
        assert_eq!(dx.set_async_load_thread_num(32), Ok(()));
        gate.wait_opened(32);
        for name in &blocked {
            gate.release(name);
        }
        assert_eq!(dx.wait_handle_async_load_all(), Ok(true));
        drop(tasks);
    }
}

/// 原典と同じく、CPUの数より1つ少ない数にする。
#[test]
fn スレッドの数の既定値はcpuの数から決まる() {
    let _lock = common::lock();
    let cpu_num = thread::available_parallelism().unwrap().get();
    let expected = (cpu_num - 1).clamp(1, 32);
    let blocked: Vec<_> = (0..=expected).map(|i| i.to_string()).collect();
    let blocked: Vec<_> = blocked.iter().map(String::as_str).collect();
    let dx = common::builder().init().unwrap();
    let gate = Gate::install(&dx, &blocked);
    let _tasks: Vec<_> = blocked.iter().map(|name| read(&dx, name)).collect();
    gate.wait_opened(expected);
    thread::sleep(Duration::from_millis(100));
    assert_eq!(gate.opened().len(), expected);
    for name in &blocked {
        gate.release(name);
    }
}

#[test]
fn 始まっていない読み込みを待つとこのスレッドで読み込む() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["a"]);
    let blocked = read(&dx, "a");
    let waiting = read(&dx, "b");
    let last = read(&dx, "c");
    gate.wait_opened(1);
    // `a`が止まっていても、先に終わる。
    assert_eq!(dx.wait_handle_async_load(last), Ok(b"c".to_vec()));
    assert_eq!(gate.opened(), ["a", "c"]);
    assert_eq!(gate.threads()[1], thread::current().id());
    assert_eq!(dx.async_load_num(), 2);
    gate.release("a");
    // 進んでいる読み込みは、終わるのを待つ。
    assert_eq!(dx.wait_handle_async_load(blocked), Ok(b"a".to_vec()));
    assert_eq!(dx.wait_handle_async_load(waiting), Ok(b"b".to_vec()));
    assert_eq!(dx.async_load_num(), 0);
}

#[test]
fn 進んでいる読み込みが終わるまで待つ() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["a"]);
    let task = read(&dx, "a");
    gate.wait_opened(1);
    let releaser = thread::spawn({
        let gate = Arc::clone(&gate);
        move || {
            thread::sleep(Duration::from_millis(100));
            gate.release("a");
        }
    });
    assert_eq!(dx.wait_handle_async_load(task), Ok(b"a".to_vec()));
    assert_eq!(gate.opened(), ["a"]);
    assert_ne!(gate.threads(), [thread::current().id()]);
    releaser.join().unwrap();
}

#[test]
fn 失敗を結果として返す() {
    let _lock = common::lock();
    let dx = init(1);
    let _gate = Gate::install(&dx, &[]);
    // 利用者の読み込み方法には、渡されたパスをそのまま渡す。
    let expected = Path::new("none");
    let task = read(&dx, "none");
    process_task(&dx, &task);
    for _ in 0..2 {
        assert_not_found(dx.handle_async_load_result(&task), expected);
    }
    assert_eq!(dx.async_load_num(), 0);
    assert_not_found(dx.wait_handle_async_load(task), expected);
    assert_not_found(dx.wait_handle_async_load(read(&dx, "none")), expected);
    let open = dx.async_load().file_read_open("none");
    assert_not_found(dx.wait_handle_async_load(open).map(drop), expected);
    let open = (dx.wait_handle_async_load(dx.async_load().file_read_open("abc"))).unwrap();
    assert_eq!(open.fully_load(), Ok(b"abc".to_vec()));
}

#[test]
fn 作業スレッドのpanicを結果として返す() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["a"]);
    let panicked = || {
        Err(Error::AsyncLoad(AsyncLoadError::Panicked {
            message: "開けません".to_owned(),
        }))
    };
    let first = read(&dx, "a");
    let task = read(&dx, "panic");
    let next = read(&dx, "b");
    gate.wait_opened(1);
    // このスレッドで読み込んだときも同じ。
    let same_thread = read(&dx, "panic");
    assert_eq!(dx.wait_handle_async_load(same_thread), panicked());
    gate.release("a");
    process_task(&dx, &task);
    assert_eq!(
        dx.handle_async_load_result(&task)
            .map(Option::<&Vec<u8>>::cloned),
        panicked().map(Some)
    );
    assert_eq!(dx.wait_handle_async_load(task), panicked());
    // ほかの読み込みは続く。
    assert_eq!(dx.wait_handle_async_load(first), Ok(b"a".to_vec()));
    assert_eq!(dx.wait_handle_async_load(next), Ok(b"b".to_vec()));
    assert_eq!(dx.wait_handle_async_load(read(&dx, "c")), Ok(b"c".to_vec()));
}

#[test]
fn 途中で破棄すると取り消す() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["a", "d"]);
    let finished = Rc::default();
    let running = read(&dx, "a");
    let waiting = read(&dx, "b");
    let kept = read(&dx, "c");
    for task in [&running, &waiting, &kept] {
        record(&dx, task, &finished);
    }
    gate.wait_opened(1);
    // 進んでいる処理も、待たずに取り消す。
    drop(running);
    drop(waiting);
    assert_eq!(dx.async_load_num(), 1);
    assert_eq!(dx.check_handle_async_load(&kept), Ok(true));
    gate.release("a");
    process_task(&dx, &kept);
    // 始まっていなかった読み込みは、始まらない。
    assert_eq!(gate.opened(), ["a", "c"]);
    assert_eq!(names(&finished), ["c"]);

    // 作業スレッドの処理が終わった後、`process_message`を呼ぶ前に破棄する。
    let task = read(&dx, "e");
    record(&dx, &task, &finished);
    let next = read(&dx, "d");
    gate.wait_opened(4);
    drop(task);
    gate.release("d");
    process_task(&dx, &next);
    assert_eq!(gate.opened(), ["a", "c", "e", "d"]);
    assert_eq!(names(&finished), ["c"]);
    assert_eq!(dx.async_load_num(), 0);
}

#[test]
fn 終わったときに関数を呼ぶ() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["a"]);
    let finished = Rc::default();
    let task = read(&dx, "a");
    let count = Rc::new(Cell::new(0));
    // 設定し直すと、前の関数は、呼ばずに破棄する。
    dx.set_async_load_finish_callback(&task, {
        let count = Rc::clone(&count);
        move |_, _| count.set(count.get() + 1)
    })
    .unwrap();
    assert_eq!(Rc::strong_count(&count), 2);
    record(&dx, &task, &finished);
    assert_eq!(Rc::strong_count(&count), 1);
    dx.process_message().unwrap();
    assert!(names(&finished).is_empty());
    gate.release("a");
    process_task(&dx, &task);
    dx.process_message().unwrap();
    assert_eq!(names(&finished), ["a"]);
    // 終わった後に設定すると、すぐに呼ぶ。
    record(&dx, &task, &finished);
    assert_eq!(names(&finished), ["a", "a"]);
    assert_eq!(count.get(), 0);

    // 失敗したときも呼ぶ。待つ関数の中でも呼ぶ。
    let failed = read(&dx, "none");
    let is_error = Rc::new(Cell::new(false));
    dx.set_async_load_finish_callback(&failed, {
        let is_error = Rc::clone(&is_error);
        move |_, result| is_error.set(result.is_err())
    })
    .unwrap();
    assert!(!is_error.get());
    dx.wait_handle_async_load(failed).unwrap_err();
    assert!(is_error.get());
}

#[test]
fn 終わったときの関数の中でdxを使う() {
    let _lock = common::lock();
    let dx = init(1);
    let _gate = Gate::install(&dx, &[]);
    let next = Rc::new(RefCell::new(None));
    let task = read(&dx, "a");
    dx.set_async_load_finish_callback(&task, {
        let next = Rc::clone(&next);
        move |dx, _| {
            // 呼ばれる時点で、数には含まれない。
            assert_eq!(dx.async_load_num(), 0);
            let task = read(dx, "b");
            assert_eq!(dx.wait_handle_async_load(read(dx, "c")), Ok(b"c".to_vec()));
            next.replace(Some(task));
        }
    })
    .unwrap();
    process_task(&dx, &task);
    let next = next.take().unwrap();
    assert_eq!(dx.wait_handle_async_load(next), Ok(b"b".to_vec()));
}

#[test]
fn 終わったときの関数の中で同じ読み込みを扱う() {
    let _lock = common::lock();
    let dx = init(1);
    let _gate = Gate::install(&dx, &[]);
    let task = Rc::new(RefCell::new(Some(read(&dx, "a"))));
    let result = Rc::new(RefCell::new(None));
    dx.set_async_load_finish_callback(task.borrow().as_ref().unwrap(), {
        let (task, result) = (Rc::clone(&task), Rc::clone(&result));
        move |dx, _| {
            let task = task.take().unwrap();
            assert_eq!(dx.check_handle_async_load(&task), Ok(false));
            assert_eq!(dx.handle_async_load_result(&task), Ok(Some(&b"a".to_vec())));
            result.replace(Some(dx.wait_handle_async_load(task)));
        }
    })
    .unwrap();
    process_until(&dx, || result.borrow().is_some());
    assert_eq!(
        result.take(),
        Some(Err(Error::AsyncLoad(AsyncLoadError::Busy)))
    );
    assert_eq!(dx.async_load_num(), 0);
}

#[test]
fn 終わったときの関数がpanicしても続けられる() {
    let _lock = common::lock();
    let dx = init(1);
    let _gate = Gate::install(&dx, &[]);
    let task = read(&dx, "a");
    let next = read(&dx, "b");
    dx.set_async_load_finish_callback(&task, |_, _| panic!("関数"))
        .unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        process_until(&dx, || false);
    }));
    assert_eq!(*result.unwrap_err().downcast::<&str>().unwrap(), "関数");
    assert_eq!(dx.wait_handle_async_load(task), Ok(b"a".to_vec()));
    assert_eq!(dx.wait_handle_async_load(next), Ok(b"b".to_vec()));
    assert_eq!(dx.async_load_num(), 0);
}

#[test]
fn 終わったら破棄する() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["a"]);
    let finished = Rc::default();
    let task = read(&dx, "a");
    record(&dx, &task, &finished);
    assert_eq!(dx.set_async_load_finish_delete_flag(task), Ok(()));
    // 値を持っていなくても、読み込みは続く。
    assert_eq!(dx.async_load_num(), 1);
    gate.release("a");
    process_until(&dx, || dx.async_load_num() == 0);
    assert_eq!(names(&finished), ["a"]);

    // ハンドルなら、関数を呼んだ後に解放する。
    let load = dx.async_load();
    let graph = load.make_graph(4, 4);
    let num = Rc::new(Cell::new(None));
    dx.set_async_load_finish_callback(&graph, {
        let num = Rc::clone(&num);
        move |dx, _| num.set(Some(dx.handle_num(HandleType::Graph)))
    })
    .unwrap();
    dx.set_async_load_finish_delete_flag(graph).unwrap();
    assert_eq!(dx.wait_handle_async_load_all(), Ok(true));
    assert_eq!(num.get(), Some(1));
    assert_eq!(dx.handle_num(HandleType::Graph), 0);

    // すでに終わっていれば、すぐに解放する。
    let graph = load.make_graph(4, 4);
    process_task(&dx, &graph);
    assert_eq!(dx.handle_num(HandleType::Graph), 1);
    dx.set_async_load_finish_delete_flag(graph).unwrap();
    assert_eq!(dx.handle_num(HandleType::Graph), 0);
}

#[test]
fn すべての読み込みを待つ() {
    let _lock = common::lock();
    let dx = init(2);
    let gate = Gate::install(&dx, &["a"]);
    assert_eq!(dx.wait_handle_async_load_all(), Ok(true));
    let tasks = ["a", "none", "b"].map(|name| read(&dx, name));
    gate.wait_opened(3);
    let releaser = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        gate.release("a");
    });
    // 失敗した読み込みがあっても、すべて終わるまで待つ。
    assert_eq!(dx.wait_handle_async_load_all(), Ok(true));
    releaser.join().unwrap();
    assert_eq!(dx.async_load_num(), 0);
    for task in &tasks {
        assert_eq!(dx.check_handle_async_load(task), Ok(false));
    }
}

#[test]
fn すべての読み込みを待つ間に終了が決まると中断する() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["a"]);
    let task = read(&dx, "a");
    gate.wait_opened(1);
    let sender = common::post_later(&dx, Duration::from_millis(50), WM_CLOSE, 0);
    assert_eq!(dx.wait_handle_async_load_all(), Ok(false));
    sender.join().unwrap();
    assert_eq!(dx.check_handle_async_load(&task), Ok(true));
    assert_eq!(dx.async_load_num(), 1);
    // 1つずつなら、続けて待てる。
    gate.release("a");
    assert_eq!(dx.wait_handle_async_load(task), Ok(b"a".to_vec()));
}

#[test]
fn 時間がかかると残りを次のprocess_messageに回す() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["last"]);
    let tasks = ["a", "b", "c"].map(|name| read(&dx, name));
    for task in &tasks {
        // 組み立てに、目安の2ミリ秒より長い時間がかかるようにする。
        dx.set_async_load_finish_callback(task, |_, _| thread::sleep(Duration::from_millis(3)))
            .unwrap();
    }
    let last = read(&dx, "last");
    gate.wait_opened(4);
    for rest in [3, 2, 1] {
        dx.process_message().unwrap();
        assert_eq!(dx.async_load_num(), rest);
    }
    drop(last);
    gate.release("last");
}

#[test]
fn ウィンドウが前面になるのを待つ間も読み込みを終える() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["a"]);
    dx.process_message().unwrap();
    dx.set_always_run_flag(false);
    common::window::send(common::window::handle(&dx), WM_ACTIVATE, 0, 0);
    let task = read(&dx, "a");
    let activate = common::poster(&dx, WM_ACTIVATE, 1);
    // 読み込みが終わったときに、待つのを終わらせる。
    dx.set_async_load_finish_callback(&task, |_, _| activate())
        .unwrap();
    let releaser = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        gate.release("a");
    });
    assert_eq!(dx.process_message(), Ok(true));
    releaser.join().unwrap();
    assert_eq!(dx.check_handle_async_load(&task), Ok(false));
}

#[test]
fn 始めたときの設定とフォルダーで読み込む() {
    let _lock = common::lock();
    let (dir, other) = (TempDir::new(), TempDir::new());
    dir.write("name", "dir");
    other.write("name", "other");
    let _restore = RestoreDir::change(&dir.0);
    let dx = init(1);
    // 作業スレッドを止めておき、後の読み込みを待たせる。
    let gate = Gate::install(&dx, &["a"]);
    let blocked = read(&dx, "a");
    let by_gate = read(&dx, "name");
    gate.wait_opened(1);
    dx.change_stream_function(None);
    std::env::set_current_dir(&dir.0).unwrap();
    let by_default = read(&dx, "name");
    let missing = read(&dx, "missing");
    let opened = dx.async_load().file_read_open("name");
    std::env::set_current_dir(&other.0).unwrap();
    gate.release("a");
    assert_eq!(dx.wait_handle_async_load_all(), Ok(true));
    drop(blocked);
    assert_eq!(dx.wait_handle_async_load(by_gate), Ok(b"name".to_vec()));
    assert_eq!(dx.wait_handle_async_load(by_default), Ok(b"dir".to_vec()));
    let opened = dx.wait_handle_async_load(opened).unwrap();
    assert_eq!(opened.fully_load().unwrap(), b"dir");
    // エラーのパスは、フルパスになる。
    std::env::set_current_dir(&dir.0).unwrap();
    let expected = dx.convert_full_path("missing", None).unwrap();
    assert!(expected.is_absolute());
    assert_not_found(dx.wait_handle_async_load(missing), &expected);
}

#[test]
fn 別のdxの読み込みは使えない() {
    let _lock = common::lock();
    let dx = init(1);
    let _gate = Gate::install(&dx, &[]);
    let finished = read(&dx, "a");
    process_task(&dx, &finished);
    // 引数の間違いで、始まる前に失敗した読み込みも、同じように扱う。
    let failed = dx.async_load().load_sound_mem_base("a", 0);
    assert_eq!(dx.async_load_num(), 0);
    assert_eq!(dx.check_handle_async_load(&failed), Ok(false));
    let loading = read(&dx, "b");
    dx.end().unwrap();
    let dx = init(1);
    for task in [&finished, &loading] {
        assert_eq!(
            dx.check_handle_async_load(task),
            Err(Error::HandleOwnerMismatch)
        );
        assert_eq!(
            dx.handle_async_load_result(task),
            Err(Error::HandleOwnerMismatch)
        );
        assert_eq!(
            dx.set_async_load_finish_callback(task, |_, _| unreachable!()),
            Err(Error::HandleOwnerMismatch)
        );
    }
    assert_eq!(
        dx.set_async_load_finish_delete_flag(finished),
        Err(Error::HandleOwnerMismatch)
    );
    assert_eq!(
        dx.wait_handle_async_load(loading),
        Err(Error::HandleOwnerMismatch)
    );
    assert_eq!(
        dx.wait_handle_async_load(failed).map(drop),
        Err(Error::HandleOwnerMismatch)
    );
}

#[test]
fn 終了するときは進んでいる処理だけを待つ() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["a"]);
    let finished = Rc::default();
    let tasks = ["a", "b"].map(|name| read(&dx, name));
    let deleted = read(&dx, "c");
    for task in &tasks {
        record(&dx, task, &finished);
    }
    record(&dx, &deleted, &finished);
    dx.set_async_load_finish_delete_flag(deleted).unwrap();
    gate.wait_opened(1);
    let releaser = thread::spawn({
        let gate = Arc::clone(&gate);
        move || {
            // 次の処理が始まらないように、`end`が先に始まるまで待つ。
            thread::sleep(Duration::from_secs(1));
            gate.release("a");
        }
    });
    dx.end().unwrap();
    // 終わるまで待つので、もう止まっていない。作業スレッドも、読み込み方法を手放している。
    assert!(gate.max_running() == 1 && Arc::strong_count(&gate) <= 2);
    releaser.join().unwrap();
    assert_eq!(Arc::strong_count(&gate), 1);
    assert_eq!(gate.opened(), ["a"]);
    assert!(names(&finished).is_empty());
    // 終了した後に破棄しても、何も起きない。
    drop(tasks);
}

#[test]
fn 終了する関数は進んでいる処理が終わるまで戻らない() {
    #[derive(Default)]
    struct Slow {
        is_started: AtomicBool,
        is_finished: AtomicBool,
    }

    impl StreamFunction for Slow {
        fn open(&self, _: &Path) -> io::Result<Box<dyn Stream>> {
            self.is_started.store(true, Ordering::SeqCst);
            // ほかの終了処理より、十分に長い時間。ウィンドウがなければ、すぐに終わる。
            thread::sleep(Duration::from_millis(1500));
            self.is_finished.store(true, Ordering::SeqCst);
            Err(io::ErrorKind::NotFound.into())
        }

        fn current_dir(&self) -> io::Result<PathBuf> {
            std::env::current_dir()
        }

        fn find(&self, _: &Path) -> io::Result<FindIterator> {
            Ok(Box::new(std::iter::empty()))
        }
    }

    let _lock = common::lock();
    let builder = common::builder().not_win(true).not_draw(true);
    let dx = builder.async_load_thread_num(1).init().unwrap();
    let function = Arc::new(Slow::default());
    dx.change_stream_function(Some(function.clone()));
    let _task = read(&dx, "a");
    process_until(&dx, || function.is_started.load(Ordering::SeqCst));
    dx.end().unwrap();
    assert!(function.is_finished.load(Ordering::SeqCst));
}

/// 受け取っていない結果は、`AsyncLoadTask`が残っていても、`Dx`が終了するときに破棄する。
#[test]
fn 終了すると受け取っていない結果を破棄する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.write("a", b"a");
    let dx = init(1);
    let count = CountOpened::install(&dx);
    let tasks = [(); 2].map(|()| dx.async_load().file_read_open(&path));
    while count.load(Ordering::SeqCst) < 2 {
        thread::sleep(Duration::from_millis(1));
    }
    let marker = Rc::new(());
    let kept = Rc::clone(&marker);
    dx.set_async_load_finish_callback(&tasks[0], move |_, _| drop(kept))
        .unwrap();
    dx.end().unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 0);
    assert_eq!(Rc::strong_count(&marker), 1);
    drop(tasks);
}

/// 終了するときに破棄する値の`Drop`がpanicしても、終了処理を終える。
#[test]
fn 終了するときの破棄のpanicを報告する() {
    struct PanicOnDrop;
    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            panic!("破棄");
        }
    }

    let _lock = common::lock();
    let dx = init(1);
    let _gate = Gate::install(&dx, &[]);
    let task = read(&dx, "a");
    let value = PanicOnDrop;
    dx.set_async_load_finish_callback(&task, move |_, _| drop(value))
        .unwrap();
    dx.set_async_load_finish_delete_flag(task).unwrap();
    assert_eq!(
        dx.end(),
        Err(Error::CallbackPanicked {
            message: "破棄".to_owned()
        })
    );
}

/// 受け取っていない結果には、利用者の値が入っていることがある。
#[test]
fn 終了するときの結果の破棄のpanicを報告する() {
    struct PanicOnDrop(io::Cursor<Vec<u8>>);

    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            panic!("破棄");
        }
    }

    impl io::Read for PanicOnDrop {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl io::Seek for PanicOnDrop {
        fn seek(&mut self, position: io::SeekFrom) -> io::Result<u64> {
            self.0.seek(position)
        }
    }

    struct Open;

    impl StreamFunction for Open {
        fn open(&self, _: &Path) -> io::Result<Box<dyn Stream>> {
            Ok(Box::new(PanicOnDrop(io::Cursor::default())))
        }

        fn current_dir(&self) -> io::Result<PathBuf> {
            std::env::current_dir()
        }

        fn find(&self, _: &Path) -> io::Result<FindIterator> {
            unreachable!()
        }
    }

    let _lock = common::lock();
    let dx = init(1);
    dx.change_stream_function(Some(Arc::new(Open)));
    let _task = dx.async_load().file_read_open("a");
    // スレッドは1つなので、次の処理が始まれば、前の処理は終わっている。
    let gate = Gate::install(&dx, &["b"]);
    let _next = read(&dx, "b");
    gate.wait_opened(1);
    gate.release("b");
    assert_eq!(
        dx.end(),
        Err(Error::CallbackPanicked {
            message: "破棄".to_owned()
        })
    );
}

/// 始まっていない読み込みが、利用者の値の最後の参照を持っていることがある。
#[test]
fn 終了するときに捨てた読み込みの破棄のpanicを報告する() {
    struct PanicOnDrop;

    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            panic!("破棄");
        }
    }

    impl StreamFunction for PanicOnDrop {
        fn open(&self, _: &Path) -> io::Result<Box<dyn Stream>> {
            unreachable!()
        }

        fn current_dir(&self) -> io::Result<PathBuf> {
            std::env::current_dir()
        }

        fn find(&self, _: &Path) -> io::Result<FindIterator> {
            unreachable!()
        }
    }

    let _lock = common::lock();
    let dx = init(1);
    let hold = Hold::start(&dx);
    dx.change_stream_function(Some(Arc::new(PanicOnDrop)));
    let _task = read(&dx, "a");
    dx.change_stream_function(None);
    let _releaser = hold.release_later();
    assert_eq!(
        dx.end(),
        Err(Error::CallbackPanicked {
            message: "破棄".to_owned()
        })
    );
}

/// 始まる前に失敗した読み込みは、ほかの読み込みに影響しない。
#[test]
fn 始まる前に失敗した読み込みを破棄しても影響しない() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["a"]);
    let first = read(&dx, "a");
    let finished = Rc::default();
    record(&dx, &first, &finished);
    let failed = dx.async_load().load_sound_mem_base("b", 0);
    assert_eq!(dx.check_handle_async_load(&failed), Ok(false));
    dx.set_async_load_finish_delete_flag(failed).unwrap();
    drop(dx.async_load().load_sound_mem_base("b", 0));
    gate.release("a");
    process_task(&dx, &first);
    assert_eq!(names(&finished), ["a"]);
    assert_eq!(dx.wait_handle_async_load(first), Ok(b"a".to_vec()));
}

#[test]
fn 始める関数はすぐに戻る() {
    let _lock = common::lock();
    let dx = init(1);
    let gate = Gate::install(&dx, &["a", "b"]);
    let load = dx.async_load();
    // 止まっているファイルでも、始める関数は待たない。
    let _graph = load.load_graph("a");
    let _sound = load.load_sound_mem("b");
    assert_eq!(dx.async_load_num(), 2);
    assert!(format!("{_graph:?}").contains("is_loading: true"));
    gate.release("a");
    gate.release("b");
}
