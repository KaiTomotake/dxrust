//! 非同期読み込み。
//!
//! 時間のかかる処理は作業スレッド(`pool.rs`)で行い、別のスレッドに送れる中間の値を作る。ハンドルは、
//! `Dx`のスレッドで組み立てる。分野ごとの読み込みは、それぞれの分野のファイルに`impl AsyncLoad`で書く。

mod pool;

use std::{
    any::Any,
    cell::{OnceCell, RefCell},
    collections::BTreeMap,
    fmt,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    rc::{Rc, Weak},
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use dxrust_core::{Error as CoreError, FileRead};

use self::pool::{Job, LoadId, MAX_THREAD_NUM, Pool, ThreadCom, run_job};
use crate::{
    Dx,
    DxBuilder,
    Error,
    app::Inner,
    callback::{PanicStore, panic_message},
    error::OsError,
    instance::InstanceId,
    loader::Loader,
};

/// 1回の`process_message`で、組み立てに使う時間の目安。原典と同じ。
const PROCESS_TIME: Duration = Duration::from_millis(2);

/// すべての読み込みを待つ間に、次にメッセージを処理するまでの最長の時間。
const WAIT_INTERVAL: Duration = Duration::from_millis(5);

/// 非同期読み込みで起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AsyncLoadError {
    /// 別のスレッドでの読み込みの途中で、panicしました。
    ///
    /// 利用者の[`StreamFunction`](crate::StreamFunction)や[`UserGraphLoadFunction`](crate::UserGraphLoadFunction)が
    /// panicしたときに起きます。
    #[error("非同期読み込みがpanicしました: {message}")]
    Panicked {
        /// panicのメッセージ。文字列でない場合は、その旨を表す文です。
        message: String,
    },
    /// 読み込みのためのスレッドを作れません。
    #[error("非同期読み込みのためのスレッドを作れません")]
    CreateThread(#[source] OsError),
    /// 読み込みを終える処理の途中です。
    ///
    /// [`Dx::set_async_load_finish_callback`]の関数の中で、同じ読み込みを[`Dx::wait_handle_async_load`]に渡すと起きます。
    /// 終わるのを待つ関数は、始まっていない読み込みを、呼び出したスレッドで行います。その途中で呼ばれた
    /// [`Dx::set_hook_win_proc`]などの関数の中で、処理中の読み込みが終わらないと進められないものを待ったときも同じです。
    /// 処理中の読み込みそのもの、同じ画像などを変える後の読み込み、すべての読み込みが当たります。
    #[error("非同期読み込みを終える処理の途中です")]
    Busy,
}

/// 初期化前の設定。
#[derive(Debug, Clone, Default)]
pub(crate) struct AsyncLoadConfig {
    /// `None`なら、CPUの数から決める。
    thread_num: Option<usize>,
}

impl AsyncLoadConfig {
    pub(crate) fn validate(&self) -> Result<(), Error> {
        self.thread_num.map_or(Ok(()), check_thread_num)
    }
}

fn check_thread_num(thread_num: usize) -> Result<(), Error> {
    if (1..=MAX_THREAD_NUM).contains(&thread_num) {
        Ok(())
    } else {
        Err(CoreError::invalid_argument("thread_num", "1から32までにしてください").into())
    }
}

/// 既定のスレッドの数。`Dx`のスレッドのために、CPUを1つ空ける。原典と同じ。
fn default_thread_num() -> usize {
    let cpu_num = thread::available_parallelism().map_or(1, usize::from);
    (cpu_num - 1).clamp(1, MAX_THREAD_NUM)
}

/// 組み立てで内容を変える資源を区別する値。
///
/// 組み立ての処理が持つ資源のアドレスを使うので、組み立てるまで、ほかの資源と重ならない。
pub(crate) type OrderKey = *const ();

/// 終わっていない読み込みの一覧。`AsyncLoadTask`は`Dx`より後に破棄されることがあるため、共有する。
pub(crate) struct AsyncLoadState {
    pool: RefCell<Pool>,
    loads: RefCell<Loads>,
    /// 待つ関数が、`Dx`のスレッドで処理を行っている読み込み。
    running_here: RefCell<Vec<LoadId>>,
}

#[derive(Default)]
struct Loads {
    next_id: LoadId,
    entries: BTreeMap<LoadId, Entry>,
}

struct Entry {
    load: Weak<dyn AnyLoad>,
    /// `AsyncLoadTask`の代わりに、終わるまで持ち続ける値。
    kept: Option<Rc<dyn AnyLoad>>,
    /// 組み立てが変える資源。同じ資源を変える読み込みは、始めた順に組み立てる。
    order: Vec<OrderKey>,
}

impl AsyncLoadState {
    pub(crate) fn new(config: &AsyncLoadConfig) -> Rc<Self> {
        let thread_num = config.thread_num.unwrap_or_else(default_thread_num);
        Rc::new(Self {
            pool: RefCell::new(Pool::new(thread_num)),
            loads: RefCell::default(),
            running_here: RefCell::default(),
        })
    }

    /// `id`と、それより先に組み立てる必要がある読み込みを、組み立てる順に返す。
    fn ids_in_order(&self, id: LoadId) -> Vec<LoadId> {
        let entries = &self.loads.borrow().entries;
        let mut order = match entries.get(&id) {
            Some(entry) => entry.order.clone(),
            None => Vec::new(),
        };
        let mut ids = vec![id];
        if !order.is_empty() {
            for (&id, entry) in entries.range(..id).rev() {
                if entry.order.iter().any(|key| order.contains(key)) {
                    order.extend(&entry.order);
                    ids.push(id);
                }
            }
        }
        ids.reverse();
        ids
    }

    /// 作業スレッドでの処理が終わり、組み立てられる読み込みを1つ取り出す。
    fn pop_finished(&self) -> Option<LoadId> {
        (self.pool.borrow()).pop_finished(|id| self.is_first(id))
    }

    /// 先に組み立てる必要がある読み込みがないか。
    fn is_first(&self, id: LoadId) -> bool {
        self.ids_in_order(id).len() == 1
    }

    /// 終わっていない読み込みとして数えるのをやめ、その値を返す。すでに破棄されていれば`None`を返す。
    fn remove(&self, id: LoadId) -> Option<Rc<dyn AnyLoad>> {
        let Entry { load, kept, .. } = self.loads.borrow_mut().entries.remove(&id)?;
        kept.or_else(|| load.upgrade())
    }

    /// 終わっていなければ、取り消す。
    fn cancel(&self, id: LoadId) {
        let removed = self.loads.borrow_mut().entries.remove(&id);
        let job = self.pool.borrow().take(id);
        // どちらも利用者の値を持つことがあるため、借用を手放してから破棄する。
        drop(removed);
        drop(job);
    }

    /// 動いている処理を待ち、残りを取り消す。
    pub(crate) fn shut_down(&self, panics: &PanicStore) {
        let jobs = self.pool.borrow_mut().shut_down();
        for job in jobs {
            panics.catch(|| drop(job));
        }
        let entries = std::mem::take(&mut self.loads.borrow_mut().entries);
        for Entry { load, kept, .. } in entries.into_values() {
            // `AsyncLoadTask`が残っていても、作業スレッドでの処理の結果は、COMを終了する前に破棄する。
            // 結果には、`Movie`になる前のMedia Foundationのオブジェクトのように、COMを保持しないものがある。
            if let Some(load) = load.upgrade() {
                panics.catch(|| load.discard_finish());
                panics.catch(|| load.discard_callback());
            }
            panics.catch(|| drop(kept));
        }
    }
}

/// 読み込んだものの型によらずに扱う、1つの読み込み。
trait AnyLoad {
    /// 作業スレッドでの処理の結果から、`Dx`のスレッドで組み立て、終わったことを伝える。
    fn complete(&self, dx: &Dx);

    /// 組み立てる処理を、作業スレッドでの処理の結果とともに破棄する。
    fn discard_finish(&self);

    /// 終わったときに呼ぶ関数を破棄する。
    fn discard_callback(&self);
}

type FinishFn<T> = Box<dyn FnOnce(&Dx) -> Result<T, Error>>;
type Callback<T> = Box<dyn FnOnce(&Dx, Result<&T, &Error>)>;

struct Load<T> {
    owner: InstanceId,
    /// 組み立てる処理。始めると`None`になる。
    finish: RefCell<Option<FinishFn<T>>>,
    result: OnceCell<Result<T, Error>>,
    callback: RefCell<Option<Callback<T>>>,
}

impl<T> Load<T> {
    fn result(&self) -> Option<Result<&T, &Error>> {
        self.result.get().map(Result::as_ref)
    }
}

impl<T> AnyLoad for Load<T> {
    fn complete(&self, dx: &Dx) {
        let Some(finish) = self.finish.take() else {
            return;
        };
        let result = self.result.get_or_init(|| finish(dx)).as_ref();
        let callback = self.callback.take();
        if let Some(callback) = callback {
            callback(dx, result);
        }
    }

    fn discard_finish(&self) {
        drop(self.finish.take());
    }

    fn discard_callback(&self) {
        drop(self.callback.take());
    }
}

/// 作業スレッドでの処理の結果。
struct Outcome<I> {
    result: Result<I, Error>,
    logs: Vec<String>,
}

/// 作業スレッドから結果を受け取る場所。
type Slot<I> = Arc<Mutex<Option<Outcome<I>>>>;

fn run_work<I>(
    com: &ThreadCom,
    work: impl FnOnce(&Loader) -> Result<I, Error>,
    settings: crate::loader::LoadSettings,
) -> Outcome<I> {
    let com = match com {
        Ok(com) => Rc::clone(com),
        Err(error) => {
            return Outcome {
                result: Err(Error::Com(error.clone())),
                logs: Vec::new(),
            };
        }
    };
    let loader = Loader::new(settings, com);
    let result = work(&loader);
    let logs = loader.take_logs();
    Outcome { result, logs }
}

fn panicked<I>(payload: Box<dyn Any + Send>) -> Outcome<I> {
    let message = panic_message(payload.as_ref());
    // ペイロードの`Drop`もpanicしうるため、破棄せずに手放す。
    std::mem::forget(payload);
    Outcome {
        result: Err(AsyncLoadError::Panicked { message }.into()),
        logs: Vec::new(),
    }
}

/// 別のスレッドで進む読み込みです。[`Dx::async_load`]の関数が返します。
///
/// 終わったかは[`Dx::check_handle_async_load`]で調べ、結果は[`Dx::handle_async_load_result`]か
/// [`Dx::wait_handle_async_load`]で受け取ります。
///
/// 終わる前に破棄すると、読み込みを取り消します。すでに別のスレッドで進んでいる処理は、待たずに、結果だけを捨てます。
/// 破棄した後も続けるには、[`Dx::set_async_load_finish_delete_flag`]に渡します。
#[must_use = "破棄すると、読み込みを取り消します"]
pub struct AsyncLoadTask<T> {
    load: Rc<Load<T>>,
    guard: CancelGuard,
}

impl<T> AsyncLoadTask<T> {
    fn check_owner(&self, inner: &Inner) -> Result<(), Error> {
        if self.load.owner == inner.id() {
            Ok(())
        } else {
            Err(Error::HandleOwnerMismatch)
        }
    }
}

impl<T> fmt::Debug for AsyncLoadTask<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AsyncLoadTask")
            .field("is_loading", &self.load.result.get().is_none())
            .finish_non_exhaustive()
    }
}

/// 破棄すると、終わっていない読み込みを取り消す。
struct CancelGuard {
    /// `None`なら、取り消さない。
    state: Option<Rc<AsyncLoadState>>,
    id: LoadId,
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        if let Some(state) = &self.state {
            state.cancel(self.id);
        }
    }
}

/// 別のスレッドで読み込む関数の集まりです。[`Dx::async_load`]が返します。
///
/// [`Dx`]と同じ名前の関数を呼ぶと、すぐに戻り、読み込みを表す[`AsyncLoadTask`]を返します。
/// 読み込みに使う設定([`Dx::change_stream_function`]や[`Dx::set_create_sound_data_type`]など)は、呼んだときのものを使います。
/// ただし、[`Dx::change_stream_function`]に渡した読み込み方法の中で[`Dx::stream_function`]の値を使うときは、
/// ファイルを開くときのDXアーカイブの設定になります。
///
/// # 読み込みの進み方
///
/// ファイルの読み取り、復号、変換は、別のスレッドで、呼んだ順に行います。最後に、[`Dx::process_message`]の中で、
/// 画像などのハンドルを作ります。そのため、[`Dx::process_message`]か、終わるのを待つ関数を呼ばない限り、読み込みは終わりません。
/// 1回の[`Dx::process_message`]では、約2ミリ秒を過ぎると、残りを次の回に回します。
///
/// 次の関数は、処理のほとんどがハンドルを作ることなので、すべてを[`Dx::process_message`]の中で行います。
/// ほかの読み込みと同じ書き方で、1回のフレームに処理が集中しないようにするために使います。
/// 大きなモデルの完全な複製には時間がかかり、その間は[`Dx::process_message`]が戻りません。
///
/// - [`create_font_to_handle`](Self::create_font_to_handle)
/// - [`create_shader_constant_buffer`](Self::create_shader_constant_buffer)
/// - [`duplicate_model`](Self::duplicate_model)、[`create_clone_model`](Self::create_clone_model)
///
/// [`Dx`]が終了するときは、始まっていない読み込みを取り消し、進んでいる処理が終わるのを待ちます。
/// 別のスレッドで動く利用者の関数の中で、[`Dx`]のスレッドからの合図を待たないでください。終了が止まることがあります。
///
/// # エラー
///
/// 読み込みの失敗は、引数の間違いも含めて、読み込みの結果として返します。種類は、[`Dx`]の同じ名前の関数と同じです。
/// 加えて、次のエラーになることがあります。
///
/// - 別のスレッドで動く、利用者の関数がpanicしたときは[`AsyncLoadError::Panicked`]。
/// - スレッドを作れないときは[`AsyncLoadError::CreateThread`]。
///
/// ファイルを開けないときのエラーのパスは、フルパスになります。呼んだ後にカレントディレクトリが変わっても、
/// 同じファイルを読むためです。[`Dx::change_stream_function`]で変えた読み込み方法には、渡されたパスをそのまま渡します。
///
/// 組み立てるときにグラフィックスデバイスが失われていれば、結果は
/// [`GraphicsError::DeviceLost`](crate::GraphicsError::DeviceLost)になります。もう一度読み込んでください。
///
/// # 通信
///
/// 通信の関数は、もともと待たずに戻るため、ここにはありません。接続には[`Dx::connect_net_work_async`]を使います。
///
/// ```no_run
/// use dxrust::Dx;
///
/// # fn example(dx: &Dx) -> Result<(), dxrust::Error> {
/// let load = dx.async_load();
/// let player = load.load_graph("player.png");
/// let music = load.load_sound_mem("stage.ogg");
///
/// // 読み込む間も、画面を更新し続ける。
/// while dx.async_load_num() > 0 && dx.process_message()? {
///     dx.clear_draw_screen()?;
///     dx.draw_string(0, 0, "読み込み中", dxrust::get_color(255, 255, 255))?;
///     dx.screen_flip()?;
/// }
/// let player = dx.wait_handle_async_load(player)?;
/// let music = dx.wait_handle_async_load(music)?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Copy)]
pub struct AsyncLoad<'a> {
    pub(crate) dx: &'a Dx,
}

impl fmt::Debug for AsyncLoad<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AsyncLoad").finish_non_exhaustive()
    }
}

impl AsyncLoad<'_> {
    /// 読み込みを始める。
    ///
    /// `prepared`は、`Dx`のスレッドで集めた値。`Err`なら、すぐに失敗で終わる。`work`は作業スレッドで、`finish`は
    /// `Dx`のスレッドで行う。
    pub(crate) fn start<P, I, T>(
        &self,
        prepared: Result<P, Error>,
        work: impl FnOnce(&Loader, P) -> Result<I, Error> + Send + 'static,
        finish: impl FnOnce(&Dx, I) -> Result<T, Error> + 'static,
    ) -> AsyncLoadTask<T>
    where
        P: Send + 'static,
        I: Send + 'static,
        T: 'static,
    {
        self.start_in_order(prepared, Vec::new(), work, finish)
    }

    /// `start`と同じ。ただし、`order`の資源のどれかが同じ読み込みは、始めた順に組み立てる。
    pub(crate) fn start_in_order<P, I, T>(
        &self,
        prepared: Result<P, Error>,
        order: Vec<OrderKey>,
        work: impl FnOnce(&Loader, P) -> Result<I, Error> + Send + 'static,
        finish: impl FnOnce(&Dx, I) -> Result<T, Error> + 'static,
    ) -> AsyncLoadTask<T>
    where
        P: Send + 'static,
        I: Send + 'static,
        T: 'static,
    {
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => return self.failed(error),
        };
        let settings = self.dx.load_settings();
        let slot = Slot::<I>::default();
        let job = {
            let slot = Arc::clone(&slot);
            Box::new(move |com: &ThreadCom| {
                // 処理が持つ値の破棄も、この中で行う。
                let work = |loader: &Loader| work(loader, prepared);
                let outcome = catch_unwind(AssertUnwindSafe(|| run_work(com, work, settings)))
                    .unwrap_or_else(panicked);
                *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(outcome);
            })
        };
        let finish = move |dx: &Dx| {
            let outcome = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
            // 結果がないのは、捕捉したpanicを保存する前に、もう一度panicしたときだけ。
            let Outcome { result, logs } = outcome.unwrap_or_else(|| {
                let message = "panicした後の処理が、もう一度panicしました".to_owned();
                Outcome {
                    result: Err(AsyncLoadError::Panicked { message }.into()),
                    logs: Vec::new(),
                }
            });
            dx.write_logs(logs);
            finish(dx, result?)
        };
        self.add(Some(job), order, Box::new(finish))
    }

    /// 作業スレッドを使わず、`finish`を`process_message`の中で行う。
    pub(crate) fn defer<T: 'static>(
        &self,
        finish: impl FnOnce(&Dx) -> Result<T, Error> + 'static,
    ) -> AsyncLoadTask<T> {
        self.add(None, Vec::new(), Box::new(finish))
    }

    /// 失敗で終わった読み込みを返す。
    fn failed<T>(&self, error: Error) -> AsyncLoadTask<T> {
        AsyncLoadTask {
            load: Rc::new(Load {
                owner: self.dx.enter().id(),
                finish: RefCell::default(),
                result: OnceCell::from(Err(error)),
                callback: RefCell::default(),
            }),
            guard: CancelGuard { state: None, id: 0 },
        }
    }

    fn add<T: 'static>(
        &self,
        job: Option<Job>,
        order: Vec<OrderKey>,
        finish: FinishFn<T>,
    ) -> AsyncLoadTask<T> {
        let inner = self.dx.enter();
        let state = &inner.async_load;
        let load = Rc::new(Load {
            owner: inner.id(),
            finish: RefCell::new(Some(finish)),
            result: OnceCell::new(),
            callback: RefCell::default(),
        });
        let id = {
            let mut loads = state.loads.borrow_mut();
            let id = loads.next_id;
            loads.next_id += 1;
            let any: Rc<dyn AnyLoad> = Rc::<Load<T>>::clone(&load);
            let entry = Entry {
                load: Rc::downgrade(&any),
                kept: None,
                order,
            };
            loads.entries.insert(id, entry);
            id
        };
        let guard = CancelGuard {
            state: Some(Rc::clone(state)),
            id,
        };
        let pushed = match job {
            Some(job) => state.pool.borrow_mut().push(id, job),
            None => {
                state.pool.borrow().push_finished(id);
                Ok(())
            }
        };
        // 失敗したときは、`guard`の破棄が、加えた処理を取り除く。
        match pushed {
            Ok(()) => AsyncLoadTask { load, guard },
            Err(error) => self.failed(AsyncLoadError::CreateThread(error).into()),
        }
    }
}

/// ファイルの読み込みです。
impl AsyncLoad<'_> {
    /// [`Dx::file_read_open`]の、別のスレッドで行う版です。
    ///
    /// 返された[`FileRead`]から別のスレッドで読むには、[`FileRead::read_async`]を使います。
    pub fn file_read_open(&self, path: impl AsRef<Path>) -> AsyncLoadTask<FileRead> {
        let path = self.dx.async_load_path(path.as_ref());
        self.start(
            Ok(path),
            |loader, path| loader.file_read_open(&path),
            |_, file| Ok(file),
        )
    }

    /// [`Dx::file_read_fully_load`]の、別のスレッドで行う版です。
    pub fn file_read_fully_load(&self, path: impl AsRef<Path>) -> AsyncLoadTask<Vec<u8>> {
        let path = self.dx.async_load_path(path.as_ref());
        self.start(
            Ok(path),
            |loader, path| loader.file_read_fully_load(&path),
            |_, data| Ok(data),
        )
    }
}

impl DxBuilder {
    /// 非同期読み込みで同時に使うスレッドの数を設定します。[`Dx::set_async_load_thread_num`]を参照してください。
    pub fn async_load_thread_num(mut self, thread_num: usize) -> Self {
        self.async_load.thread_num = Some(thread_num);
        self
    }
}

/// 非同期読み込みの関数です。
///
/// 終了した[`Dx`]や別の[`Dx`]で始めた[`AsyncLoadTask`]を渡すと、[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// 別のスレッドで読み込む関数の集まりを返します。`SetUseASyncLoadFlag(TRUE)`に当たります。
    ///
    /// 設定ではないため、ほかの読み込みには影響しません。使い方は[`AsyncLoad`]にあります。
    #[doc(alias = "SetUseASyncLoadFlag")]
    pub fn async_load(&self) -> AsyncLoad<'_> {
        self.enter();
        AsyncLoad { dx: self }
    }

    /// 読み込みの途中かを返します。`CheckHandleASyncLoad`に当たります。
    ///
    /// 読み込みが終わるのは、[`Dx::process_message`]か、終わるのを待つ関数の中です。この関数だけを繰り返し呼んでも、
    /// 結果は変わりません。
    ///
    /// # Errors
    ///
    /// [`Error::HandleOwnerMismatch`]だけを返します。
    pub fn check_handle_async_load<T>(&self, task: &AsyncLoadTask<T>) -> Result<bool, Error> {
        task.check_owner(self.enter())?;
        Ok(task.load.result.get().is_none())
    }

    /// 読み込んだものを、取り出さずに返します。`GetHandleASyncLoadResult`に当たります。
    ///
    /// 読み込みの途中なら`None`を返します。値を取り出すには、[`Dx::wait_handle_async_load`]を使います。
    ///
    /// # Errors
    ///
    /// 読み込みに失敗していれば、その原因を返します。
    pub fn handle_async_load_result<'t, T>(
        &self,
        task: &'t AsyncLoadTask<T>,
    ) -> Result<Option<&'t T>, Error> {
        task.check_owner(self.enter())?;
        task.load.result().transpose().map_err(Clone::clone)
    }

    /// 読み込みが終わるのを待ち、読み込んだものを取り出します。`WaitHandleASyncLoad`に当たります。
    ///
    /// すでに終わっていれば、すぐに返します。まだ始まっていなければ、ほかの読み込みを待たずに、呼び出したスレッドで読み込みます。
    /// 待つ間は、ウィンドウメッセージを処理しません。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let title = dx.async_load().load_graph("title.png");
    /// // ほかの準備をする。
    /// let title = dx.wait_handle_async_load(title)?;
    /// dx.draw_graph(0, 0, &title, true)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - 読み込みに失敗したときは、その原因。
    /// - [`Dx::set_async_load_finish_callback`]の関数の中で、同じ読み込みを渡したときなどは[`AsyncLoadError::Busy`]。
    ///   渡した読み込みは、[`AsyncLoadTask`]を破棄したときと同じように取り消します。
    pub fn wait_handle_async_load<T>(&self, task: AsyncLoadTask<T>) -> Result<T, Error> {
        task.check_owner(self.enter())?;
        self.finish_async_load(task.guard.id, &task.guard);
        let AsyncLoadTask { load, guard } = task;
        drop(guard);
        let result = Rc::into_inner(load).and_then(|load| load.result.into_inner());
        result.unwrap_or(Err(AsyncLoadError::Busy.into()))
    }

    /// すべての読み込みが終わるのを、メッセージを処理しながら待ちます。`WaitHandleASyncLoadAll`に当たります。
    ///
    /// [`Dx::process_message`]を繰り返し呼びます。すべて終わると`true`、その前にウィンドウが閉じられるなどして
    /// 終了が決まると`false`を返します。読み込みの失敗は返しません。それぞれの[`AsyncLoadTask`]から受け取ってください。
    ///
    /// # Errors
    ///
    /// [`Dx::process_message`]と同じです。ほかの読み込みを待つ間に呼ばれた関数の中では、[`AsyncLoadError::Busy`]を
    /// 返すことがあります。
    pub fn wait_handle_async_load_all(&self) -> Result<bool, Error> {
        // 待っても、終わらない。
        if !self.enter().async_load.running_here.borrow().is_empty() {
            return Err(AsyncLoadError::Busy.into());
        }
        while self.async_load_num() > 0 {
            if !self.process_message()? {
                return Ok(false);
            }
            if self.async_load_num() > 0 {
                let state = &self.enter().async_load;
                let waiter = state.pool.borrow().waiter();
                waiter.wait_any(WAIT_INTERVAL, |id| state.is_first(id));
            }
        }
        Ok(true)
    }

    /// 終わっていない読み込みの数を返します。`GetASyncLoadNum`に当たります。
    ///
    /// 破棄した[`AsyncLoadTask`]は数えません。
    #[doc(alias = "GetASyncLoadNum")]
    pub fn async_load_num(&self) -> usize {
        self.enter().async_load.loads.borrow().entries.len()
    }

    /// 読み込みが終わったときに呼ぶ関数を設定します。`SetASyncLoadFinishCallback`に当たります。
    ///
    /// 関数には、読み込んだものか、失敗の原因を渡します。すでに終わっていれば、この中ですぐに呼びます。
    /// 終わっていなければ、[`Dx::process_message`]か、終わるのを待つ関数の中で、1回だけ呼びます。
    /// どちらの場合も、呼び出したスレッドは[`Dx`]のスレッドなので、[`Dx`]の関数を使えます。
    /// 呼ぶ前に設定し直すと、新しい関数だけを呼びます。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let stage = dx.async_load().load_model("stage.mv1");
    /// dx.set_async_load_finish_callback(&stage, |dx, result| match result {
    ///     Ok(_) => println!("読み込みました"),
    ///     Err(error) => println!("読み込めません: {error}"),
    /// })?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::HandleOwnerMismatch`]だけを返します。
    pub fn set_async_load_finish_callback<T>(
        &self,
        task: &AsyncLoadTask<T>,
        callback: impl FnOnce(&Self, Result<&T, &Error>) + 'static,
    ) -> Result<(), Error> {
        task.check_owner(self.enter())?;
        if let Some(result) = task.load.result() {
            callback(self, result);
        } else {
            // 前の関数が持つ利用者の値を、借用がない状態で破棄する。
            drop(task.load.callback.replace(Some(Box::new(callback))));
        }
        Ok(())
    }

    /// 読み込みが終わったら、読み込んだものを破棄するようにします。`SetASyncLoadFinishDeleteFlag`に当たります。
    ///
    /// 受け取った`task`は、終わるまで[`Dx`]が持ち続けます。破棄する前に、[`Dx::set_async_load_finish_callback`]の関数を
    /// 呼びます。`task`を持ち続けずに、関数の中だけで結果を使うときに使います。
    /// すでに終わっていれば、すぐに破棄します。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let settings = dx.async_load().file_read_fully_load("settings.txt");
    /// dx.set_async_load_finish_callback(&settings, |_, result| {
    ///     if let Ok(text) = result {
    ///         println!("{}バイトを読みました", text.len());
    ///     }
    /// })?;
    /// dx.set_async_load_finish_delete_flag(settings)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::HandleOwnerMismatch`]だけを返します。
    pub fn set_async_load_finish_delete_flag<T: 'static>(
        &self,
        task: AsyncLoadTask<T>,
    ) -> Result<(), Error> {
        let inner = self.enter();
        task.check_owner(inner)?;
        let AsyncLoadTask { load, mut guard } = task;
        if let Some(entry) = (inner.async_load.loads.borrow_mut().entries).get_mut(&guard.id)
            && guard.state.take().is_some()
        {
            entry.kept = Some(load);
        }
        Ok(())
    }

    /// 非同期読み込みで同時に使うスレッドの数を設定します。`SetASyncLoadThreadNum`に当たります。
    ///
    /// 既定値は、CPUの数から1を引いた値です(1以上32以下)。減らしたときは、進んでいる処理が終わってから減ります。
    /// 初期化する前は、[`DxBuilder::async_load_thread_num`]で設定します。
    ///
    /// # Errors
    ///
    /// `thread_num`が1から32までにないときは[`CoreError::InvalidArgument`]を返します。
    pub fn set_async_load_thread_num(&self, thread_num: usize) -> Result<(), Error> {
        let inner = self.enter();
        check_thread_num(thread_num)?;
        (inner.async_load.pool.borrow_mut()).set_max_thread_num(thread_num);
        Ok(())
    }

    /// 作業スレッドでの処理が終わった読み込みを、時間の目安を過ぎるまで組み立てる。
    pub(crate) fn process_async_load(&self) {
        let start = Instant::now();
        // panicの再開で、取り出した読み込みを失わないように、取り出す前に`enter`を呼ぶ。
        while let Some(id) = self.enter().async_load.pop_finished() {
            self.complete_async_load(id);
            if start.elapsed() >= PROCESS_TIME {
                break;
            }
        }
    }

    fn complete_async_load(&self, id: LoadId) {
        if let Some(load) = self.enter().async_load.remove(id) {
            load.complete(self);
        }
    }

    /// 読み込みを終わらせる。すでに終わっていれば、何もしない。
    fn finish_async_load(&self, id: LoadId, guard: &CancelGuard) {
        let Some(state) = &guard.state else { return };
        // 同じ資源を変える、先に始めた読み込みを、始めた順に終わらせる。
        for id in state.ids_in_order(id) {
            // 前の読み込みのコールバックが、終わらせていることがある。
            if !state.loads.borrow().entries.contains_key(&id) {
                continue;
            }
            // この関数の途中で呼ばれたフックからは、待っても終わらない。
            if state.running_here.borrow().contains(&id) {
                return;
            }
            // panicの再開で、取り出した読み込みを失わないように、取り出す前に`enter`を呼ぶ。
            let com = Ok(self.enter().com());
            let job = state.pool.borrow().take(id);
            if let Some(job) = job {
                state.running_here.borrow_mut().push(id);
                // panicしないので、必ず次の行に進む。
                run_job(job, &com);
                state.running_here.borrow_mut().pop();
            } else {
                let waiter = state.pool.borrow().waiter();
                waiter.wait(id);
            }
            // 処理の間に呼ばれたフックのpanicを、ここで再開しても、後で`process_message`が終わらせる。
            state.pool.borrow().push_finished(id);
            self.enter();
            (state.pool.borrow()).pop_finished(|finished| finished == id);
            self.complete_async_load(id);
        }
    }
}
