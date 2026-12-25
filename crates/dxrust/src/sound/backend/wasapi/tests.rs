use std::{
    ffi::c_void,
    sync::{Mutex, MutexGuard},
};

use windows::{
    Win32::{
        Foundation::{E_FAIL, E_NOTIMPL, HANDLE, S_FALSE},
        Media::Audio::{
            AUDCLNT_E_BUFFER_SIZE_ERROR,
            AUDCLNT_SHAREMODE,
            IAudioClient_Impl,
            IAudioClock_Impl,
            IAudioRenderClient_Impl,
            IMMDevice_Impl,
            IMMDeviceCollection,
            IMMDeviceEnumerator_Impl,
            eCapture,
            eMultimedia,
        },
        System::Com::{CLSCTX, STGM, StructuredStorage::PROPVARIANT},
        UI::Shell::PropertiesSystem::IPropertyStore,
    },
    core::{Interface as _, PWSTR, Ref, Result as WindowsResult},
};

use super::*;

/// 機器の既定の周期と、最短の周期。
const DEFAULT_PERIOD: i64 = 100_000;
const MINIMUM_PERIOD: i64 = 30_000;

/// 偽の機器の状態。
#[derive(Clone, Default)]
struct Fake(Arc<Mutex<State>>);

/// `Initialize`に渡された値。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Initialized {
    mode: AUDCLNT_SHAREMODE,
    flags: u32,
    duration: i64,
    period: i64,
    format: (u32, u16, u16, bool),
}

#[derive(Default)]
struct State {
    log: Vec<&'static str>,
    /// 排他モードで対応する、(周波数、容れ物のビット数、有効なビット数、浮動小数点数か)。
    supported: Vec<(u32, u16, u16, bool)>,
    /// 対応しない形式に返す値。
    unsupported: HRESULT,
    /// 対応しているかを調べた形式。
    checked: Vec<(u32, u16, u16, bool)>,
    initialized: Vec<Initialized>,
    /// `Initialize`が順に返す失敗。使い切ると成功する。
    initialize_errors: Vec<HRESULT>,
    buffer_frames: u32,
    padding: Option<u32>,
    memory: Vec<u8>,
    released: Vec<u32>,
    /// `ReleaseBuffer`が返す失敗。
    release_error: Option<HRESULT>,
    /// `Start`が返す失敗。
    start_error: Option<HRESULT>,
    event: usize,
    position: u64,
    frequency: u64,
    watcher: Option<Watching>,
}

/// 登録された、知らせの送り先。
struct Watching(IMMNotificationClient);

// SAFETY: 1つの試験のスレッドだけで使う。
unsafe impl Send for Watching {}

impl Fake {
    fn new() -> Self {
        let fake = Self::default();
        *fake.lock() = State {
            unsupported: AUDCLNT_E_UNSUPPORTED_FORMAT,
            buffer_frames: 100,
            padding: Some(0),
            memory: vec![0x55; 4096],
            frequency: 1,
            ..State::default()
        };
        fake
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    fn set_event(&self) {
        let event = HANDLE(self.lock().event as *mut c_void);
        // SAFETY: 機器を開いている間だけ呼ぶため、イベントは有効である。
        unsafe { windows::Win32::System::Threading::SetEvent(event) }.unwrap();
    }

    /// 既定の機器が変わったことを知らせる。
    fn change_default_device(&self, flow: EDataFlow, role: ERole) {
        let watcher = self.lock().watcher.as_ref().unwrap().0.clone();
        // SAFETY: 登録を解除する前のオブジェクトである。
        unsafe { watcher.OnDefaultDeviceChanged(flow, role, None) }.unwrap();
    }

    /// 機器を開いて`body`を呼ぶ。
    fn run(
        &self,
        backend: &Wasapi,
        samples_per_sec: u32,
        mut body: impl FnMut(&mut dyn OutputStream) -> Result<(), OsError>,
    ) -> Result<(), OsError> {
        let enumerator = FakeEnumerator(self.clone()).into();
        backend.run_with(&enumerator, samples_per_sec, &mut body)
    }
}

const SHARED: Wasapi = Wasapi {
    exclusive: false,
    device_period: None,
};

const EXCLUSIVE: Wasapi = Wasapi {
    exclusive: true,
    device_period: None,
};

/// `format`の内容を読む。
///
/// # Safety
///
/// `format`は、有効な`WAVEFORMATEXTENSIBLE`を指さなければならない。
unsafe fn read_format(format: *const WAVEFORMATEX) -> (u32, u16, u16, bool) {
    // SAFETY: 呼び出し側の約束による。
    let extensible = unsafe { format.cast::<WAVEFORMATEXTENSIBLE>().read_unaligned() };
    let format = extensible.Format;
    assert_eq!({ format.wFormatTag }, WAVE_FORMAT_EXTENSIBLE);
    assert_eq!({ format.cbSize }, 22);
    assert_eq!({ format.nChannels }, 2);
    assert_eq!({ format.nBlockAlign }, format.wBitsPerSample / 4);
    assert_eq!(
        { format.nAvgBytesPerSec },
        format.nSamplesPerSec * u32::from(format.nBlockAlign)
    );
    assert_eq!({ extensible.dwChannelMask }, 3);
    let sub_format = extensible.SubFormat;
    let is_float = match sub_format {
        SUBTYPE_PCM => false,
        SUBTYPE_FLOAT => true,
        other => panic!("未知の形式: {other:?}"),
    };
    // SAFETY: どのビットの値も正しい整数である。
    let valid_bits = unsafe { extensible.Samples.wValidBitsPerSample };
    (
        format.nSamplesPerSec,
        format.wBitsPerSample,
        valid_bits,
        is_float,
    )
}

#[implement(IMMDeviceEnumerator)]
struct FakeEnumerator(Fake);

impl IMMDeviceEnumerator_Impl for FakeEnumerator_Impl {
    fn EnumAudioEndpoints(
        &self,
        _: EDataFlow,
        _: DEVICE_STATE,
    ) -> WindowsResult<IMMDeviceCollection> {
        Err(E_NOTIMPL.into())
    }

    fn GetDefaultAudioEndpoint(&self, flow: EDataFlow, role: ERole) -> WindowsResult<IMMDevice> {
        assert_eq!((flow, role), (eRender, eConsole));
        self.0.lock().log.push("endpoint");
        Ok(FakeDevice(self.0.clone()).into())
    }

    fn GetDevice(&self, _: &PCWSTR) -> WindowsResult<IMMDevice> {
        Err(E_NOTIMPL.into())
    }

    fn RegisterEndpointNotificationCallback(
        &self,
        client: Ref<IMMNotificationClient>,
    ) -> WindowsResult<()> {
        let mut state = self.0.lock();
        state.log.push("register");
        state.watcher = client.cloned().map(Watching);
        Ok(())
    }

    fn UnregisterEndpointNotificationCallback(
        &self,
        client: Ref<IMMNotificationClient>,
    ) -> WindowsResult<()> {
        let mut state = self.0.lock();
        state.log.push("unregister");
        let watcher = state.watcher.take().map(|watcher| watcher.0);
        assert_eq!(watcher.as_ref(), client.as_ref());
        Ok(())
    }
}

#[implement(IMMDevice)]
struct FakeDevice(Fake);

impl IMMDevice_Impl for FakeDevice_Impl {
    fn Activate(
        &self,
        iid: *const GUID,
        _: CLSCTX,
        _: *const PROPVARIANT,
        output: *mut *mut c_void,
    ) -> WindowsResult<()> {
        self.0.lock().log.push("activate");
        // SAFETY: `iid`は有効で、`output`は書き込み可能である。
        unsafe {
            assert_eq!(*iid, IAudioClient::IID);
            *output = IAudioClient::from(FakeClient::new(self.0.clone())).into_raw();
        }
        Ok(())
    }

    fn OpenPropertyStore(&self, _: STGM) -> WindowsResult<IPropertyStore> {
        Err(E_NOTIMPL.into())
    }

    fn GetId(&self) -> WindowsResult<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetState(&self) -> WindowsResult<DEVICE_STATE> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IAudioClient)]
struct FakeClient {
    fake: Fake,
    /// `Initialize`を呼んだか。成功しても失敗しても、2回は呼べない。
    is_used: AtomicBool,
}

impl FakeClient {
    fn new(fake: Fake) -> Self {
        Self {
            fake,
            is_used: AtomicBool::new(false),
        }
    }
}

impl IAudioClient_Impl for FakeClient_Impl {
    fn Initialize(
        &self,
        mode: AUDCLNT_SHAREMODE,
        flags: u32,
        duration: i64,
        period: i64,
        format: *const WAVEFORMATEX,
        session: *const GUID,
    ) -> WindowsResult<()> {
        assert!(!self.is_used.swap(true, Ordering::Relaxed));
        assert!(session.is_null());
        let mut state = self.fake.lock();
        state.initialized.push(Initialized {
            mode,
            flags,
            duration,
            period,
            // SAFETY: 呼び出しの間有効な形式が渡される。
            format: unsafe { read_format(format) },
        });
        if state.initialize_errors.is_empty() {
            Ok(())
        } else {
            Err(state.initialize_errors.remove(0).into())
        }
    }

    fn GetBufferSize(&self) -> WindowsResult<u32> {
        assert!(self.is_used.load(Ordering::Relaxed));
        Ok(self.fake.lock().buffer_frames)
    }

    fn GetStreamLatency(&self) -> WindowsResult<i64> {
        Err(E_NOTIMPL.into())
    }

    fn GetCurrentPadding(&self) -> WindowsResult<u32> {
        let padding = self.fake.lock().padding;
        padding.ok_or_else(|| AUDCLNT_E_DEVICE_INVALIDATED.into())
    }

    fn IsFormatSupported(
        &self,
        mode: AUDCLNT_SHAREMODE,
        format: *const WAVEFORMATEX,
        closest: *mut *mut WAVEFORMATEX,
    ) -> HRESULT {
        assert_eq!(mode, AUDCLNT_SHAREMODE_EXCLUSIVE);
        assert!(closest.is_null());
        // SAFETY: 呼び出しの間有効な形式が渡される。
        let format = unsafe { read_format(format) };
        let mut state = self.fake.lock();
        state.checked.push(format);
        if state.supported.contains(&format) {
            S_OK
        } else {
            state.unsupported
        }
    }

    fn GetMixFormat(&self) -> WindowsResult<*mut WAVEFORMATEX> {
        Err(E_NOTIMPL.into())
    }

    fn GetDevicePeriod(&self, default: *mut i64, minimum: *mut i64) -> WindowsResult<()> {
        // SAFETY: どちらも書き込み可能なポインターが渡される。
        unsafe {
            *default = DEFAULT_PERIOD;
            *minimum = MINIMUM_PERIOD;
        }
        Ok(())
    }

    fn Start(&self) -> WindowsResult<()> {
        let mut state = self.fake.lock();
        state.log.push("start");
        state.start_error.map_or(Ok(()), |error| Err(error.into()))
    }

    fn Stop(&self) -> WindowsResult<()> {
        self.fake.lock().log.push("stop");
        Ok(())
    }

    fn Reset(&self) -> WindowsResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetEventHandle(&self, event: HANDLE) -> WindowsResult<()> {
        self.fake.lock().event = event.0 as usize;
        Ok(())
    }

    fn GetService(&self, iid: *const GUID, output: *mut *mut c_void) -> WindowsResult<()> {
        let fake = self.fake.clone();
        // SAFETY: `iid`は有効で、`output`は書き込み可能である。
        unsafe {
            *output = match *iid {
                IAudioRenderClient::IID => IAudioRenderClient::from(FakeRender(fake)).into_raw(),
                IAudioClock::IID => IAudioClock::from(FakeClock(fake)).into_raw(),
                _ => return Err(E_NOTIMPL.into()),
            };
        }
        Ok(())
    }
}

#[implement(IAudioRenderClient)]
struct FakeRender(Fake);

impl IAudioRenderClient_Impl for FakeRender_Impl {
    fn GetBuffer(&self, frames: u32) -> WindowsResult<*mut u8> {
        let mut state = self.0.lock();
        if frames > state.buffer_frames {
            return Err(AUDCLNT_E_BUFFER_SIZE_ERROR.into());
        }
        state.memory.fill(0x55);
        Ok(state.memory.as_mut_ptr())
    }

    fn ReleaseBuffer(&self, frames: u32, flags: u32) -> WindowsResult<()> {
        assert_eq!(flags, 0);
        let mut state = self.0.lock();
        state.released.push(frames);
        state.log.push("release");
        state
            .release_error
            .map_or(Ok(()), |error| Err(error.into()))
    }
}

#[implement(IAudioClock)]
struct FakeClock(Fake);

impl IAudioClock_Impl for FakeClock_Impl {
    fn GetFrequency(&self) -> WindowsResult<u64> {
        Ok(self.0.lock().frequency)
    }

    fn GetPosition(&self, position: *mut u64, _: *mut u64) -> WindowsResult<()> {
        // SAFETY: 書き込み可能なポインターが渡される。
        unsafe { *position = self.0.lock().position };
        Ok(())
    }

    fn GetCharacteristics(&self) -> WindowsResult<u32> {
        Err(E_NOTIMPL.into())
    }
}

/// 値が1つずつ違う音。
fn ramp(len: usize) -> Vec<[f32; 2]> {
    (0..len)
        .map(|index| [index as f32 / 256.0, -(index as f32) / 512.0])
        .collect()
}

#[test]
fn 共有モードで空いている分だけ渡す() {
    let fake = Fake::new();
    let result = fake.run(&SHARED, 44100, |stream| {
        assert_eq!(
            fake.lock().initialized,
            [Initialized {
                mode: AUDCLNT_SHAREMODE_SHARED,
                // イベントで知らせ、周波数と形式をOSが変換する。
                flags: 0x0004_0000 | 0x8000_0000 | 0x0800_0000,
                duration: DEFAULT_PERIOD,
                period: 0,
                format: (44100, 32, 32, true),
            }]
        );
        assert_eq!(stream.demand(), Ok(Demand::Frames(100)));
        stream.submit(&ramp(100)).unwrap();
        fake.lock().padding = Some(100);
        assert_eq!(stream.demand(), Ok(Demand::Wait));
        fake.lock().padding = Some(97);
        assert_eq!(stream.demand(), Ok(Demand::Frames(3)));
        stream
            .submit(&[[0.5, -2.0], [0.25, 1.0], [0.0, 0.125]])
            .unwrap();
        let expected = [0.5_f32, -2.0, 0.25, 1.0, 0.0, 0.125].map(f32::to_le_bytes);
        let state = fake.lock();
        assert_eq!(state.memory[..24], *expected.as_flattened());
        // 求められた分の外には書かない。
        assert_eq!(state.memory[24..28], [0x55; 4]);
        Ok(())
    });
    assert_eq!(result, Ok(()));
    let state = fake.lock();
    assert_eq!(state.released, [100, 3]);
    // 最初の音を渡してから、1回だけ始める。
    assert_eq!(
        state.log,
        [
            "register",
            "endpoint",
            "activate",
            "release",
            "start",
            "release",
            "stop",
            "unregister"
        ]
    );
}

#[test]
fn 再生し終えた数を換算する() {
    let fake = Fake::new();
    fake.lock().frequency = 48000 * 8;
    let result = fake.run(&SHARED, 44100, |stream| {
        assert_eq!(stream.played(), Ok(0));
        // 機器での2.5秒。掛け算が64ビットを超えても、正しく計算する。
        fake.lock().position = 48000 * 8 * 5 / 2;
        assert_eq!(stream.played(), Ok(110_250));
        fake.lock().position = 48000 * 8 * 10_000_000_000;
        assert_eq!(stream.played(), Ok(441_000_000_000_000));
        Ok(())
    });
    assert_eq!(result, Ok(()));
}

#[test]
fn 再生し終えた数を混ぜる周波数で数える() {
    let fake = Fake::new();
    {
        let mut state = fake.lock();
        state.supported = vec![(88200, 16, 16, false)];
        state.frequency = 88200;
        state.position = 88200 * 3;
    }
    let result = fake.run(&EXCLUSIVE, 44100, |stream| {
        assert_eq!(stream.played(), Ok(44100 * 3));
        Ok(())
    });
    assert_eq!(result, Ok(()));
}

#[test]
fn 音を渡せなければエラーにする() {
    let fake = Fake::new();
    let result = fake.run(&SHARED, 44100, |stream| {
        // 求める前と、空きがないときは、渡さない。
        let error = OsError::new("IAudioRenderClient::GetBuffer", E_UNEXPECTED);
        assert_eq!(stream.submit(&[]), Err(error.clone()));
        fake.lock().padding = Some(100);
        stream.demand().unwrap();
        assert_eq!(stream.submit(&[]), Err(error));

        fake.lock().padding = Some(0);
        stream.demand().unwrap();
        fake.lock().start_error = Some(E_FAIL);
        assert_eq!(
            stream.submit(&ramp(100)),
            Err(OsError::new("IAudioClient::Start", E_FAIL))
        );
        fake.lock().release_error = Some(E_FAIL);
        assert_eq!(
            stream.submit(&ramp(100)),
            Err(OsError::new("IAudioRenderClient::ReleaseBuffer", E_FAIL))
        );
        Ok(())
    });
    assert_eq!(result, Ok(()));
}

#[test]
fn 周期を設定する() {
    for (period, expected) in [
        (Duration::from_millis(5), 50_000),
        (Duration::from_nanos(4_000_199), 40_001),
        // 機器の最短の周期より短くしない。
        (Duration::from_millis(1), MINIMUM_PERIOD),
        (Duration::ZERO, MINIMUM_PERIOD),
    ] {
        for exclusive in [false, true] {
            let fake = Fake::new();
            fake.lock().supported = vec![(44100, 16, 16, false)];
            let backend = Wasapi {
                exclusive,
                device_period: Some(period),
            };
            fake.run(&backend, 44100, |_| Ok(())).unwrap();
            let initialized = fake.lock().initialized[0];
            assert_eq!(initialized.duration, expected);
            assert_eq!(initialized.period, if exclusive { expected } else { 0 });
        }
    }
}

#[test]
fn 排他モードでは知らせのたびに全体を渡す() {
    let fake = Fake::new();
    fake.lock().supported = vec![(44100, 16, 16, false)];
    let result = fake.run(&EXCLUSIVE, 44100, |stream| {
        assert_eq!(
            fake.lock().initialized,
            [Initialized {
                mode: AUDCLNT_SHAREMODE_EXCLUSIVE,
                flags: 0x0004_0000,
                duration: DEFAULT_PERIOD,
                period: DEFAULT_PERIOD,
                format: (44100, 16, 16, false),
            }]
        );
        // 始めの1回は、知らせがなくても渡す。
        assert_eq!(stream.demand(), Ok(Demand::Frames(100)));
        stream.submit(&vec![[0.5, -0.5]; 100]).unwrap();
        assert_eq!(fake.lock().memory[..4], [0x00, 0x40, 0x00, 0xC0]);
        assert_eq!(stream.demand(), Ok(Demand::Wait));
        stream.wait(Duration::ZERO);
        assert_eq!(stream.demand(), Ok(Demand::Wait));
        fake.set_event();
        stream.wait(Duration::from_secs(10));
        assert_eq!(stream.demand(), Ok(Demand::Frames(100)));
        Ok(())
    });
    assert_eq!(result, Ok(()));
}

#[test]
fn 排他モードで知らせが来なければエラーにする() {
    let fake = Fake::new();
    fake.lock().supported = vec![(44100, 16, 16, false)];
    let result = fake.run(&EXCLUSIVE, 44100, |stream| {
        // 知らせがあれば、待った時間を数え直す。
        for count in 0..2 {
            for _ in 0..120 {
                assert_ne!(stream.demand(), Err(timeout()), "{count}回目");
                stream.wait(Duration::from_millis(10));
            }
            fake.set_event();
            stream.wait(Duration::from_secs(10));
        }
        assert_eq!(stream.demand(), Ok(Demand::Frames(100)));
        for _ in 0..200 {
            assert_ne!(stream.demand(), Err(timeout()));
            stream.wait(Duration::from_millis(10));
        }
        stream.demand().map(drop)
    });
    assert_eq!(result, Err(timeout()));
}

fn timeout() -> OsError {
    OsError::new("WASAPIの排他モード", ERROR_TIMEOUT.to_hresult())
}

#[test]
fn 排他モードで対応する形式を探す() {
    let fake = Fake::new();
    fake.lock().supported = vec![(96000, 32, 24, false), (48000, 32, 32, true)];
    let result = fake.run(&EXCLUSIVE, 88200, |stream| {
        assert!(matches!(stream.demand(), Ok(Demand::Frames(_))));
        Ok(())
    });
    assert_eq!(result, Ok(()));
    // 設定した周波数を先に試し、その後は、重ねずに決まった順に試す。
    let samples = [
        (16, 16, false),
        (24, 24, false),
        (32, 24, false),
        (32, 32, false),
        (32, 32, true),
    ];
    let expected: Vec<_> = [88200, 44100, 48000]
        .into_iter()
        .flat_map(|rate| samples.map(|(bits, valid, float)| (rate, bits, valid, float)))
        .collect();
    let state = fake.lock();
    assert_eq!(state.checked, expected);
    assert_eq!(state.initialized[0].format, (48000, 32, 32, true));
}

#[test]
fn 排他モードですべての周波数を試す() {
    let fake = Fake::new();
    // 近い形式を提案する`S_FALSE`も、対応していないものとする。
    fake.lock().unsupported = S_FALSE;
    let result = fake.run(&EXCLUSIVE, 12345, |_| unreachable!());
    let error = OsError::new(
        "IAudioClient::IsFormatSupported",
        AUDCLNT_E_UNSUPPORTED_FORMAT,
    );
    assert_eq!(result, Err(error));
    let mut rates: Vec<_> = fake.lock().checked.iter().map(|format| format.0).collect();
    rates.dedup();
    assert_eq!(rates, [12345, 44100, 48000, 88200, 96000, 176_400, 192_000]);
}

#[test]
fn 周波数が違えば変換して渡す() {
    let fake = Fake::new();
    fake.lock().supported = vec![(88200, 32, 32, true)];
    let result = fake.run(&EXCLUSIVE, 44100, |stream| {
        // 88200Hzの100フレームは、44100Hzの50フレームから作る。
        assert_eq!(stream.demand(), Ok(Demand::Frames(50)));
        let frames = ramp(50);
        stream.submit(&frames).unwrap();
        let state = fake.lock();
        let read = |index: usize| {
            let bytes = state.memory[index * 4..][..4].try_into().unwrap();
            f32::from_le_bytes(bytes)
        };
        // 始めの2フレームは無音で、その後は、元の標本と、隣との中間の値が並ぶ。
        for index in 4..100 {
            let expected = (index as f32 - 4.0) / 2.0;
            assert_eq!(read(index * 2), expected / 256.0);
            assert_eq!(read(index * 2 + 1), -expected / 512.0);
        }
        Ok(())
    });
    assert_eq!(result, Ok(()));
    assert_eq!(fake.lock().released, [100]);
}

#[test]
fn 機器が求める大きさに合わせて開き直す() {
    let fake = Fake::new();
    {
        let mut state = fake.lock();
        state.supported = vec![(44100, 16, 16, false)];
        state.initialize_errors = vec![AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED];
        state.buffer_frames = 448;
    }
    fake.run(&EXCLUSIVE, 44100, |_| Ok(())).unwrap();
    let state = fake.lock();
    let durations: Vec<_> = state.initialized.iter().map(|it| it.duration).collect();
    // 448フレームは10.158730...ミリ秒。100ナノ秒の単位に丸める。
    assert_eq!(durations, [DEFAULT_PERIOD, 101_587]);
    assert_eq!(state.initialized[1].period, 101_587);
}

#[test]
fn 周期を四捨五入する() {
    // 48000Hzの128フレームは2.6666...ミリ秒。
    assert_eq!(aligned_period(128, 48000), 26667);
    assert_eq!(aligned_period(448, 44100), 101_587);
    assert_eq!(aligned_period(480, 48000), 100_000);
}

#[test]
fn 初期化に失敗すると次の形式を試す() {
    let fake = Fake::new();
    {
        let mut state = fake.lock();
        state.supported = vec![(44100, 16, 16, false), (44100, 24, 24, false)];
        state.initialize_errors = vec![AUDCLNT_E_UNSUPPORTED_FORMAT];
    }
    fake.run(&EXCLUSIVE, 44100, |_| Ok(())).unwrap();
    let state = fake.lock();
    let formats: Vec<_> = state.initialized.iter().map(|it| it.format).collect();
    assert_eq!(formats, [(44100, 16, 16, false), (44100, 24, 24, false)]);
}

#[test]
fn 排他モードを使えない原因を返す() {
    for code in [
        AUDCLNT_E_DEVICE_INVALIDATED,
        AUDCLNT_E_DEVICE_IN_USE,
        AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED,
        AUDCLNT_E_SERVICE_NOT_RUNNING,
    ] {
        let fake = Fake::new();
        {
            let mut state = fake.lock();
            state.supported = vec![(44100, 24, 24, false), (44100, 32, 32, false)];
            state.initialize_errors = vec![code];
        }
        let result = fake.run(&EXCLUSIVE, 44100, |_| unreachable!());
        assert_eq!(result, Err(OsError::new("IAudioClient::Initialize", code)));
        // ほかの形式は試さない。
        assert_eq!(fake.lock().initialized.len(), 1);

        // 対応しているかを調べるときも、同じように扱う。
        let fake = Fake::new();
        fake.lock().unsupported = code;
        let result = fake.run(&EXCLUSIVE, 44100, |_| unreachable!());
        let error = OsError::new("IAudioClient::IsFormatSupported", code);
        assert_eq!(result, Err(error));
        assert_eq!(fake.lock().checked.len(), 1);
    }
}

#[test]
fn 既定の機器が変わると開き直す() {
    let fake = Fake::new();
    let result = fake.run(&SHARED, 44100, |stream| {
        // 入力の機器と、ほかの用途の機器では、開き直さない。
        fake.change_default_device(eCapture, eConsole);
        fake.change_default_device(eRender, eMultimedia);
        assert_eq!(stream.demand(), Ok(Demand::Frames(100)));
        fake.change_default_device(eRender, eConsole);
        // 待っていれば、すぐに戻る。
        let start = std::time::Instant::now();
        stream.wait(Duration::from_secs(30));
        assert!(start.elapsed() < Duration::from_secs(20));
        assert_eq!(stream.demand(), Ok(Demand::Reopen));
        Ok(())
    });
    assert_eq!(result, Ok(()));
}

#[test]
fn 取り外された機器をエラーにする() {
    for backend in [SHARED, EXCLUSIVE] {
        let fake = Fake::new();
        fake.lock().supported = vec![(44100, 16, 16, false)];
        let result = fake.run(&backend, 44100, |stream| {
            fake.lock().padding = None;
            stream.demand().map(drop)
        });
        assert_eq!(
            result,
            Err(OsError::new(
                "IAudioClient::GetCurrentPadding",
                AUDCLNT_E_DEVICE_INVALIDATED
            ))
        );
        // 失敗しても、止めて、登録を解除する。
        assert_eq!(fake.lock().log[3..], ["stop", "unregister"]);
    }
}

#[test]
fn 開いた後の処理のエラーをそのまま返す() {
    let error = OsError::new("試験", E_FAIL);
    let result = Fake::new().run(&SHARED, 44100, |_| Err(error.clone()));
    assert_eq!(result, Err(error));
}

#[test]
fn 標本を機器の形式に変換する() {
    let encode = |sample, block_align| {
        let format = Format {
            samples_per_sec: 48000,
            sample,
        };
        assert_eq!(format.block_align(), block_align);
        let mut bytes = vec![0x55; block_align * 2];
        format.encode(&[[0.5, -1.0], [2.0, 1.0 / 8_388_608.0]], &mut bytes);
        bytes
    };
    assert_eq!(encode(Sample::I16, 4), [0, 0x40, 0, 0x80, 0xFF, 0x7F, 0, 0]);
    assert_eq!(
        encode(Sample::I24, 6),
        [0, 0, 0x40, 0, 0, 0x80, 0xFF, 0xFF, 0x7F, 1, 0, 0]
    );
    // 下位の8ビットは、いつも0にする。
    assert_eq!(
        encode(Sample::I24In32, 8),
        [
            0, 0, 0, 0x40, 0, 0, 0, 0x80, 0, 0xFF, 0xFF, 0x7F, 0, 1, 0, 0
        ]
    );
    assert_eq!(
        encode(Sample::I32, 8),
        [
            0, 0, 0, 0x40, 0, 0, 0, 0x80, 0xFF, 0xFF, 0xFF, 0x7F, 0, 1, 0, 0
        ]
    );
}
