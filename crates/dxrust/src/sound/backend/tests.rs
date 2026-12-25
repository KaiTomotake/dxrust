use std::sync::mpsc;

use windows::Win32::Foundation::{E_ABORT, E_FAIL};

use super::*;

/// `run`のたびに、決めた処理をする出力方式。
struct Scripted<F>(F);

impl<F> fmt::Debug for Scripted<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Scripted")
    }
}

impl<F> Backend for Scripted<F>
where
    F: Fn(Body<'_>) -> Result<(), OsError> + Send + Sync,
{
    fn run(&self, _: u32, body: Body<'_>) -> Result<(), OsError> {
        (self.0)(body)
    }
}

/// 決めた順に求め、受け取った音を記録する機器。
struct Demands<'a> {
    demands: std::vec::IntoIter<Demand>,
    received: &'a mut Vec<[f32; 2]>,
}

impl OutputStream for Demands<'_> {
    fn demand(&mut self) -> Result<Demand, OsError> {
        self.demands.next().ok_or_else(|| error(E_ABORT))
    }

    fn submit(&mut self, frames: &[[f32; 2]]) -> Result<(), OsError> {
        self.received.extend_from_slice(frames);
        Ok(())
    }

    fn played(&mut self) -> Result<u64, OsError> {
        Ok(self.received.len() as u64)
    }
}

fn error(code: windows::core::HRESULT) -> OsError {
    OsError::new("試験", code)
}

/// 鳴らし続ける音がある状態を作る。
fn beeping() -> Shared {
    let shared = Shared::new(44100);
    shared.mixer().set_beep_playing(true);
    shared
}

/// 混ぜた音の、始めの`len`フレーム。
fn beep(len: usize) -> Vec<[f32; 2]> {
    let shared = beeping();
    let mut frames = vec![[0.0; 2]; len.next_multiple_of(441)];
    for block in frames.chunks_mut(441) {
        shared.render(block);
    }
    frames.truncate(len);
    assert!(frames.iter().any(|frame| frame[0] != 0.0));
    frames
}

#[test]
fn スレッドがpanicしても待ち続けない() {
    let shared = Arc::new(Shared::new(44100));
    let backend = Scripted(|_: Body<'_>| panic!("試験のためのpanic"));
    let thread = OutputThread::start(Arc::clone(&shared), Arc::new(backend)).unwrap();
    assert!(matches!(
        shared.check_output(),
        Err(SoundError::OutputUnavailable(error)) if error.code() == E_UNEXPECTED.0
    ));
    drop(thread);
}

#[test]
fn 求められた大きさによらず同じ大きさのブロックで混ぜる() {
    let shared = beeping();
    let mut received = Vec::new();
    let sizes = [1, 440, 0, 2, 1000, 441];
    let mut demands: Vec<_> = sizes.map(Demand::Frames).to_vec();
    demands.push(Demand::Reopen);
    let result = shared.pump(&mut Demands {
        demands: demands.into_iter(),
        received: &mut received,
    });
    assert_eq!(result, Ok(()));
    assert_eq!(received, beep(sizes.iter().sum()));
    assert_eq!(shared.mixer().mixed() % 441, 0);
    assert_eq!(shared.check_output(), Ok(()));
}

#[test]
fn 再生し終えた数を開いた時点から数える() {
    let shared = beeping();
    for count in 1..=2 {
        let mut received = Vec::new();
        let demands = vec![Demand::Frames(441), Demand::Reopen];
        let result = shared.pump(&mut Demands {
            demands: demands.into_iter(),
            received: &mut received,
        });
        assert_eq!(result, Ok(()));
        assert_eq!(shared.played(&shared.mixer()), count * 441);
    }
}

#[test]
fn 機器のエラーを返す() {
    let shared = beeping();
    let mut received = Vec::new();
    let result = shared.pump(&mut Demands {
        demands: vec![Demand::Frames(3)].into_iter(),
        received: &mut received,
    });
    assert_eq!(result, Err(error(E_ABORT)));
    assert_eq!(received.len(), 3);
}

#[test]
fn 開き直す間も使えなくならない() {
    let (sender, receiver) = mpsc::sync_channel(0);
    let shared = Arc::new(Shared::new(44100));
    let backend = Scripted(move |body: Body<'_>| {
        // 試験が受け取るまで、開き直した後の処理に進まない。
        sender.send(()).map_err(|_| error(E_FAIL))?;
        body(&mut Demands {
            demands: vec![Demand::Reopen].into_iter(),
            received: &mut Vec::new(),
        })
    });
    let thread = OutputThread::start(Arc::clone(&shared), Arc::new(backend)).unwrap();
    for _ in 0..3 {
        receiver.recv().unwrap();
        assert_eq!(shared.check_output(), Ok(()));
    }
    drop(receiver);
    drop(thread);
}

#[test]
fn 終えた後に始め直せる() {
    let shared = Arc::new(Shared::new(44100));
    let silent: Arc<dyn Backend> = Arc::new(Silent::new(None));
    for _ in 0..2 {
        let thread = OutputThread::start(Arc::clone(&shared), Arc::clone(&silent)).unwrap();
        assert_eq!(shared.check_output(), Ok(()));
        let before = shared.mixer().mixed();
        while shared.mixer().mixed() == before {
            thread::sleep(Duration::from_millis(1));
        }
        drop(thread);
    }
}

/// `results`の順に結果を返す方式を並べて実行し、結果と、試した方式の番号を返す。
fn run_fallback(results: &[Result<(), OsError>]) -> (Result<(), OsError>, Vec<usize>) {
    let tried = Arc::new(Mutex::new(Vec::new()));
    let backends = results.iter().cloned().enumerate().map(|(index, result)| {
        let tried = Arc::clone(&tried);
        Arc::new(Scripted(move |_: Body<'_>| {
            lock(&tried).push(index);
            result.clone()
        })) as Arc<dyn Backend>
    });
    let result = Fallback(backends.collect()).run(44100, &mut |_| Ok(()));
    let tried = lock(&tried).clone();
    (result, tried)
}

#[test]
fn 使えない方式を飛ばす() {
    let [a, b] = [E_FAIL, E_ABORT].map(|code| Err(error(code)));
    // 成功したら、後の方式は試さない。
    assert_eq!(run_fallback(&[Ok(()), a.clone()]), (Ok(()), vec![0]));
    assert_eq!(
        run_fallback(&[a.clone(), b.clone(), Ok(()), a.clone()]),
        (Ok(()), vec![0, 1, 2])
    );
    // すべて使えないときは、最初の原因を返す。
    assert_eq!(run_fallback(&[a.clone(), b]), (a, vec![0, 1]));
}

#[test]
fn 途中で使えなくなると次の方式に移る() {
    let mut received = Vec::new();
    let broken = Scripted(|body: Body<'_>| {
        body(&mut Demands {
            demands: vec![Demand::Frames(100)].into_iter(),
            received: &mut Vec::new(),
        })
    });
    let next = Scripted(|body: Body<'_>| {
        body(&mut Demands {
            demands: vec![Demand::Frames(200), Demand::Reopen].into_iter(),
            received: &mut Vec::new(),
        })
    });
    let result = Fallback(vec![Arc::new(broken), Arc::new(next)]).run(44100, &mut |stream| {
        while let Demand::Frames(len) = stream.demand()? {
            received.push(len);
        }
        Ok(())
    });
    assert_eq!(result, Ok(()));
    assert_eq!(received, [100, 200]);
}

#[test]
fn 周波数に合わせて混ぜて数える() {
    let shared = Shared::new(48000);
    let mut received = Vec::new();
    let demands = vec![Demand::Frames(1), Demand::Reopen];
    let result = shared.pump(&mut Demands {
        demands: demands.into_iter(),
        received: &mut received,
    });
    assert_eq!(result, Ok(()));
    // 1/100秒ずつ混ぜる。
    assert_eq!(shared.mixer().mixed(), 480);
    // 再生し終えた数も、同じ周波数で推定する。
    let clock = lock(&shared.clock).clone();
    let start = shared.epoch.elapsed();
    let [now, later] = [0, 1000].map(|ms| {
        let time = start + Duration::from_millis(ms);
        clock.clone().played(time, u64::MAX)
    });
    assert!((47999..=48001).contains(&(later - now)), "{now} {later}");
}

#[test]
fn 機器がない間も周波数に合わせて進める() {
    let shared = Arc::new(Shared::new(192_000));
    let backend = Scripted(|_: Body<'_>| Err(error(E_FAIL)));
    let start = Instant::now();
    let thread = OutputThread::start(Arc::clone(&shared), Arc::new(backend)).unwrap();
    thread::sleep(Duration::from_millis(300));
    let mixed = shared.mixer().mixed();
    let elapsed = start.elapsed().as_millis() as u64 * 192;
    drop(thread);
    // 遅い環境では、混ぜる処理が遅れることがある。44100Hzなら、4分の1より少なくなる。
    assert!(
        mixed > 300 * 192 / 3 && mixed <= elapsed + 1920,
        "{mixed} {elapsed}"
    );
}

#[test]
fn 機器を探す時間がかかっても再生が遅れない() {
    const SEARCH: Duration = Duration::from_millis(300);
    let shared = Arc::new(Shared::new(8000));
    let (sender, receiver) = mpsc::channel();
    let (resume, resumed) = mpsc::channel::<()>();
    let state = Mutex::new((0, resumed));
    let backend = Scripted(move |_: Body<'_>| {
        let mut state = lock(&state);
        state.0 += 1;
        sender.send(Instant::now()).unwrap();
        if state.0 == 4 {
            // 試験が、混ぜた数を調べ終えるまで待つ。
            let _ = state.1.recv();
        } else {
            thread::sleep(SEARCH);
        }
        Err(error(E_FAIL))
    });
    let thread = OutputThread::start(Arc::clone(&shared), Arc::new(backend)).unwrap();
    let times: Vec<Instant> = receiver.iter().take(4).collect();
    let mixed = Duration::from_millis(shared.mixer().mixed() / 8);
    drop(resume);
    drop(thread);
    // 初めの失敗の後から混ぜる。続けて探した2回の時間も、遅れにならない。
    let elapsed = times[3] - times[0] - SEARCH;
    assert!(
        mixed <= elapsed && elapsed - mixed < SEARCH,
        "{mixed:?} {elapsed:?}"
    );
}
