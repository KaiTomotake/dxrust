//! 読み込みの処理を実行する作業スレッド。

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread::{self, JoinHandle},
    time::Duration,
};

use windows::Win32::System::Threading::{
    GetCurrentThread,
    SetThreadPriority,
    THREAD_PRIORITY_BELOW_NORMAL,
};

use crate::{com::Com, error::OsError};

/// 使うスレッドの最大の数。原典と同じ。
pub(super) const MAX_THREAD_NUM: usize = 32;

/// 読み込みの番号。始めた順に増える。
pub(super) type LoadId = u64;

/// スレッドで使えるCOM。初期化できなければ、その原因。
pub(super) type ThreadCom = Result<Rc<Com>, OsError>;

/// 作業スレッドで行う処理。結果は、処理が自分で保存する。
pub(super) type Job = Box<dyn FnOnce(&ThreadCom) + Send>;

/// 作業スレッドの集まり。スレッドは、必要になったときに作る。
pub(super) struct Pool {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    /// 処理が増えたか、スレッドの数の上限が変わった。
    changed: Condvar,
    /// 処理が1つ終わった。
    finished: Condvar,
}

#[derive(Default)]
struct Queue {
    waiting: BTreeMap<LoadId, Job>,
    running: BTreeSet<LoadId>,
    /// 処理が終わり、`Dx`のスレッドでの仕上げを待つもの。終わった順に並ぶ。
    finished: VecDeque<LoadId>,
    thread_num: usize,
    max_thread_num: usize,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 上限が下がるまで、始めた順に処理を実行する。
    fn run(&self) {
        // SAFETY: 疑似ハンドルは、このスレッドを指し、いつでも有効である。
        // 下げられなくても、読み込みはできる。
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
        let com = Com::initialize_multithreaded();
        let mut queue = self.lock();
        while queue.thread_num <= queue.max_thread_num {
            let Some((id, job)) = queue.waiting.pop_first() else {
                queue = (self.changed.wait(queue)).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            queue.running.insert(id);
            drop(queue);
            run_job(job, &com);
            queue = self.lock();
            queue.running.remove(&id);
            queue.finished.push_back(id);
            self.finished.notify_all();
        }
        queue.thread_num -= 1;
    }
}

/// `job`を実行する。処理が持つ、利用者の値の破棄がpanicしても、巻き戻しを止める。
pub(super) fn run_job(job: Job, com: &ThreadCom) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| job(com))) {
        // ペイロードの`Drop`もpanicしうるため、破棄せずに手放す。
        std::mem::forget(payload);
    }
}

impl Pool {
    pub(super) fn new(max_thread_num: usize) -> Self {
        let shared = Shared::default();
        shared.lock().max_thread_num = max_thread_num;
        Self {
            shared: Arc::new(shared),
            threads: Vec::new(),
        }
    }

    pub(super) fn set_max_thread_num(&mut self, max_thread_num: usize) {
        self.shared.lock().max_thread_num = max_thread_num;
        self.shared.changed.notify_all();
        // 作れなくても、今あるスレッドで続けられる。
        let _ = self.spawn_threads();
    }

    /// 処理を加える。
    ///
    /// スレッドを1つも作れなければ`Error`を返す。処理は残るので、`take`で取り出し、`Pool`の借用を手放してから破棄する。
    /// 処理は利用者の値を持つことがあり、その`Drop`がここを再び使うことがあるため。
    pub(super) fn push(&mut self, id: LoadId, job: Job) -> Result<(), OsError> {
        self.shared.lock().waiting.insert(id, job);
        let result = self.spawn_threads();
        if result.is_err() && self.shared.lock().thread_num == 0 {
            return result;
        }
        self.shared.changed.notify_one();
        Ok(())
    }

    /// 作業スレッドですることがなく、仕上げだけを待つものを加える。
    pub(super) fn push_finished(&self, id: LoadId) {
        self.shared.lock().finished.push_back(id);
    }

    /// 待っている処理の数だけスレッドが空くように、上限まで作る。
    fn spawn_threads(&mut self) -> Result<(), OsError> {
        self.threads.retain(|thread| !thread.is_finished());
        loop {
            {
                let mut queue = self.shared.lock();
                let idle = queue.thread_num - queue.running.len();
                if queue.thread_num >= queue.max_thread_num || idle >= queue.waiting.len() {
                    return Ok(());
                }
                queue.thread_num += 1;
            }
            let shared = Arc::clone(&self.shared);
            let thread = thread::Builder::new()
                .name("dxrust-async-load".to_owned())
                .spawn(move || shared.run());
            match thread {
                Ok(thread) => self.threads.push(thread),
                Err(error) => {
                    self.shared.lock().thread_num -= 1;
                    return Err(OsError::from_io("CreateThread", &error));
                }
            }
        }
    }

    /// まだ始まっていない処理を取り出す。
    pub(super) fn take(&self, id: LoadId) -> Option<Job> {
        self.shared.lock().waiting.remove(&id)
    }

    /// 終わっていて`is_ready`が`true`を返す、最初のものを取り出す。
    pub(super) fn pop_finished(&self, is_ready: impl Fn(LoadId) -> bool) -> Option<LoadId> {
        let finished = &mut self.shared.lock().finished;
        let index = finished.iter().position(|&id| is_ready(id))?;
        finished.remove(index)
    }

    pub(super) fn waiter(&self) -> Waiter {
        Waiter(Arc::clone(&self.shared))
    }

    /// まだ始まっていない処理を捨て、動いている処理が終わるのを待つ。捨てた処理を返す。
    pub(super) fn shut_down(&mut self) -> Vec<Job> {
        let jobs = {
            let mut queue = self.shared.lock();
            queue.max_thread_num = 0;
            std::mem::take(&mut queue.waiting)
        };
        self.shared.changed.notify_all();
        for thread in self.threads.drain(..) {
            // `run`は、処理のpanicを止めるので、失敗しない。
            let _ = thread.join();
        }
        jobs.into_values().collect()
    }
}

/// 処理が終わるのを待つための値。待つ間に、`Pool`を借りたままにしないように分ける。
pub(super) struct Waiter(Arc<Shared>);

impl Waiter {
    /// `id`の処理が動いていれば、終わるまで待つ。終わったものの一覧からも取り除く。
    pub(super) fn wait(&self, id: LoadId) {
        let queue = self.0.lock();
        let mut queue = (self.0.finished)
            .wait_while(queue, |queue| queue.running.contains(&id))
            .unwrap_or_else(PoisonError::into_inner);
        queue.finished.retain(|&finished| finished != id);
    }

    /// 終わっていて`is_ready`が`true`を返すものができるか、`time_out`が過ぎるまで待つ。
    pub(super) fn wait_any(&self, time_out: Duration, is_ready: impl Fn(LoadId) -> bool) {
        let queue = self.0.lock();
        // 時間が過ぎたかは、区別しない。
        let _ = (self.0.finished).wait_timeout_while(queue, time_out, |queue| {
            !queue.finished.iter().any(|&id| is_ready(id))
        });
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc,
        },
        time::Instant,
    };

    use super::*;

    const TIME_OUT: Duration = Duration::from_secs(30);

    fn wait_until(mut condition: impl FnMut() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < TIME_OUT, "時間切れ");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// `gate`を受け取るまで終わらず、始まったことを`started`で伝える処理。
    fn blocked(
        id: LoadId,
        started: &mpsc::Sender<LoadId>,
        gate: &Arc<Mutex<mpsc::Receiver<()>>>,
    ) -> Job {
        let (started, gate) = (started.clone(), Arc::clone(gate));
        Box::new(move |_| {
            started.send(id).unwrap();
            // 複数の処理が同時に待てるように、ロックを持ったまま待たない。
            while gate.lock().unwrap().try_recv().is_err() {
                thread::sleep(Duration::from_millis(1));
            }
        })
    }

    #[test]
    fn 上限の数まで同時に始めた順に実行する() {
        let (started, starts) = mpsc::channel();
        let (open, gate) = mpsc::channel();
        let gate = Arc::new(Mutex::new(gate));
        let mut pool = Pool::new(2);
        for id in 0..5 {
            pool.push(id, blocked(id, &started, &gate)).unwrap();
        }
        let mut first = [0; 2].map(|_| starts.recv_timeout(TIME_OUT).unwrap());
        first.sort_unstable();
        assert_eq!(first, [0, 1]);
        // 2つが動いている間は、3つ目を始めない。
        assert!(starts.recv_timeout(Duration::from_millis(50)).is_err());
        assert_eq!(pool.shared.lock().thread_num, 2);
        open.send(()).unwrap();
        assert_eq!(starts.recv_timeout(TIME_OUT), Ok(2));

        // 増やすと、待っている処理をすぐに始める。
        pool.set_max_thread_num(4);
        let mut next = [0; 2].map(|_| starts.recv_timeout(TIME_OUT).unwrap());
        next.sort_unstable();
        assert_eq!(next, [3, 4]);

        // 減らすと、終わったスレッドから消える。
        pool.set_max_thread_num(1);
        for _ in 0..4 {
            open.send(()).unwrap();
        }
        wait_until(|| pool.shared.lock().thread_num == 1);
        pool.push(5, blocked(5, &started, &gate)).unwrap();
        pool.push(6, blocked(6, &started, &gate)).unwrap();
        assert_eq!(starts.recv_timeout(TIME_OUT), Ok(5));
        assert!(starts.recv_timeout(Duration::from_millis(50)).is_err());
        open.send(()).unwrap();
        assert_eq!(starts.recv_timeout(TIME_OUT), Ok(6));
        open.send(()).unwrap();
        pool.waiter().wait(6);
        assert_eq!(pool.pop_finished(|id| id == 6), None);
        assert!(pool.pop_finished(|id| id == 5).is_some());
    }

    #[test]
    fn 終わった順に取り出す() {
        let mut pool = Pool::new(1);
        for id in 0..3 {
            pool.push(id, Box::new(|_| ())).unwrap();
        }
        wait_until(|| pool.shared.lock().finished.len() == 3);
        pool.push_finished(9);
        assert_eq!(pool.pop_finished(|id| id != 0), Some(1));
        assert_eq!(pool.pop_finished(|_| true), Some(0));
        assert_eq!(pool.pop_finished(|_| true), Some(2));
        assert_eq!(pool.pop_finished(|_| true), Some(9));
        assert_eq!(pool.pop_finished(|_| true), None);
    }

    #[test]
    fn 取り出せるものができるまで待つ() {
        let mut pool = Pool::new(1);
        pool.push_finished(3);
        let wait = |pool: &Pool, time_out, ready| {
            let start = Instant::now();
            pool.waiter().wait_any(time_out, |id| id == ready);
            start.elapsed()
        };
        // すでにあれば、待たない。
        assert!(wait(&pool, TIME_OUT, 3) < TIME_OUT);
        // 取り出せないものだけなら、時間が過ぎるまで待つ。
        let short = Duration::from_millis(50);
        assert!(wait(&pool, short, 0) >= short);
        let job = |_: &ThreadCom| thread::sleep(Duration::from_millis(50));
        pool.push(0, Box::new(job)).unwrap();
        assert!(wait(&pool, TIME_OUT, 0) < TIME_OUT);
        assert_eq!(pool.pop_finished(|id| id == 0), Some(0));
    }

    #[test]
    fn panicした後も次の処理を続ける() {
        struct PanicOnDrop;
        impl Drop for PanicOnDrop {
            fn drop(&mut self) {
                panic!("破棄");
            }
        }

        let mut pool = Pool::new(1);
        pool.push(0, Box::new(|_| std::panic::panic_any(PanicOnDrop)))
            .unwrap();
        pool.push(1, Box::new(|_| ())).unwrap();
        wait_until(|| pool.shared.lock().finished.len() == 2);
        assert_eq!(pool.shared.lock().thread_num, 1);
    }

    #[test]
    fn 終了処理は動いている処理だけを待つ() {
        let (started, starts) = mpsc::channel();
        let count = Arc::new(AtomicUsize::new(0));
        let mut pool = Pool::new(1);
        for id in 0..3 {
            let (started, count) = (started.clone(), Arc::clone(&count));
            let shared = Arc::clone(&pool.shared);
            let job = move |_: &ThreadCom| {
                started.send(id).unwrap();
                // 終了処理が始まってから終わる。
                wait_until(|| shared.lock().max_thread_num == 0);
                thread::sleep(Duration::from_millis(50));
                count.fetch_add(1, Ordering::Relaxed);
            };
            pool.push(id, Box::new(job)).unwrap();
        }
        assert_eq!(starts.recv_timeout(TIME_OUT), Ok(0));
        assert_eq!(pool.shut_down().len(), 2);
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert_eq!(pool.shared.lock().thread_num, 0);
    }

    #[test]
    fn 作業スレッドでcomを使える() {
        let mut pool = Pool::new(1);
        let (sender, receiver) = mpsc::channel();
        pool.push(0, Box::new(move |com| sender.send(com.is_ok()).unwrap()))
            .unwrap();
        assert_eq!(receiver.recv_timeout(TIME_OUT), Ok(true));
    }
}
