//! ACM(Audio Compression Manager)による、WAVファイルの中の圧縮した音の復号。

use std::{
    io::{Read, Seek, SeekFrom},
    ops::Range,
    sync::OnceLock,
};

use dxrust_core::{FileRead, PacketDecoder, SampleFormat, SoundDataError, SoundFormat, WavInfo};
use windows::{
    Win32::Media::Audio::{
        ACM_FORMATSUGGESTF_WFORMATTAG,
        ACM_STREAMCONVERTF_BLOCKALIGN,
        ACM_STREAMOPENF_NONREALTIME,
        ACM_STREAMSIZEF_SOURCE,
        ACMSTREAMHEADER,
        HACMDRIVER,
        HACMSTREAM,
        WAVE_FORMAT_PCM,
        WAVEFILTER,
        WAVEFORMATEX,
    },
    core::{PCSTR, s, w},
};

use super::codec::ThreadBound;
use crate::dll::load;

/// 1度に復号する、おおよそのバイト数。
const CHUNK_BYTES: usize = 4096;

/// 形式の情報の後ろに置く、0のバイト数。
///
/// 形式の情報が短い壊れたファイルを、コーデックが大きさを確かめずに読んでも、確保した範囲を越えないようにする。
const FORMAT_PADDING: usize = 256;

type FormatSuggestFn =
    unsafe extern "system" fn(HACMDRIVER, *mut WAVEFORMATEX, *mut WAVEFORMATEX, u32, u32) -> u32;
type StreamOpenFn = unsafe extern "system" fn(
    *mut HACMSTREAM,
    HACMDRIVER,
    *mut WAVEFORMATEX,
    *mut WAVEFORMATEX,
    *mut WAVEFILTER,
    usize,
    usize,
    u32,
) -> u32;
type StreamCloseFn = unsafe extern "system" fn(HACMSTREAM, u32) -> u32;
type StreamSizeFn = unsafe extern "system" fn(HACMSTREAM, u32, *mut u32, u32) -> u32;
type StreamHeaderFn = unsafe extern "system" fn(HACMSTREAM, *mut ACMSTREAMHEADER, u32) -> u32;

/// 使うときに読み込む、`msacm32.dll`の関数。
#[derive(Clone, Copy)]
struct Functions {
    format_suggest: FormatSuggestFn,
    stream_open: StreamOpenFn,
    stream_close: StreamCloseFn,
    stream_size: StreamSizeFn,
    prepare_header: StreamHeaderFn,
    convert: StreamHeaderFn,
    unprepare_header: StreamHeaderFn,
}

/// DLLの関数を探す。
///
/// # Safety
///
/// [`load`]と同じ。
unsafe fn function<F: Copy>(name: PCSTR) -> Result<F, SoundDataError> {
    // SAFETY: 呼び出し側が約束する。
    unsafe { load(w!("msacm32.dll"), name) }.map_err(|error| SoundDataError::CodecUnavailable {
        operation: error.operation(),
        code: error.code(),
    })
}

impl Functions {
    fn get() -> Result<Self, SoundDataError> {
        static FUNCTIONS: OnceLock<Functions> = OnceLock::new();
        if let Some(functions) = FUNCTIONS.get() {
            return Ok(*functions);
        }
        // SAFETY: どの型も、`msacm.h`の宣言に合わせてある。
        let functions = unsafe {
            Self {
                format_suggest: function(s!("acmFormatSuggest"))?,
                stream_open: function(s!("acmStreamOpen"))?,
                stream_close: function(s!("acmStreamClose"))?,
                stream_size: function(s!("acmStreamSize"))?,
                prepare_header: function(s!("acmStreamPrepareHeader"))?,
                convert: function(s!("acmStreamConvert"))?,
                unprepare_header: function(s!("acmStreamUnprepareHeader"))?,
            }
        };
        Ok(*FUNCTIONS.get_or_init(|| functions))
    }
}

/// 復号の失敗。
fn check(operation: &'static str, code: u32) -> Result<(), SoundDataError> {
    let code = code as i32;
    if code == 0 {
        Ok(())
    } else {
        Err(SoundDataError::Codec { operation, code })
    }
}

/// 対応するコーデックがない失敗。
fn check_available(operation: &'static str, code: u32) -> Result<(), SoundDataError> {
    let code = code as i32;
    if code == 0 {
        Ok(())
    } else {
        Err(SoundDataError::CodecUnavailable { operation, code })
    }
}

/// 変換の途中の状態。
struct AcmStream {
    functions: Functions,
    handle: HACMSTREAM,
}

impl AcmStream {
    /// `source`は、`FORMAT_PADDING`を加えた形式の情報。
    fn open(
        functions: Functions,
        source: &mut [u8],
        mut output: WAVEFORMATEX,
    ) -> Result<Self, SoundDataError> {
        let mut handle = HACMSTREAM::default();
        // SAFETY: `source`は、`cbSize`の値まで有効な形式の情報である。どの引数も書き込み可能で、
        // 2つの形式は、戻った後には使われない。
        let code = unsafe {
            (functions.stream_open)(
                &mut handle,
                HACMDRIVER::default(),
                source.as_mut_ptr().cast(),
                &mut output,
                std::ptr::null_mut(),
                0,
                0,
                ACM_STREAMOPENF_NONREALTIME,
            )
        };
        check_available("acmStreamOpen", code)?;
        Ok(Self { functions, handle })
    }

    /// `source`を変換して`output`に加え、使ったバイト数を返す。
    fn convert(&self, source: &mut [u8], output: &mut Vec<u8>) -> Result<usize, SoundDataError> {
        /// 準備したヘッダー。
        struct Prepared<'a> {
            stream: &'a AcmStream,
            header: ACMSTREAMHEADER,
        }

        impl Drop for Prepared<'_> {
            fn drop(&mut self) {
                // 失敗しても、できることはない。
                // SAFETY: 成功した準備と1対1で対応し、バッファーの位置と大きさは変えていない。
                unsafe {
                    (self.stream.functions.unprepare_header)(
                        self.stream.handle,
                        &mut self.header,
                        0,
                    );
                }
            }
        }

        let source_len = source.len() as u32;
        let mut output_len = 0;
        // SAFETY: ストリームは開いていて、`output_len`は書き込み可能である。
        let code = unsafe {
            (self.functions.stream_size)(
                self.handle,
                source_len,
                &mut output_len,
                ACM_STREAMSIZEF_SOURCE as u32,
            )
        };
        check("acmStreamSize", code)?;
        let mut converted = Vec::new();
        converted
            .try_reserve_exact(output_len as usize)
            .map_err(|_| SoundDataError::OutOfMemory)?;
        converted.resize(output_len as usize, 0_u8);

        let mut prepared = Prepared {
            stream: self,
            header: ACMSTREAMHEADER {
                cbStruct: size_of::<ACMSTREAMHEADER>() as u32,
                pbSrc: source.as_mut_ptr(),
                cbSrcLength: source_len,
                pbDst: converted.as_mut_ptr(),
                cbDstLength: output_len,
                ..Default::default()
            },
        };
        // SAFETY: 2つのバッファーは、ヘッダーに書いた大きさまで有効で、`prepared`より長く生存する。
        let code = unsafe { (self.functions.prepare_header)(self.handle, &mut prepared.header, 0) };
        if let Err(error) = check("acmStreamPrepareHeader", code) {
            // 準備できなかったヘッダーは、終了処理をしない。
            std::mem::forget(prepared);
            return Err(error);
        }
        // SAFETY: 準備したヘッダーを使う。ACM_STREAMOPENF_ASYNCを使わないので、戻るまでに変換が終わる。
        let code = unsafe {
            (self.functions.convert)(
                self.handle,
                &mut prepared.header,
                ACM_STREAMCONVERTF_BLOCKALIGN,
            )
        };
        let (used, written) = (
            prepared.header.cbSrcLengthUsed as usize,
            prepared.header.cbDstLengthUsed as usize,
        );
        drop(prepared);
        check("acmStreamConvert", code)?;
        converted.truncate(written);
        output
            .try_reserve(converted.len())
            .map_err(|_| SoundDataError::OutOfMemory)?;
        output.append(&mut converted);
        Ok(used.min(source.len()))
    }
}

impl Drop for AcmStream {
    fn drop(&mut self) {
        // 失敗しても、できることはない。
        // SAFETY: 成功した`acmStreamOpen`と1対1で対応する。変換中のバッファーはない。
        unsafe { (self.functions.stream_close)(self.handle, 0) };
    }
}

/// 形式の情報のうち、位置の計算に使う部分。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layout {
    block_align: u16,
    /// 1ブロックのサンプル数。ブロックごとに一定だと分かっている形式だけで`Some`になる。
    samples_per_block: Option<u16>,
    /// 前のブロックを復号しなくても、途中のブロックから正しく復号できるか。
    is_independent: bool,
}

impl Layout {
    /// `format`は18バイト以上の`WAVEFORMATEX`。
    fn new(format: &[u8]) -> Self {
        const MS_ADPCM: u16 = 0x0002;
        const A_LAW: u16 = 0x0006;
        const MU_LAW: u16 = 0x0007;
        const IMA_ADPCM: u16 = 0x0011;
        const GSM610: u16 = 0x0031;

        let word = |at| {
            (format.get(at..).and_then(|bytes| bytes.first_chunk()))
                .map_or(0, |bytes| u16::from_le_bytes(*bytes))
        };
        let (tag, channels, block_align) = (word(0), word(2), word(12));
        // `WAVEFORMATEX`の直後に、1ブロックのサンプル数を書く形式。
        let written = || Some(word(18)).filter(|samples| *samples != 0);
        // ブロックの先頭にある、チャンネルごとの情報の後に、4ビットの標本が続く。
        let adpcm = |header: u16, header_samples: u16| {
            let bytes = (block_align.checked_div(channels)?).checked_sub(header)?;
            let samples = bytes.checked_mul(2)?.checked_add(header_samples)?;
            // 計算と異なる値が書かれていれば、1ブロックの標本の数は、コーデック次第になる。
            written().filter(|written| *written == samples)
        };
        let (samples_per_block, is_independent) = match tag {
            MS_ADPCM => (adpcm(7, 2), true),
            IMA_ADPCM => (adpcm(4, 1), true),
            A_LAW | MU_LAW if block_align == channels => (Some(1), true),
            GSM610 => (written(), false),
            _ => (None, false),
        };
        Self {
            block_align,
            samples_per_block,
            is_independent: is_independent && samples_per_block.is_some(),
        }
    }
}

/// ACMで復号できると確かめた形式。
pub(super) struct AcmCodec {
    functions: Functions,
    /// 後ろに`FORMAT_PADDING`を加えた、元の形式の情報。
    source: Vec<u8>,
    output: WAVEFORMATEX,
    format: SoundFormat,
    stream: AcmStream,
}

impl AcmCodec {
    /// 復号するコーデックを探す。なければ[`SoundDataError::CodecUnavailable`]を返す。
    pub(super) fn open(info: &WavInfo) -> Result<Self, SoundDataError> {
        let functions = Functions::get()?;
        let mut source = info.wave_format().to_vec();
        source.resize(source.len() + FORMAT_PADDING, 0);
        // SAFETY: `source`は`WAVEFORMATEX`より長く、どのビット列も有効な値である。
        let input = unsafe { source.as_ptr().cast::<WAVEFORMATEX>().read_unaligned() };
        if input.nChannels == 0 || input.nSamplesPerSec == 0 || input.nBlockAlign == 0 {
            // 0で割るコーデックに渡さない。
            return Err(SoundDataError::UnsupportedFormat {
                channels: input.nChannels,
                samples_per_sec: input.nSamplesPerSec,
            });
        }
        let mut output = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            ..Default::default()
        };
        // SAFETY: `source`は、`cbSize`の値まで有効な形式の情報である。`output`は書き込み可能で、その大きさを渡している。
        let code = unsafe {
            (functions.format_suggest)(
                HACMDRIVER::default(),
                source.as_mut_ptr().cast(),
                &mut output,
                size_of::<WAVEFORMATEX>() as u32,
                ACM_FORMATSUGGESTF_WFORMATTAG as u32,
            )
        };
        check_available("acmFormatSuggest", code)?;
        let sample = match output.wBitsPerSample {
            8 => SampleFormat::U8,
            16 => SampleFormat::I16,
            24 => SampleFormat::I24,
            32 => SampleFormat::I32,
            bits_per_sample => {
                return Err(SoundDataError::UnsupportedSampleFormat {
                    format_tag: output.wFormatTag,
                    bits_per_sample,
                });
            }
        };
        let format = SoundFormat::new(output.nSamplesPerSec, output.nChannels, sample);
        let stream = AcmStream::open(functions, &mut source, output)?;
        Ok(Self {
            functions,
            source,
            output,
            format,
            stream,
        })
    }
}

/// ACMで復号するWAVファイル。
pub(super) struct AcmSound<R> {
    file: R,
    data: Range<u64>,
    functions: Functions,
    source: Vec<u8>,
    output: WAVEFORMATEX,
    format: SoundFormat,
    layout: Layout,
    /// 復号を終える位置(サンプル数)。`None`なら、データの終わりまで復号する。
    end: Option<u64>,
    /// `None`なら、続きを読む前に開き直す。
    stream: Option<ThreadBound<AcmStream>>,
    /// 次に読む、ファイルの中の位置。
    offset: u64,
    /// 次に復号する標本の位置。
    position: u64,
}

impl AcmSound<FileRead> {
    pub(super) fn new(file: FileRead, info: WavInfo, codec: AcmCodec) -> Self {
        let layout = Layout::new(info.wave_format());
        let data = info.data();
        Self {
            file,
            offset: data.start,
            position: 0,
            end: end_position(&layout, &data, info.fact()),
            data,
            functions: codec.functions,
            source: codec.source,
            output: codec.output,
            format: codec.format,
            layout,
            stream: Some(ThreadBound::new(codec.stream)),
        }
    }
}

/// `fact`チャンクに書かれた長さで切る位置。
///
/// 符号化器は、最後のブロックの余った部分を無音で埋め、本当の長さを`fact`に書く。間違った値が書かれたファイルもあるので、
/// 切る長さが1ブロックに満たないときだけ使う。
fn end_position(layout: &Layout, data: &Range<u64>, fact: Option<u32>) -> Option<u64> {
    let samples_per_block = u64::from(layout.samples_per_block?);
    let blocks = (data.end - data.start) / u64::from(layout.block_align);
    let total = blocks * samples_per_block;
    let fact = u64::from(fact?);
    (fact < total && total - fact < samples_per_block).then_some(fact)
}

impl<R: Read + Seek + Send> PacketDecoder for AcmSound<R> {
    fn format(&self) -> SoundFormat {
        self.format
    }

    fn seek(&mut self, position: u64) -> Result<u64, SoundDataError> {
        // どの位置からも同じ値になるように、前の変換の状態を残さない。
        self.stream = None;
        let block = match self.layout.samples_per_block {
            Some(samples) if self.layout.is_independent => position / u64::from(samples),
            _ => 0,
        };
        let samples = u64::from(self.layout.samples_per_block.unwrap_or(0));
        self.offset = self.data.start + block * u64::from(self.layout.block_align);
        self.position = block * samples;
        let stream = AcmStream::open(self.functions, &mut self.source, self.output)?;
        self.stream = Some(ThreadBound::new(stream));
        Ok(self.position)
    }

    fn read(&mut self, bytes: &mut Vec<u8>) -> Result<bool, SoundDataError> {
        let block_align = usize::from(self.layout.block_align);
        let rest = self.data.end.saturating_sub(self.offset);
        let len = (CHUNK_BYTES / block_align).max(1) * block_align;
        // 最後の、ブロックに満たない部分は、コーデックが使わない。
        let len = usize::try_from(rest).map_or(len, |rest| len.min(rest));
        let is_end = self.end.is_some_and(|end| self.position >= end);
        if len < block_align || is_end {
            return Ok(false);
        }
        let Some(stream) = self.stream.as_mut().and_then(ThreadBound::get_mut) else {
            return Err(SoundDataError::Codec {
                operation: "acmStreamConvert",
                code: 0,
            });
        };
        let mut source = vec![0; len];
        self.file
            .seek(SeekFrom::Start(self.offset))
            .and_then(|_| self.file.read_exact(&mut source))
            .map_err(|error| SoundDataError::Read {
                source: error.into(),
            })?;
        let start = bytes.len();
        let used = stream.convert(&mut source, bytes)?;
        let sample_bytes = self.format.block_align();
        let mut samples = ((bytes.len() - start) / sample_bytes) as u64;
        if let Some(end) = self.end {
            samples = samples.min(end - self.position);
        }
        bytes.truncate(start + samples as usize * sample_bytes);
        self.position += samples;
        if used == 0 {
            // 残りのデータを復号できない。同じところを繰り返さないように、終わりとする。
            self.offset = self.data.end;
        } else {
            self.offset += used as u64;
        }
        Ok(used != 0 || samples != 0)
    }

    fn close(&mut self) {
        self.stream = None;
    }
}
