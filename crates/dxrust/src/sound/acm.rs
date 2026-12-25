//! ACM(Audio Compression Manager)による、WAVファイルの中の圧縮した音の復号。

use std::{
    io::{Read, Seek, SeekFrom},
    ops::Range,
    sync::OnceLock,
};

use dxrust_core::{FileRead, PacketDecoder, SampleFormat, SoundDataError, SoundFormat, WavInfo};
use windows::{
    Win32::Media::{
        Audio::{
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
        MMSYSERR_ERROR,
    },
    core::{PCSTR, s, w},
};

use super::codec::ThreadBound;
use crate::dll::load;

/// 1度に復号する、おおよそのバイト数。
const CHUNK_BYTES: usize = 4096;

/// 形式の情報の後ろに置く、0のバイト数。
///
/// 形式の情報が短い壊れたファイルで、大きさを確かめずに読むコーデックがあっても、ここから渡した範囲を越えにくくする。
const FORMAT_PADDING: usize = 256;

/// 使えない値の代わりに渡す、MPEG音声の1秒のバイト数。どのサンプリング周波数でも使える、毎秒64キロビットとする。
const MPEG_BYTE_RATE: u32 = 8000;

/// MPEG音声の、1バイト当たりの最も多いサンプル数。
///
/// 24000Hzで毎秒8キロビットのとき、1152標本が48バイトに入る。32000Hz以上では、最も低いビットレートが毎秒32キロビットなので、
/// 1バイト当たり12標本までになる。
const MPEG_MAX_SAMPLES_PER_BYTE: usize = 24;

/// MPEG音声のコーデックの中に残っている、前に渡したデータの最も大きなバイト数。最も大きなフレーム(1729バイト)を上回る。
const MPEG_MAX_REMAINDER: usize = 2048;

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
    ///
    /// 変換した結果が`min_output_len`バイト以下なら、必ずすべてを受け取れる。
    fn convert(
        &self,
        source: &mut [u8],
        min_output_len: u32,
        output: &mut Vec<u8>,
    ) -> Result<usize, SoundDataError> {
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
        let output_len = output_len.max(min_output_len);
        let mut converted = Vec::new();
        converted
            .try_reserve_exact(output_len as usize)
            .map_err(|_| SoundDataError::OutOfMemory)?;
        converted.resize(output_len as usize, 0_u8);

        // 準備から解除まで、ヘッダーの場所を変えない。
        let (used, written) = {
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
            let code =
                unsafe { (self.functions.prepare_header)(self.handle, &mut prepared.header, 0) };
            if let Err(error) = check("acmStreamPrepareHeader", code) {
                // 準備できなかったヘッダーは、終了処理をしない。
                std::mem::forget(prepared);
                return Err(error);
            }
            // SAFETY: 準備したヘッダーを使う。形式の情報は`check_wave_format`で確かめてあるので、コーデックは、書かれた大きさの
            // 範囲を越えない。ACM_STREAMOPENF_ASYNCを使わないので、戻るまでに変換が終わる。
            let code = unsafe {
                (self.functions.convert)(
                    self.handle,
                    &mut prepared.header,
                    ACM_STREAMCONVERTF_BLOCKALIGN,
                )
            };
            check("acmStreamConvert", code)?;
            (
                prepared.header.cbSrcLengthUsed as usize,
                prepared.header.cbDstLengthUsed as usize,
            )
        };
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

/// 形式タグ(`mmreg.h`の`WAVE_FORMAT_…`)。
const MS_ADPCM: u16 = 0x0002;
const A_LAW: u16 = 0x0006;
const MU_LAW: u16 = 0x0007;
const IMA_ADPCM: u16 = 0x0011;
const GSM610: u16 = 0x0031;
/// MPEG音声の、レイヤー1と2。
const MPEG: u16 = 0x0050;
const EXTENSIBLE: u16 = 0xFFFE;
/// MPEG音声の、レイヤー3。
const MP3: u16 = 0x0055;

/// 形式の情報(`WAVEFORMATEX`)の内容。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Layout {
    pub(super) tag: u16,
    pub(super) channels: u16,
    pub(super) samples_per_sec: u32,
    pub(super) byte_rate: u32,
    pub(super) block_align: u16,
    /// `WAVEFORMATEX`の直後の値。ADPCMとGSM 6.10では、1ブロックのサンプル数を表す。なければ0とする。
    pub(super) written_samples: u16,
}

impl Layout {
    /// `format`は18バイト以上の`WAVEFORMATEX`。
    pub(super) fn new(format: &[u8]) -> Self {
        let word = |at| {
            (format.get(at..).and_then(|bytes| bytes.first_chunk()))
                .map_or(0, |bytes| u16::from_le_bytes(*bytes))
        };
        let double_word = |at| u32::from(word(at)) | u32::from(word(at + 2)) << 16;
        // `WAVEFORMATEXTENSIBLE`では、`SubFormat`の先頭に、元の形式タグがある。
        let tag = match word(0) {
            EXTENSIBLE => word(24),
            tag => tag,
        };
        Self {
            tag,
            channels: word(2),
            samples_per_sec: double_word(4),
            byte_rate: double_word(8),
            block_align: word(12),
            written_samples: word(18),
        }
    }

    /// MPEG音声か。フレームの大きさは一定でなく、フレーム自身に書かれている。
    pub(super) fn is_mpeg(&self) -> bool {
        matches!(self.tag, MPEG | MP3)
    }

    /// `nAvgBytesPerSec`を、MPEG音声のコーデックに渡してもよいか。ほかの形式では、常に`true`になる。
    ///
    /// この値を使った割り算で、0で割って、プロセスごと異常終了するコーデックがある。範囲は、最も低いビットレート
    /// (毎秒8キロビット)から、最も高いもの(毎秒448キロビット)まで。
    pub(super) fn has_valid_byte_rate(&self) -> bool {
        !self.is_mpeg() || (1000..=56_000).contains(&self.byte_rate)
    }

    /// `written_samples`が、1ブロックのサンプル数を表すか。
    pub(super) fn has_written_samples(&self) -> bool {
        matches!(self.tag, MS_ADPCM | IMA_ADPCM | GSM610)
    }

    /// 1ブロックのサンプル数。ブロックごとに一定だと分かっている形式だけで`Some`になる。
    pub(super) fn samples_per_block(&self) -> Option<u16> {
        // ブロックの先頭にある、チャンネルごとの情報の後に、4ビットの標本が続く。
        let adpcm = |header: u16, header_samples: u16| {
            let (block_align, channels) = (u32::from(self.block_align), u32::from(self.channels));
            let bytes = block_align.checked_sub(u32::from(header) * channels)?;
            let samples = (bytes * 2).checked_div(channels)? + u32::from(header_samples);
            (samples == u32::from(self.written_samples)).then_some(self.written_samples)
        };
        match self.tag {
            MS_ADPCM => adpcm(7, 2),
            // 2チャンネル以上では、チャンネルごとに4バイトずつ並べる。端数があると、範囲外を読むコーデックがある。
            IMA_ADPCM
                if self.channels == 1
                    || u32::from(self.block_align).is_multiple_of(4 * u32::from(self.channels)) =>
            {
                adpcm(4, 1)
            }
            A_LAW | MU_LAW if self.block_align == self.channels => Some(1),
            // 65バイトに、320標本が入る。
            GSM610 if self.block_align.is_multiple_of(65) => {
                let samples = (self.block_align / 65).checked_mul(320)?;
                (samples == self.written_samples).then_some(samples)
            }
            _ => None,
        }
    }

    /// 前のブロックを復号しなくても、途中のブロックから正しく復号できるか。
    fn is_independent(&self) -> bool {
        self.tag != GSM610 && self.samples_per_block().is_some()
    }
}

/// 渡した`len`バイトのうち、コーデックが`used`バイトを使ったときに、先へ進むバイト数。
///
/// `rest`は、渡した分を含む、残りのデータのバイト数。後ろにデータがあるのに、何も使わなければ失敗とする。
fn consumed(used: usize, len: usize, rest: u64) -> Result<u64, SoundDataError> {
    if used != 0 {
        Ok(used as u64)
    } else if (len as u64) < rest {
        Err(CONVERT_ERROR)
    } else {
        // 最後の、復号の単位に満たない部分。
        Ok(rest)
    }
}

/// コーデックが、成功を返しながら先へ進めないときのエラー。
const CONVERT_ERROR: SoundDataError = SoundDataError::Codec {
    operation: "acmStreamConvert",
    code: MMSYSERR_ERROR as i32,
};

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
    ///
    /// `info`は、`check_wave_format`で確かめておく。
    pub(super) fn open(info: &WavInfo) -> Result<Self, SoundDataError> {
        let functions = Functions::get()?;
        let mut source = info.wave_format().to_vec();
        if !Layout::new(&source).has_valid_byte_rate() {
            // 可変ビットレートのMP3では、0と書く符号化器がある。ビットレートは各フレームにも書かれているので、
            // 出力の大きさの見積もりだけに使われる。
            source[8..12].copy_from_slice(&MPEG_BYTE_RATE.to_le_bytes());
        }
        source.resize(source.len() + FORMAT_PADDING, 0);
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
    let samples_per_block = u64::from(layout.samples_per_block()?);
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
        let (block, samples) = match self.layout.samples_per_block().map(u64::from) {
            Some(samples) if self.layout.is_independent() => (position / samples, samples),
            _ => (0, 0),
        };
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
        let len = usize::try_from(rest).map_or(len, |rest| len.min(rest));
        let is_end = self.end.is_some_and(|end| self.position >= end);
        // 最後の、ブロックに満たない部分は使えない。ただし、MPEG音声では、`nBlockAlign`がフレームより大きいことがある。
        let is_short = len < block_align && !self.layout.is_mpeg();
        if len == 0 || is_short || is_end {
            return Ok(false);
        }
        let Some(stream) = self.stream.as_mut().and_then(ThreadBound::get_mut) else {
            return Err(CONVERT_ERROR);
        };
        let mut source = vec![0; len];
        self.file
            .seek(SeekFrom::Start(self.offset))
            .and_then(|_| self.file.read_exact(&mut source))
            .map_err(|error| SoundDataError::Read {
                source: error.into(),
            })?;
        let start = bytes.len();
        let sample_bytes = self.format.block_align();
        // `acmStreamSize`の見積もりは、`nAvgBytesPerSec`による平均の値なので、可変ビットレートの静かな部分では足りない。
        // 足りない分は、エラーにならずに失われることがある。
        let min_output_len = if self.layout.is_mpeg() {
            (len + MPEG_MAX_REMAINDER) * MPEG_MAX_SAMPLES_PER_BYTE * sample_bytes
        } else {
            0
        };
        let used = stream.convert(&mut source, min_output_len as u32, bytes)?;
        let mut samples = ((bytes.len() - start) / sample_bytes) as u64;
        if let Some(end) = self.end {
            samples = samples.min(end - self.position);
        }
        bytes.truncate(start + samples as usize * sample_bytes);
        self.position += samples;
        self.offset += consumed(used, len, rest)?;
        Ok(used != 0 || samples != 0)
    }

    fn close(&mut self) {
        self.stream = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 先へ進めなければ失敗する() {
        assert_eq!(consumed(100, 4096, 10_000), Ok(100));
        assert_eq!(consumed(4096, 4096, 4096), Ok(4096));
        assert_eq!(consumed(0, 4096, 4097), Err(CONVERT_ERROR));
        // 最後の部分だけは、余っていてもよい。
        assert_eq!(consumed(0, 4096, 4096), Ok(4096));
        assert_eq!(consumed(100, 4096, 4096), Ok(100));
    }

    #[test]
    fn ブロックの標本の数を求める() {
        let layout = |tag, channels, block_align, written_samples| Layout {
            tag,
            channels,
            samples_per_sec: 8000,
            byte_rate: 8000,
            block_align,
            written_samples,
        };
        for (layout, samples, is_independent) in [
            // (256 - 7) * 2 + 2、(1024 / 2 - 7) * 2 + 2
            (layout(MS_ADPCM, 1, 256, 500), Some(500), true),
            (layout(MS_ADPCM, 2, 1024, 1012), Some(1012), true),
            // (256 - 4) * 2 + 1、(1024 / 2 - 4) * 2 + 1
            (layout(IMA_ADPCM, 1, 256, 505), Some(505), true),
            (layout(IMA_ADPCM, 2, 1024, 1017), Some(1017), true),
            // 計算に合わない値
            (layout(MS_ADPCM, 1, 256, 499), None, false),
            (layout(IMA_ADPCM, 2, 1024, 1016), None, false),
            (layout(IMA_ADPCM, 1, 3, 0), None, false),
            // 2チャンネルでは、4バイトずつ交互に並ぶので、8の倍数でなければならない。
            (layout(IMA_ADPCM, 1, 1003, 1999), Some(1999), true),
            (layout(IMA_ADPCM, 2, 12, 5), None, false),
            (layout(IMA_ADPCM, 2, 2012, 2005), None, false),
            (layout(IMA_ADPCM, 2, 2016, 2009), Some(2009), true),
            (layout(IMA_ADPCM, 0, 1024, 1017), None, false),
            // 2チャンネルのMS ADPCMでは、1バイトに1組の標本が入る。
            (layout(MS_ADPCM, 2, 1025, 1013), Some(1013), true),
            (layout(MS_ADPCM, 2, 1025, 1012), None, false),
            (layout(IMA_ADPCM, 1, u16::MAX, 5), None, false),
            (layout(A_LAW, 2, 2, 0), Some(1), true),
            (layout(MU_LAW, 1, 1, 0), Some(1), true),
            (layout(MU_LAW, 1, 2, 0), None, false),
            // 前のブロックの状態を引き継ぐ。
            (layout(GSM610, 1, 65, 320), Some(320), false),
            (layout(GSM610, 1, 130, 640), Some(640), false),
            (layout(GSM610, 1, 65, 0), None, false),
            (layout(GSM610, 1, 65, 321), None, false),
            (layout(GSM610, 1, 64, 320), None, false),
            // チャンネルごとの情報より小さい。
            (layout(MS_ADPCM, 2, 1, 0), None, false),
            (layout(MP3, 2, 1, 1), None, false),
        ] {
            assert_eq!(layout.samples_per_block(), samples, "{layout:?}");
            assert_eq!(layout.is_independent(), is_independent, "{layout:?}");
        }
    }

    #[test]
    fn 形式の情報の内容を読む() {
        let mut format: Vec<u8> = (0..40).collect();
        let layout = Layout {
            tag: 0x0100,
            channels: 0x0302,
            samples_per_sec: 0x0706_0504,
            byte_rate: 0x0B0A_0908,
            block_align: 0x0D0C,
            written_samples: 0x1312,
        };
        assert_eq!(Layout::new(&format), layout);
        format[..2].copy_from_slice(&EXTENSIBLE.to_le_bytes());
        let tag = 0x1918;
        assert_eq!(Layout::new(&format), Layout { tag, ..layout });
        // 途中までしかない。
        let layout = Layout {
            tag: 0,
            written_samples: 0,
            ..layout
        };
        assert_eq!(Layout::new(&format[..18]), layout);
    }

    #[test]
    fn mpeg音声の1秒のバイト数を確かめる() {
        let is_valid = |tag, byte_rate| {
            let layout = Layout {
                tag,
                channels: 2,
                samples_per_sec: 44100,
                byte_rate,
                block_align: 1,
                written_samples: 0,
            };
            layout.has_valid_byte_rate()
        };
        for tag in [MPEG, MP3] {
            for byte_rate in [1000, 16_000, 56_000] {
                assert!(is_valid(tag, byte_rate), "{tag}、{byte_rate}");
            }
            for byte_rate in [0, 999, 56_001, 0x8000_0000, u32::MAX] {
                assert!(!is_valid(tag, byte_rate), "{tag}、{byte_rate}");
            }
        }
        assert!(is_valid(MU_LAW, 176_400));
    }
}
