use std::{ffi::c_void, sync::MutexGuard};

use windows::{
    Win32::{
        Foundation::{E_FAIL, E_NOTIMPL, HWND},
        Media::Audio::{
            DirectSound::{
                DSBCAPS,
                DSCAPS,
                IDirectSound,
                IDirectSound_Impl,
                IDirectSound8_Impl,
                IDirectSoundBuffer_Impl,
            },
            WAVEFORMATEX,
        },
    },
    core::{OutRef, Ref, Result as WindowsResult, implement},
};

use super::*;

/// 試験で使う周波数。バッファは8000フレーム、1ブロックは80フレームになる。
const RATE: u32 = 8000;

/// 用意しておくフレームの数。
const LEAD: usize = 240;

/// 偽の機器の状態。
#[derive(Clone, Default)]
struct Fake(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    log: Vec<&'static str>,
    cooperative_level: Option<(usize, u32)>,
    flags: u32,
    /// サンプリング周波数、チャンネル数、ビット数、1フレームのバイト数。
    format: (u32, u16, u16, u16),
    memory: Vec<u8>,
    /// `Lock`が返した範囲。
    locked: Option<[(usize, u32); 2]>,
    /// `Play`が返す失敗。
    play_error: Option<HRESULT>,
    /// 再生位置と、書き込める位置のフレーム。
    position: (u32, u32),
    status: u32,
    play_flags: u32,
}

impl Fake {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    fn device(&self) -> IDirectSound8 {
        FakeDevice(self.clone()).into()
    }

    /// `frame`から`len`フレームの、左右の標本。
    fn frames(&self, start: usize, len: usize) -> Vec<[i16; 2]> {
        let state = self.lock();
        (start..start + len)
            .map(|frame| {
                let offset = frame % RATE as usize * 4;
                let bytes = |offset| [state.memory[offset], state.memory[offset + 1]];
                [offset, offset + 2].map(|offset| i16::from_le_bytes(bytes(offset)))
            })
            .collect()
    }
}

#[implement(IDirectSound8)]
struct FakeDevice(Fake);

impl IDirectSound_Impl for FakeDevice_Impl {
    fn CreateSoundBuffer(
        &self,
        description: *const DSBUFFERDESC,
        buffer: OutRef<IDirectSoundBuffer>,
        _: Ref<IUnknown>,
    ) -> WindowsResult<()> {
        // SAFETY: 呼び出しの間有効な構造体が渡される。
        let (description, format): (DSBUFFERDESC, WAVEFORMATEX) =
            unsafe { (*description, *(*description).lpwfxFormat) };
        let mut state = self.0.lock();
        assert_eq!(description.dwSize as usize, size_of::<DSBUFFERDESC>());
        state.flags = description.dwFlags;
        state.format = (
            format.nSamplesPerSec,
            format.nChannels,
            format.wBitsPerSample,
            format.nBlockAlign,
        );
        state.memory = vec![0x55; description.dwBufferBytes as usize];
        buffer.write(Some(FakeBuffer(self.0.clone()).into()))
    }

    fn GetCaps(&self, _: *mut DSCAPS) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn DuplicateSoundBuffer(
        &self,
        _: Ref<IDirectSoundBuffer>,
    ) -> WindowsResult<IDirectSoundBuffer> {
        Err(E_NOTIMPL.into())
    }

    fn SetCooperativeLevel(&self, window: HWND, level: u32) -> WindowsResult<()> {
        self.0.lock().cooperative_level = Some((window.0 as usize, level));
        Ok(())
    }

    fn Compact(&self) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetSpeakerConfig(&self) -> WindowsResult<u32> {
        Err(E_NOTIMPL.into())
    }

    fn SetSpeakerConfig(&self, _: u32) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn Initialize(&self, _: *const GUID) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }
}

impl IDirectSound8_Impl for FakeDevice_Impl {
    fn VerifyCertification(&self) -> WindowsResult<u32> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IDirectSoundBuffer)]
struct FakeBuffer(Fake);

impl IDirectSoundBuffer_Impl for FakeBuffer_Impl {
    fn GetCaps(&self, _: *mut DSBCAPS) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetCurrentPosition(&self, play: *mut u32, write: *mut u32) -> WindowsResult<()> {
        let position = self.0.lock().position;
        // SAFETY: どちらも書き込み可能なポインターが渡される。
        unsafe {
            *play = position.0 * 4;
            *write = position.1 * 4;
        }
        Ok(())
    }

    fn GetFormat(&self, _: *mut WAVEFORMATEX, _: u32, _: *mut u32) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetVolume(&self) -> WindowsResult<i32> {
        Err(E_NOTIMPL.into())
    }

    fn GetPan(&self) -> WindowsResult<i32> {
        Err(E_NOTIMPL.into())
    }

    fn GetFrequency(&self) -> WindowsResult<u32> {
        Err(E_NOTIMPL.into())
    }

    fn GetStatus(&self) -> WindowsResult<u32> {
        Ok(self.0.lock().status)
    }

    fn Initialize(&self, _: Ref<IDirectSound>, _: *const DSBUFFERDESC) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn Lock(
        &self,
        offset: u32,
        len: u32,
        first: *mut *mut c_void,
        first_len: *mut u32,
        second: *mut *mut c_void,
        second_len: *mut u32,
        flags: u32,
    ) -> WindowsResult<()> {
        let mut state = self.0.lock();
        assert_eq!(state.locked, None);
        assert_eq!(flags, 0);
        let (offset, len, size) = (offset as usize, len as usize, state.memory.len());
        assert!(offset < size && (1..=size).contains(&len));
        let head = len.min(size - offset);
        let start = state.memory.as_mut_ptr();
        // SAFETY: 出力はすべて書き込み可能で、`offset`は`memory`に収まる。
        unsafe {
            *first = start.add(offset).cast();
            *first_len = head as u32;
            *second = if head < len { start.cast() } else { null_mut() };
            *second_len = (len - head) as u32;
            state.locked = Some([
                (*first as usize, *first_len),
                (*second as usize, *second_len),
            ]);
        }
        Ok(())
    }

    fn Play(&self, _: u32, _: u32, flags: u32) -> WindowsResult<()> {
        let mut state = self.0.lock();
        state.log.push("play");
        // 始める前に、全体を無音にしてある。
        assert!(state.memory.iter().all(|&byte| byte == 0));
        if let Some(error) = state.play_error {
            return Err(error.into());
        }
        state.play_flags = flags;
        state.status = DSBSTATUS_PLAYING;
        Ok(())
    }

    fn SetCurrentPosition(&self, _: u32) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetFormat(&self, _: *const WAVEFORMATEX) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetVolume(&self, _: i32) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetPan(&self, _: i32) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetFrequency(&self, _: u32) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn Stop(&self) -> WindowsResult<()> {
        self.0.lock().log.push("stop");
        Ok(())
    }

    fn Unlock(
        &self,
        first: *const c_void,
        first_len: u32,
        second: *const c_void,
        second_len: u32,
    ) -> WindowsResult<()> {
        let range = [(first as usize, first_len), (second as usize, second_len)];
        assert_eq!(self.0.lock().locked.take(), Some(range));
        Ok(())
    }

    fn Restore(&self) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }
}

fn open(fake: &Fake) -> Stream {
    Stream::new(&fake.device(), false, RATE).unwrap()
}

/// `start`から1ずつ増える左と、符号が逆の右の標本。
fn ramp(start: i16, len: usize) -> (Vec<[f32; 2]>, Vec<[i16; 2]>) {
    let expected: Vec<_> = (start..).take(len).map(|value| [value, -value]).collect();
    let frames = expected
        .iter()
        .map(|frame| frame.map(|value| f32::from(value) / 32768.0));
    (frames.collect(), expected)
}

#[test]
fn 開いている間だけオブジェクトを渡す() {
    for (software_mixing, location) in [(false, 0), (true, DSBCAPS_LOCSOFTWARE)] {
        let fake = Fake::default();
        let backend = DirectSound {
            software_mixing,
            slot: DirectSoundSlot::default(),
        };
        let device = fake.device();
        let mut is_called = false;
        let result = backend.run_with(&device, RATE, &mut |stream| {
            assert_eq!(backend.slot.get().as_ref(), Some(&device));
            is_called = true;
            stream.demand().map(drop)?;
            Err(OsError::new("試験", E_FAIL))
        });
        assert_eq!(result, Err(OsError::new("試験", E_FAIL)));
        assert!(is_called);
        assert_eq!(backend.slot.get(), None);

        let state = fake.lock();
        // SAFETY: 引数のない関数である。
        let desktop = unsafe { GetDesktopWindow() }.0 as usize;
        assert_eq!(state.cooperative_level, Some((desktop, DSSCL_PRIORITY)));
        assert_eq!(
            state.flags,
            DSBCAPS_GLOBALFOCUS | DSBCAPS_GETCURRENTPOSITION2 | location
        );
        assert_eq!(state.format, (RATE, 2, 16, 4));
        assert_eq!(state.memory.len(), 8000 * 4);
        assert_eq!(state.play_flags, DSBPLAY_LOOPING);
        assert_eq!(state.log, ["play", "stop"]);
    }
}

#[test]
fn 書き込める位置から先に書く() {
    let fake = Fake::default();
    let mut stream = open(&fake);
    fake.lock().position = (0, 10);
    assert_eq!(stream.demand(), Ok(Demand::Frames(LEAD)));
    let (frames, expected) = ramp(1, LEAD);
    stream.submit(&frames).unwrap();
    assert_eq!(fake.frames(10, LEAD), expected);
    assert_eq!(
        fake.frames(LEAD + 10, 8000 - LEAD),
        vec![[0; 2]; 8000 - LEAD]
    );
    assert_eq!(stream.demand(), Ok(Demand::Wait));
    assert_eq!(stream.played(), Ok(0));

    // 進んだ分だけ求め、再生し終えた部分を無音に戻す。
    fake.lock().position = (110, 120);
    assert_eq!(stream.demand(), Ok(Demand::Frames(110)));
    assert_eq!(stream.played(), Ok(100));
    assert_eq!(fake.frames(0, 110), vec![[0; 2]; 110]);
    assert_eq!(fake.frames(110, LEAD - 100), expected[100..]);
}

#[test]
fn バッファの端をまたいで書く() {
    let fake = Fake::default();
    let mut stream = open(&fake);
    for play in [3000, 6000, 7900] {
        fake.lock().position = (play, play);
        assert_eq!(stream.demand(), Ok(Demand::Frames(LEAD)));
    }
    let (frames, expected) = ramp(1, LEAD);
    stream.submit(&frames).unwrap();
    assert_eq!(fake.frames(7900, LEAD), expected);

    fake.lock().position = (30, 30);
    assert_eq!(stream.demand(), Ok(Demand::Frames(130)));
    // 端をまたぐ範囲も、無音に戻す。
    assert_eq!(fake.frames(7900, 130), vec![[0; 2]; 130]);
    assert_eq!(fake.frames(30, LEAD - 130), expected[130..]);
    assert_eq!(stream.played(), Ok(130));
}

#[test]
fn 止まったバッファをエラーにする() {
    let fake = Fake::default();
    let mut stream = open(&fake);
    let error = |code| Err(OsError::new("IDirectSoundBuffer", code));
    fake.lock().status = DSBSTATUS_PLAYING | DSBSTATUS_BUFFERLOST;
    assert_eq!(stream.demand(), error(DSERR_BUFFERLOST));
    fake.lock().status = 0;
    assert_eq!(stream.demand(), error(E_UNEXPECTED));
}

#[test]
fn 長く止まった後は開き直す() {
    let fake = Fake::default();
    let mut stream = open(&fake);
    stream.advanced_at -= Duration::from_millis(900);
    assert_eq!(stream.demand(), Ok(Demand::Reopen));

    // 調べるたびに数え直すので、続けて使う間は開き直さない。
    let mut stream = open(&fake);
    for _ in 0..4 {
        stream.advanced_at -= Duration::from_millis(300);
        assert_ne!(stream.demand(), Ok(Demand::Reopen));
    }
}

#[test]
fn 再生を始められなければエラーにする() {
    let fake = Fake::default();
    fake.lock().play_error = Some(E_FAIL);
    let result = Stream::new(&fake.device(), false, RATE).map(drop);
    assert_eq!(
        result,
        Err(OsError::new("IDirectSoundBuffer::Play", E_FAIL))
    );
}
