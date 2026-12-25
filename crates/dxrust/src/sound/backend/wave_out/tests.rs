use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use super::*;

thread_local! {
    /// このスレッドで解放したバッファの数。
    pub(super) static FREED: Cell<usize> = const { Cell::new(0) };
}

/// 渡されたバッファを、求めたときに再生し終える、偽の機器。
#[derive(Clone, Default)]
struct Fake(Rc<State>);

#[derive(Default)]
struct State {
    log: RefCell<Vec<&'static str>>,
    prepared: RefCell<Vec<*mut WAVEHDR>>,
    /// 渡されて、再生し終えていないヘッダー。
    queue: RefCell<Vec<*mut WAVEHDR>>,
    /// 渡された標本。
    written: RefCell<Vec<Vec<i16>>>,
    prepare_result: Cell<u32>,
    write_result: Cell<u32>,
    unprepare_result: Cell<u32>,
    position_result: Cell<u32>,
    position: Cell<u32>,
}

impl Fake {
    /// 最も古いバッファを再生し終える。
    fn finish(&self) {
        let header = self.0.queue.borrow_mut().remove(0);
        // SAFETY: `write`に渡され、`unprepare`の前なので有効である。
        unsafe { (*header).dwFlags |= WHDR_DONE };
    }

    fn take_log(&self) -> Vec<&'static str> {
        self.0.log.take()
    }
}

// SAFETY: 渡されたデータは、`write`の中だけで読む。
unsafe impl Device for Fake {
    unsafe fn prepare(&self, header: *mut WAVEHDR) -> u32 {
        self.0.log.borrow_mut().push("prepare");
        if self.0.prepare_result.get() == 0 {
            self.0.prepared.borrow_mut().push(header);
        }
        self.0.prepare_result.get()
    }

    unsafe fn write(&self, header: *mut WAVEHDR) -> u32 {
        self.0.log.borrow_mut().push("write");
        assert!(self.0.prepared.borrow().contains(&header));
        assert!(!self.0.queue.borrow().contains(&header));
        // SAFETY: `header`とデータは、呼び出し側の約束により有効である。
        let bytes = unsafe {
            (*header).dwFlags &= !WHDR_DONE;
            slice::from_raw_parts((*header).lpData.0, (*header).dwBufferLength as usize)
        };
        let samples = bytes.as_chunks::<2>().0;
        let samples = samples.iter().map(|&bytes| i16::from_le_bytes(bytes));
        self.0.written.borrow_mut().push(samples.collect());
        self.0.queue.borrow_mut().push(header);
        self.0.write_result.get()
    }

    unsafe fn unprepare(&self, header: *mut WAVEHDR) -> u32 {
        self.0.log.borrow_mut().push("unprepare");
        self.0
            .prepared
            .borrow_mut()
            .retain(|&other| other != header);
        self.0.unprepare_result.get()
    }

    fn position(&self, time: &mut MMTIME) -> u32 {
        assert_eq!({ time.wType }, TIME_BYTES);
        time.u.cb = self.0.position.get();
        self.0.position_result.get()
    }

    fn reset(&self) {
        self.0.log.borrow_mut().push("reset");
        self.0.queue.borrow_mut().clear();
    }

    fn close(&self) {
        self.0.log.borrow_mut().push("close");
    }
}

#[test]
fn 二つのバッファを交互に渡す() {
    let (fake, event) = (Fake::default(), Event::new().unwrap());
    let mut stream = Stream::new(fake.clone(), &event, 3).unwrap();
    for _ in 0..2 {
        assert_eq!(stream.demand(), Ok(Demand::Frames(3)));
        stream
            .submit(&[[0.5, -0.5], [2.0, -2.0], [f32::NAN, 0.25]])
            .unwrap();
    }
    assert_eq!(
        *fake.0.written.borrow(),
        vec![vec![16384, -16384, 32767, -32768, 0, 8192]; 2]
    );
    // どちらも再生し終えていなければ、書き換えない。
    assert_eq!(stream.demand(), Ok(Demand::Wait));
    assert_eq!(
        stream.submit(&[[0.0; 2]; 3]),
        Err(OsError::new("waveOutWrite", E_UNEXPECTED))
    );
    let first = fake.0.queue.borrow()[0];
    fake.finish();
    assert_eq!(stream.demand(), Ok(Demand::Frames(3)));
    stream.submit(&[[0.125; 2]; 3]).unwrap();
    assert_eq!(fake.0.queue.borrow()[1], first);
    assert_eq!(fake.0.written.borrow()[2], [4096; 6]);
    assert_eq!(stream.demand(), Ok(Demand::Wait));
}

#[test]
fn 大きさの違う音を渡さない() {
    let (fake, event) = (Fake::default(), Event::new().unwrap());
    let mut stream = Stream::new(fake.clone(), &event, 3).unwrap();
    for len in [2, 4] {
        assert!(stream.submit(&vec![[0.0; 2]; len]).is_err());
    }
    assert!(fake.0.written.borrow().is_empty());
}

#[test]
fn 止めてから片付ける() {
    let (fake, event) = (Fake::default(), Event::new().unwrap());
    let mut stream = Stream::new(fake.clone(), &event, 3).unwrap();
    stream.submit(&[[0.0; 2]; 3]).unwrap();
    fake.take_log();
    let freed = FREED.get();
    drop(stream);
    assert_eq!(FREED.get(), freed + 2);
    assert_eq!(
        fake.take_log(),
        ["reset", "unprepare", "unprepare", "close"]
    );
}

#[test]
fn 機器が手放さないバッファを解放しない() {
    let (fake, event) = (Fake::default(), Event::new().unwrap());
    let stream = Stream::new(fake.clone(), &event, 3).unwrap();
    let headers = fake.0.prepared.borrow().clone();
    // WAVERR_STILLPLAYING
    fake.0.unprepare_result.set(33);
    let freed = FREED.get();
    drop(stream);
    assert_eq!(FREED.get(), freed);
    for header in headers {
        // SAFETY: 上で確かめたとおり、解放していない。
        assert_eq!({ unsafe { (*header).dwBufferLength } }, 12);
    }
}

#[test]
fn 機器の失敗を返す() {
    let event = Event::new().unwrap();
    let error = |operation, code| OsError::new(operation, HRESULT(code));

    let fake = Fake::default();
    fake.0.prepare_result.set(7);
    let result = Stream::new(fake.clone(), &event, 3).map(drop);
    assert_eq!(
        result,
        Err(error("waveOutPrepareHeader", 0xA000_0007_u32 as i32))
    );
    assert_eq!(fake.take_log(), ["prepare", "reset", "unprepare", "close"]);

    let fake = Fake::default();
    let mut stream = Stream::new(fake.clone(), &event, 3).unwrap();
    fake.0.write_result.set(6);
    assert_eq!(
        stream.submit(&[[0.0; 2]; 3]),
        Err(error("waveOutWrite", 0xA000_0006_u32 as i32))
    );
    // MMSYSERR_NODRIVER
    fake.0.position_result.set(6);
    assert_eq!(
        stream.played(),
        Err(error("waveOutGetPosition", 0xA000_0006_u32 as i32))
    );
}

#[test]
fn 再生し終えた数を返す() {
    let (fake, event) = (Fake::default(), Event::new().unwrap());
    let mut stream = Stream::new(fake.clone(), &event, 3).unwrap();
    assert_eq!(stream.played(), Ok(0));
    fake.0.position.set(1234 * 4);
    assert_eq!(stream.played(), Ok(1234));
}

fn time(kind: u32, value: u32) -> MMTIME {
    let mut time = MMTIME {
        wType: kind,
        ..Default::default()
    };
    if kind == TIME_BYTES {
        time.u.cb = value;
    } else {
        time.u.sample = value;
    }
    time
}

#[test]
fn 再生位置が1周しても数え続ける() {
    let mut position = Position::default();
    for value in [0x7FFF_FFFF, 0xE000_0000] {
        assert_eq!(
            position.update(&time(TIME_BYTES, value)),
            u64::from(value) / 4
        );
    }
    assert_eq!(position.update(&time(TIME_BYTES, 8)), (1 << 30) + 2);
    // わずかに戻っても、1周したと数えない。
    assert_eq!(position.update(&time(TIME_BYTES, 4)), (1 << 30) + 2);
    assert_eq!(position.update(&time(TIME_BYTES, 12)), (1 << 30) + 3);
}

#[test]
fn ほかの単位で返る再生位置を使う() {
    let mut position = Position::default();
    assert_eq!(position.update(&time(TIME_SAMPLES, 403)), 403);
    // 分からない単位の値は使わない。TIME_MS
    assert_eq!(position.update(&time(1, 9999)), 403);
    let mut position = Position::default();
    position.update(&time(TIME_BYTES, 403));
    assert_eq!(position.update(&time(1, 9999)), 100);
}

#[test]
fn 一つのバッファの大きさを決める() {
    let frames = |buffer_samples, rate| WaveOut { buffer_samples }.buffer_frames(rate);
    assert_eq!(frames(None, 44100), 1470);
    assert_eq!(frames(None, 48000), 1600);
    assert_eq!(frames(Some(1), 48000), 1);
}
