//! WASAPI(Windows Audio Session API)による出力。

use std::{
    slice,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use dxrust_core::{RateConverter, SampleFormat};
use windows::{
    Win32::{
        Foundation::{E_UNEXPECTED, ERROR_TIMEOUT, S_OK},
        Media::Audio::{
            AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED,
            AUDCLNT_E_DEVICE_IN_USE,
            AUDCLNT_E_DEVICE_INVALIDATED,
            AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED,
            AUDCLNT_E_SERVICE_NOT_RUNNING,
            AUDCLNT_E_UNSUPPORTED_FORMAT,
            AUDCLNT_SHAREMODE_EXCLUSIVE,
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            DEVICE_STATE,
            EDataFlow,
            ERole,
            IAudioClient,
            IAudioClock,
            IAudioRenderClient,
            IMMDevice,
            IMMDeviceEnumerator,
            IMMNotificationClient,
            IMMNotificationClient_Impl,
            MMDeviceEnumerator,
            WAVEFORMATEX,
            WAVEFORMATEXTENSIBLE,
            WAVEFORMATEXTENSIBLE_0,
            eConsole,
            eRender,
        },
        System::Com::{CLSCTX_ALL, CoCreateInstance},
    },
    core::{GUID, HRESULT, PCWSTR, implement},
};

use super::{Backend, Body, Demand, OutputStream, event::Event, format::stereo_format};
use crate::{
    com::Com,
    error::{OsError, OsResultExt as _},
};

/// 続きの形式が`WAVEFORMATEXTENSIBLE`であることを表す形式タグ。
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// 左右のスピーカー(`SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT`)。
const FRONT_SPEAKERS: u32 = 0b11;

/// 標本が整数であることを表す識別子(`KSDATAFORMAT_SUBTYPE_PCM`)。
const SUBTYPE_PCM: GUID = GUID::from_u128(0x0000_0001_0000_0010_8000_00aa_0038_9b71);

/// 標本が浮動小数点数であることを表す識別子(`KSDATAFORMAT_SUBTYPE_IEEE_FLOAT`)。
const SUBTYPE_FLOAT: GUID = GUID::from_u128(0x0000_0003_0000_0010_8000_00aa_0038_9b71);

/// 排他モードで、機器からの知らせがないときに、使えないと判断するまでの時間。
const MAX_SILENCE: Duration = Duration::from_secs(2);

/// 排他モードで、求められた周波数が使えないときに試す周波数。原典と同じ順。
const SAMPLE_RATES: [u32; 6] = [44100, 48000, 88200, 96000, 176_400, 192_000];

/// 排他モードで、1つの周波数について試す標本の形式。原典と同じ順。
const SAMPLES: [Sample; 5] = [
    Sample::I16,
    Sample::I24,
    Sample::I24In32,
    Sample::I32,
    Sample::F32,
];

/// OSの既定の機器に、WASAPIで出力する。
#[derive(Debug)]
pub(crate) struct Wasapi {
    /// 機器を占有する、排他モードを使うか。
    pub(crate) exclusive: bool,
    /// 排他モードでは音を渡す周期、共有モードではためておく音の長さ。`None`なら、機器の既定の周期とする。
    pub(crate) device_period: Option<Duration>,
}

impl Backend for Wasapi {
    fn run(&self, samples_per_sec: u32, body: Body<'_>) -> Result<(), OsError> {
        let _com = Com::initialize_multithreaded()?;
        // SAFETY: COMを初期化したスレッドで、OSのクラスのオブジェクトを作る。
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .os("CoCreateInstance")?;
        self.run_with(&enumerator, samples_per_sec, body)
    }
}

impl Wasapi {
    fn run_with(
        &self,
        enumerator: &IMMDeviceEnumerator,
        samples_per_sec: u32,
        body: Body<'_>,
    ) -> Result<(), OsError> {
        let signal = Arc::new(Signal {
            event: Event::new()?,
            is_device_changed: AtomicBool::new(false),
        });
        // 機器を得てから変わったことを見逃さないように、先に登録する。
        let _registration = Registration::new(enumerator, &signal)?;
        // SAFETY: `enumerator`は有効である。
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
            .os("GetDefaultAudioEndpoint")?;
        let opened = if self.exclusive {
            self.open_exclusive(&device, samples_per_sec)?
        } else {
            self.open_shared(&device, samples_per_sec)?
        };
        let mut stream = Stream::new(opened, signal, samples_per_sec, self.exclusive)?;
        body(&mut stream)
    }

    fn open_shared(&self, device: &IMMDevice, samples_per_sec: u32) -> Result<Opened, OsError> {
        let client = activate(device)?;
        let format = Format {
            samples_per_sec,
            sample: Sample::F32,
        };
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let period = self.period(&client)?;
        let wave_format = format.to_wave_format();
        // SAFETY: `wave_format`は、呼び出しの間有効な、正しい形式である。
        unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                period,
                0,
                (&raw const wave_format).cast(),
                None,
            )
        }
        .os("IAudioClient::Initialize")?;
        Ok(Opened { client, format })
    }

    /// 機器が対応する形式を探して、排他モードで開く。
    fn open_exclusive(&self, device: &IMMDevice, samples_per_sec: u32) -> Result<Opened, OsError> {
        let mut client = activate(device)?;
        let period = self.period(&client)?;
        let mut first_error = None;
        for format in exclusive_formats(samples_per_sec) {
            let result = check_format(&client, format)
                .and_then(|()| initialize_exclusive(device, &mut client, format, period));
            match result {
                Ok(()) => return Ok(Opened { client, format }),
                Err(error) if is_fatal(&error) => return Err(error),
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        Err(first_error.unwrap_or_else(|| {
            OsError::new("IAudioClient::Initialize", AUDCLNT_E_UNSUPPORTED_FORMAT)
        }))
    }

    /// 音を渡す周期を、100ナノ秒の単位で返す。
    fn period(&self, client: &IAudioClient) -> Result<i64, OsError> {
        let (mut default, mut minimum) = (0, 0);
        // SAFETY: 2つの出力は、書き込み可能である。
        unsafe { client.GetDevicePeriod(Some(&mut default), Some(&mut minimum)) }
            .os("IAudioClient::GetDevicePeriod")?;
        Ok(match self.device_period {
            Some(period) => minimum.max(i64::try_from(period.as_nanos() / 100).unwrap_or(i64::MAX)),
            None => default,
        })
    }
}

fn activate(device: &IMMDevice) -> Result<IAudioClient, OsError> {
    // SAFETY: `device`は有効で、引数は省略できる。
    unsafe { device.Activate(CLSCTX_ALL, None) }.os("IMMDevice::Activate")
}

/// 排他モードで試す形式を、試す順に返す。
fn exclusive_formats(samples_per_sec: u32) -> impl Iterator<Item = Format> {
    let others = SAMPLE_RATES
        .into_iter()
        .filter(move |&rate| rate != samples_per_sec);
    std::iter::once(samples_per_sec)
        .chain(others)
        .flat_map(|samples_per_sec| {
            SAMPLES.map(|sample| Format {
                samples_per_sec,
                sample,
            })
        })
}

/// 機器が、排他モードで`format`に対応しているかを調べる。
fn check_format(client: &IAudioClient, format: Format) -> Result<(), OsError> {
    let wave_format = format.to_wave_format();
    // SAFETY: `wave_format`は、呼び出しの間有効な、正しい形式である。
    let result = unsafe {
        client.IsFormatSupported(
            AUDCLNT_SHAREMODE_EXCLUSIVE,
            (&raw const wave_format).cast(),
            None,
        )
    };
    match result {
        S_OK => Ok(()),
        // 近い形式を提案されても、使わない。
        result if result.is_ok() => Err(AUDCLNT_E_UNSUPPORTED_FORMAT),
        result => Err(result),
    }
    .map_err(|error| OsError::new("IAudioClient::IsFormatSupported", error))
}

/// 初期化する。失敗しても、`client`は、まだ初期化していないものになる。
fn initialize_exclusive(
    device: &IMMDevice,
    client: &mut IAudioClient,
    format: Format,
    period: i64,
) -> Result<(), OsError> {
    let wave_format = format.to_wave_format();
    let initialize = |client: &IAudioClient, period| {
        // SAFETY: `wave_format`は、呼び出しの間有効な、正しい形式である。
        unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_EXCLUSIVE,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                period,
                period,
                (&raw const wave_format).cast(),
                None,
            )
        }
    };
    let mut result = initialize(client, period);
    if let Err(error) = &result
        && error.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED
    {
        // 機器に合わせて切り上げた大きさから、周期を計算し直す。
        // SAFETY: このエラーの直後だけは、初期化に失敗した`client`から、切り上げた大きさを得られる。
        let frames = unsafe { client.GetBufferSize() }.os("IAudioClient::GetBufferSize")?;
        *client = activate(device)?;
        result = initialize(client, aligned_period(frames, format.samples_per_sec));
    }
    if result.is_err() {
        // 失敗した`client`は、使い直せない。
        *client = activate(device)?;
    }
    result.os("IAudioClient::Initialize")
}

/// `frames`フレームの長さを、100ナノ秒の単位に丸める。
fn aligned_period(frames: u32, samples_per_sec: u32) -> i64 {
    let rate = i64::from(samples_per_sec);
    (i64::from(frames) * 10_000_000 + rate / 2) / rate
}

/// ほかの形式を試しても使えないエラーか。
fn is_fatal(error: &OsError) -> bool {
    [
        AUDCLNT_E_DEVICE_INVALIDATED,
        AUDCLNT_E_DEVICE_IN_USE,
        AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED,
        AUDCLNT_E_SERVICE_NOT_RUNNING,
    ]
    .contains(&HRESULT(error.code()))
}

/// 機器に渡す標本の形式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sample {
    I16,
    I24,
    /// 32ビットのうち、上位の24ビットだけを使う整数。
    I24In32,
    I32,
    F32,
}

/// 機器に渡すステレオの音の形式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Format {
    samples_per_sec: u32,
    sample: Sample,
}

impl Format {
    fn block_align(self) -> usize {
        stereo_format(self.samples_per_sec, self.container())
            .nBlockAlign
            .into()
    }

    /// 同じバイト数で並ぶ形式。
    fn container(self) -> SampleFormat {
        match self.sample {
            Sample::I16 => SampleFormat::I16,
            Sample::I24 => SampleFormat::I24,
            Sample::I24In32 | Sample::I32 => SampleFormat::I32,
            Sample::F32 => SampleFormat::F32,
        }
    }

    fn to_wave_format(self) -> WAVEFORMATEXTENSIBLE {
        let format = stereo_format(self.samples_per_sec, self.container());
        WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE,
                cbSize: (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16,
                ..format
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: match self.sample {
                    Sample::I24In32 => 24,
                    _ => format.wBitsPerSample,
                },
            },
            dwChannelMask: FRONT_SPEAKERS,
            SubFormat: match self.sample {
                Sample::F32 => SUBTYPE_FLOAT,
                _ => SUBTYPE_PCM,
            },
        }
    }

    /// `frames`を変換して、`bytes`に書き込む。
    fn encode(self, frames: &[[f32; 2]], bytes: &mut [u8]) {
        let samples = frames.as_flattened();
        if self.sample == Sample::I24In32 {
            for (sample, bytes) in samples.iter().zip(bytes.as_chunks_mut::<4>().0) {
                bytes[0] = 0;
                SampleFormat::I24.encode(slice::from_ref(sample), &mut bytes[1..]);
            }
        } else {
            self.container().encode(samples, bytes);
        }
    }
}

/// 音を出力するスレッドへの知らせ。
#[derive(Debug)]
struct Signal {
    /// 音を渡せるときと、既定の機器が変わったときに知らせる。
    event: Event,
    is_device_changed: AtomicBool,
}

/// 既定の機器が変わったことを受け取る。
#[implement(IMMNotificationClient)]
struct Watcher(Arc<Signal>);

impl IMMNotificationClient_Impl for Watcher_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        if flow == eRender && role == eConsole {
            self.0.is_device_changed.store(true, Ordering::Release);
            self.0.event.set();
        }
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _: &PCWSTR,
        _: &windows::Win32::Foundation::PROPERTYKEY,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

/// [`Watcher`]の登録。破棄すると、登録を解除する。
struct Registration<'a> {
    enumerator: &'a IMMDeviceEnumerator,
    watcher: IMMNotificationClient,
}

impl<'a> Registration<'a> {
    fn new(enumerator: &'a IMMDeviceEnumerator, signal: &Arc<Signal>) -> Result<Self, OsError> {
        let watcher = IMMNotificationClient::from(Watcher(Arc::clone(signal)));
        // SAFETY: `watcher`は、`Drop`で登録を解除するまで生きている。
        unsafe { enumerator.RegisterEndpointNotificationCallback(&watcher) }
            .os("RegisterEndpointNotificationCallback")?;
        Ok(Self {
            enumerator,
            watcher,
        })
    }
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        // SAFETY: `new`で登録したものを、1回だけ解除する。登録したものでは失敗しない。
        let _ = unsafe {
            self.enumerator
                .UnregisterEndpointNotificationCallback(&self.watcher)
        };
    }
}

/// 初期化した機器。
struct Opened {
    client: IAudioClient,
    format: Format,
}

/// 音を渡す頃合いの決め方。
#[derive(Debug)]
enum Mode {
    /// いつも、空いている分を渡す。
    Shared,
    /// 知らせがあるたびに、バッファ全体を渡す。
    Exclusive {
        is_ready: bool,
        /// 知らせを待っている時間。
        waited: Duration,
    },
}

struct Stream {
    client: IAudioClient,
    render: IAudioRenderClient,
    clock: IAudioClock,
    /// `clock`の、1秒当たりの値。
    clock_frequency: u64,
    signal: Arc<Signal>,
    format: Format,
    buffer_frames: u32,
    mode: Mode,
    is_started: bool,
    samples_per_sec: u32,
    /// 機器の周波数が`samples_per_sec`と異なるときに使う。
    converter: Option<RateConverter>,
    /// `demand`で決めた、機器に渡すフレームの数。
    requested: u32,
    /// 周波数を変換した音。
    converted: Vec<[f32; 2]>,
}

impl Stream {
    fn new(
        Opened { client, format }: Opened,
        signal: Arc<Signal>,
        samples_per_sec: u32,
        exclusive: bool,
    ) -> Result<Self, OsError> {
        // SAFETY: `client`は初期化済みである。`event`は、`client`より後に破棄する。
        let (buffer_frames, render, clock, clock_frequency) = unsafe {
            client
                .SetEventHandle(signal.event.handle())
                .os("IAudioClient::SetEventHandle")?;
            let clock: IAudioClock = client.GetService().os("IAudioClient::GetService")?;
            (
                client.GetBufferSize().os("IAudioClient::GetBufferSize")?,
                client.GetService().os("IAudioClient::GetService")?,
                clock.clone(),
                clock.GetFrequency().os("IAudioClock::GetFrequency")?,
            )
        };
        let mode = if exclusive {
            Mode::Exclusive {
                is_ready: true,
                waited: Duration::ZERO,
            }
        } else {
            Mode::Shared
        };
        Ok(Self {
            client,
            render,
            clock,
            clock_frequency,
            signal,
            format,
            buffer_frames,
            mode,
            is_started: false,
            samples_per_sec,
            converter: (format.samples_per_sec != samples_per_sec)
                .then(|| RateConverter::new(samples_per_sec, format.samples_per_sec)),
            requested: 0,
            converted: Vec::new(),
        })
    }
}

impl OutputStream for Stream {
    fn demand(&mut self) -> Result<Demand, OsError> {
        if self.signal.is_device_changed.load(Ordering::Acquire) {
            return Ok(Demand::Reopen);
        }
        // 機器が取り外されると、ここで失敗する。
        // SAFETY: `client`は初期化済みである。
        let padding =
            unsafe { self.client.GetCurrentPadding() }.os("IAudioClient::GetCurrentPadding")?;
        self.requested = match self.mode {
            Mode::Shared => self.buffer_frames.saturating_sub(padding),
            Mode::Exclusive { waited, .. } if waited >= MAX_SILENCE => {
                return Err(OsError::new(
                    "WASAPIの排他モード",
                    ERROR_TIMEOUT.to_hresult(),
                ));
            }
            Mode::Exclusive { is_ready: true, .. } => self.buffer_frames,
            Mode::Exclusive { .. } => 0,
        };
        let requested = self.requested as usize;
        Ok(match &self.converter {
            _ if requested == 0 => Demand::Wait,
            Some(converter) => Demand::Frames(converter.needed(requested)),
            None => Demand::Frames(requested),
        })
    }

    fn submit(&mut self, frames: &[[f32; 2]]) -> Result<(), OsError> {
        if self.requested == 0 {
            return Err(OsError::new("IAudioRenderClient::GetBuffer", E_UNEXPECTED));
        }
        let requested = self.requested as usize;
        let frames = match &mut self.converter {
            Some(converter) => {
                self.converted.resize(requested, [0.0; 2]);
                converter.convert(frames, &mut self.converted);
                &self.converted
            }
            None => frames,
        };
        // SAFETY: `render`は、初期化済みの`client`から得た。
        let buffer =
            unsafe { self.render.GetBuffer(self.requested) }.os("IAudioRenderClient::GetBuffer")?;
        // SAFETY: `GetBuffer`に成功したので、`ReleaseBuffer`まで、`requested`フレーム分を書き込める。
        let bytes =
            unsafe { slice::from_raw_parts_mut(buffer, requested * self.format.block_align()) };
        self.format.encode(frames, bytes);
        // SAFETY: `GetBuffer`と同じ数を渡し、この後は`buffer`を使わない。
        unsafe { self.render.ReleaseBuffer(self.requested, 0) }
            .os("IAudioRenderClient::ReleaseBuffer")?;
        if let Mode::Exclusive { is_ready, .. } = &mut self.mode {
            *is_ready = false;
        }
        if !self.is_started {
            // 始めに雑音や無音が入らないように、最初の音を渡してから始める。
            // SAFETY: `client`は初期化済みで、イベントを設定してある。
            unsafe { self.client.Start() }.os("IAudioClient::Start")?;
            self.is_started = true;
        }
        Ok(())
    }

    fn played(&mut self) -> Result<u64, OsError> {
        let mut position = 0;
        // SAFETY: `position`は書き込み可能である。
        unsafe { self.clock.GetPosition(&mut position, None) }.os("IAudioClock::GetPosition")?;
        let frames = u128::from(position) * u128::from(self.samples_per_sec)
            / u128::from(self.clock_frequency.max(1));
        Ok(u64::try_from(frames).unwrap_or(u64::MAX))
    }

    fn wait(&mut self, timeout: Duration) {
        let is_signaled = self.signal.event.wait(timeout);
        if let Mode::Exclusive { is_ready, waited } = &mut self.mode {
            if is_signaled {
                *is_ready = true;
                *waited = Duration::ZERO;
            } else {
                *waited += timeout;
            }
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: `client`は初期化済みである。始めていなければ、何もしない。
        // 失敗するのは取り外されたときなどで、ほかにできることはない。
        let _ = unsafe { self.client.Stop() };
    }
}

#[cfg(test)]
mod tests;
