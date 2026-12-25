//! 圧縮した音の試験データ。
//!
//! 音声ファイルをリポジトリに置かず、試験の実行時に次の2つの方法で作る。
//!
//! - ここで計算した波形([`Wave::sweep`])を、OSの符号化器([`Wave::encode_file`]と[`Wave::encode_acm`])で変換する
//! - 仕様のとおりに並べたビット列を、仕様から書いた復号器([`g711`]、[`ima_adpcm`]、[`ms_adpcm`])の結果と照合する

use std::{f64::consts::TAU, path::Path};

use dxrust::windows::{
    Win32::{
        Foundation::E_FAIL,
        Media::{
            Audio::{
                ACM_FORMATSUGGESTF_NCHANNELS,
                ACM_FORMATSUGGESTF_NSAMPLESPERSEC,
                ACM_FORMATSUGGESTF_WFORMATTAG,
                ACM_STREAMCONVERTF_BLOCKALIGN,
                ACM_STREAMOPENF_NONREALTIME,
                ACM_STREAMSIZEF_SOURCE,
                ACMSTREAMHEADER,
                HACMDRIVER,
                HACMSTREAM,
                WAVEFORMATEX,
                acmFormatSuggest,
                acmStreamClose,
                acmStreamConvert,
                acmStreamOpen,
                acmStreamPrepareHeader,
                acmStreamSize,
                acmStreamUnprepareHeader,
            },
            MediaFoundation::{
                IMFMediaType,
                MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                MF_MT_AUDIO_BITS_PER_SAMPLE,
                MF_MT_AUDIO_BLOCK_ALIGNMENT,
                MF_MT_AUDIO_NUM_CHANNELS,
                MF_MT_AUDIO_SAMPLES_PER_SECOND,
                MF_MT_MAJOR_TYPE,
                MF_MT_SUBTYPE,
                MFAudioFormat_MP3,
                MFAudioFormat_PCM,
                MFCreateMediaType,
                MFCreateSinkWriterFromURL,
                MFMediaType_Audio,
                MFT_ENUM_FLAG_ALL,
                MFTranscodeGetAudioOutputAvailableTypes,
            },
        },
    },
    core::{Error, GUID, HSTRING, Interface as _, Result},
};

use super::{
    movie::{with_media_foundation, write_sample},
    sound::wav_file,
};

/// 形式タグ(`mmreg.h`の`WAVE_FORMAT_…`)。
pub const MS_ADPCM: u16 = 0x0002;
pub const G711_A: u16 = 0x0006;
pub const G711_MU: u16 = 0x0007;
pub const IMA_ADPCM: u16 = 0x0011;
pub const GSM610: u16 = 0x0031;
pub const MP3: u16 = 0x0055;

/// 計算して作った、16ビットの波形。
pub struct Wave {
    pub samples_per_sec: u32,
    pub channels: u16,
    /// チャンネルの順に並べた標本の組。
    pub samples: Vec<i16>,
}

impl Wave {
    /// 高さが連続して変わる音。左右で、変わる向きと高さが異なる。
    ///
    /// 同じ波形が繰り返さないので、遅延を1つに決められる。符号化と復号の遅延でずれても欠けないように、
    /// 始めと終わりの10分の1ずつを無音にする。高さは、8000Hzの音でも表せる範囲にする。
    pub fn sweep(samples_per_sec: u32, channels: u16, len: usize) -> Self {
        let margin = len / 10;
        let active = (len - 2 * margin) as f64;
        // 急に鳴り始めると、圧縮の誤差が大きくなる。
        let fade = f64::from(samples_per_sec) / 100.0;
        let sample = |position: usize, channel: u16| {
            let at = position as f64 - margin as f64;
            if !(0.0..active).contains(&at) {
                return 0;
            }
            let (first, last) = [(200.0, 2000.0), (2600.0, 500.0)][usize::from(channel % 2)];
            let cycles = (first * at + (last - first) * at * at / (2.0 * active))
                / f64::from(samples_per_sec);
            let volume = (at.min(active - at) / fade).min(1.0);
            ((cycles * TAU).sin() * volume * 12000.0).round() as i16
        };
        Self {
            samples_per_sec,
            channels,
            samples: (0..len)
                .flat_map(|position| (0..channels).map(move |channel| (position, channel)))
                .map(|(position, channel)| sample(position, channel))
                .collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.samples.len() / usize::from(self.channels)
    }

    fn bytes(&self) -> Vec<u8> {
        self.samples.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn block_align(&self) -> u16 {
        self.channels * 2
    }

    fn byte_rate(&self) -> u32 {
        self.samples_per_sec * u32::from(self.block_align())
    }

    /// OSの符号化器で、`subtype`の形式のファイルを作る。入れ物の種類は、`path`の拡張子で決まる。
    ///
    /// WindowsのMP3の符号化器は、同じ音を渡しても、終わりの数フレームを書かないことがある。波形が欠けないように、
    /// MP3では、後ろに4フレーム分の無音を足す。
    ///
    /// 符号化器が対応する設定のうち、この波形と周波数とチャンネルの数が同じで、最もビットレートが高いものを使う。
    pub fn encode_file(&self, subtype: &GUID, path: &Path) -> Result<()> {
        with_media_foundation(|| {
            // SAFETY: 渡す参照とバッファは、どれも呼び出しの間有効である。
            unsafe {
                let output = self.output_type(subtype)?;
                let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, None)?;
                let stream = writer.AddStream(&output)?;
                let input = MFCreateMediaType()?;
                input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                input.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
                input.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                input.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, self.samples_per_sec)?;
                input.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, self.channels.into())?;
                input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, self.block_align().into())?;
                input.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, self.byte_rate())?;
                writer.SetInputMediaType(stream, &input, None)?;
                writer.BeginWriting()?;
                let time = |bytes: usize| {
                    (bytes / usize::from(self.block_align())) as i64 * 10_000_000
                        / i64::from(self.samples_per_sec)
                };
                let block = 4096 * usize::from(self.block_align());
                let mut source = self.bytes();
                if *subtype == MFAudioFormat_MP3 {
                    source.resize(source.len() + 1152 * 4 * usize::from(self.block_align()), 0);
                }
                for (index, bytes) in source.chunks(block).enumerate() {
                    let start = index * block;
                    let time = time(start)..time(start + bytes.len());
                    write_sample(&writer, stream, bytes, time)?;
                }
                writer.Finalize()
            }
        })
    }

    /// # Safety
    ///
    /// Media Foundationを使える状態で呼ぶ。
    unsafe fn output_type(&self, subtype: &GUID) -> Result<IMFMediaType> {
        // SAFETY: 渡す参照は有効で、番号は個数より小さい。
        unsafe {
            let flags = MFT_ENUM_FLAG_ALL.0 as u32;
            let types = MFTranscodeGetAudioOutputAvailableTypes(subtype, flags, None)?;
            let mut best = None;
            let mut all = Vec::new();
            for index in 0..types.GetElementCount()? {
                let media_type: IMFMediaType = types.GetElement(index)?.cast()?;
                let number = |key| media_type.GetUINT32(key).unwrap_or(0);
                let rate = number(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND);
                let bits = number(&MF_MT_AUDIO_BITS_PER_SAMPLE);
                let samples_per_sec = number(&MF_MT_AUDIO_SAMPLES_PER_SECOND);
                let channels = number(&MF_MT_AUDIO_NUM_CHANNELS);
                all.push((samples_per_sec, channels, bits, rate));
                if samples_per_sec == self.samples_per_sec
                    && channels == u32::from(self.channels)
                    && matches!(bits, 0 | 16)
                    && best.as_ref().is_none_or(|(best, _)| rate > *best)
                {
                    best = Some((rate, media_type));
                }
            }
            best.map(|(_, media_type)| media_type)
                .ok_or_else(|| Error::new(E_FAIL, format!("設定がありません: {all:?}")))
        }
    }

    /// ACMの符号化器で、形式タグが`tag`のWAVファイルの内容を作る。
    ///
    /// 波形の後ろに無音を足して、ブロックを満たす。`fact`チャンクには、元の波形の長さを書く。
    /// 失敗したら、`MMRESULT`の値を返す。
    pub fn encode_acm(&self, tag: u16) -> std::result::Result<Vec<u8>, u32> {
        /// `cbSize`の最大の大きさまで受け取れる、形式の情報。
        #[repr(C)]
        struct Format(WAVEFORMATEX, [u8; 256]);

        let check = |code| if code == 0 { Ok(()) } else { Err(code) };
        let mut input = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: self.channels,
            nSamplesPerSec: self.samples_per_sec,
            nAvgBytesPerSec: self.byte_rate(),
            nBlockAlign: self.block_align(),
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut output = Format(
            WAVEFORMATEX {
                wFormatTag: tag,
                nChannels: self.channels,
                nSamplesPerSec: self.samples_per_sec,
                ..Default::default()
            },
            [0; 256],
        );
        let output_format = (&raw mut output).cast::<WAVEFORMATEX>();
        let flags = ACM_FORMATSUGGESTF_WFORMATTAG
            | ACM_FORMATSUGGESTF_NCHANNELS
            | ACM_FORMATSUGGESTF_NSAMPLESPERSEC;
        // 足す無音の長さ。どの形式の1ブロックよりも長くする。
        const PADDING: usize = 8192;
        let mut source = self.bytes();
        source.resize(source.len() + PADDING * usize::from(self.block_align()), 0);
        let mut data;
        // SAFETY: 形式とバッファーは、渡した大きさまで有効で、呼び出しの間生存する。
        unsafe {
            check(acmFormatSuggest(
                HACMDRIVER::default(),
                &mut input,
                output_format,
                size_of::<Format>() as u32,
                flags as u32,
            ))?;
            let mut stream = HACMSTREAM::default();
            check(acmStreamOpen(
                &mut stream,
                HACMDRIVER::default(),
                &mut input,
                output_format,
                std::ptr::null_mut(),
                0,
                0,
                ACM_STREAMOPENF_NONREALTIME,
            ))?;
            let mut size = 0;
            let source_len = source.len() as u32;
            let flags = ACM_STREAMSIZEF_SOURCE as u32;
            check(acmStreamSize(stream, source_len, &mut size, flags))?;
            data = vec![0; size as usize];
            let mut header = ACMSTREAMHEADER {
                cbStruct: size_of::<ACMSTREAMHEADER>() as u32,
                pbSrc: source.as_mut_ptr(),
                cbSrcLength: source_len,
                pbDst: data.as_mut_ptr(),
                cbDstLength: size,
                ..Default::default()
            };
            check(acmStreamPrepareHeader(stream, &mut header, 0))?;
            check(acmStreamConvert(
                stream,
                &mut header,
                ACM_STREAMCONVERTF_BLOCKALIGN,
            ))?;
            check(acmStreamUnprepareHeader(stream, &mut header, 0))?;
            check(acmStreamClose(stream, 0))?;
            data.truncate(header.cbDstLengthUsed as usize);
        }
        let format_len = size_of::<WAVEFORMATEX>() + usize::from(output.0.cbSize);
        // SAFETY: `format_len`は`Format`の大きさ以下で、どのバイトも初期化されている。
        let format = unsafe {
            assert!(format_len <= size_of::<Format>());
            std::slice::from_raw_parts((&raw const output).cast::<u8>(), format_len)
        };
        let samples_per_block = match tag {
            G711_A | G711_MU => Some(1),
            MS_ADPCM | IMA_ADPCM | GSM610 => Some(u16::from_le_bytes([format[18], format[19]])),
            _ => None,
        };
        if let Some(samples) = samples_per_block {
            // 足した無音のうち、波形を含む最後のブロックより後のものを捨てる。
            let blocks = self.len().div_ceil(samples.into());
            data.truncate(blocks * usize::from(output.0.nBlockAlign));
        }
        let fact = (self.len() as u32).to_le_bytes();
        Ok(wav_file(format, &data, &[(b"fact", &fact)], None))
    }
}

/// 圧縮したWAVファイルと、それを復号した標本。
pub struct Coded {
    pub format: Vec<u8>,
    pub data: Vec<u8>,
    pub samples: Vec<i16>,
}

impl Coded {
    pub fn wav(&self, fact: Option<u32>, smpl: Option<(u32, u32)>) -> Vec<u8> {
        let fact = fact.map(u32::to_le_bytes);
        let chunks: Vec<(&[u8; 4], &[u8])> =
            fact.iter().map(|fact| (b"fact", fact.as_slice())).collect();
        wav_file(&self.format, &self.data, &chunks, smpl)
    }
}

/// `WAVEFORMATEX`と、それに続く値。
fn format(tag: u16, channels: u16, byte_rate: u32, align_bits: [u16; 2], extra: &[u16]) -> Vec<u8> {
    let mut format = [tag, channels].map(u16::to_le_bytes).concat();
    format.extend(44100_u32.to_le_bytes());
    format.extend(byte_rate.to_le_bytes());
    format.extend(align_bits.map(u16::to_le_bytes).concat());
    format.extend((extra.len() as u16 * 2).to_le_bytes());
    format.extend(extra.iter().flat_map(|value| value.to_le_bytes()));
    format
}

/// 決まった並びの、でたらめな値。
fn noise() -> impl Iterator<Item = u8> {
    let mut state = 1_u32;
    std::iter::repeat_with(move || {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (state >> 16) as u8
    })
}

/// ITU-T G.711のAlaw(`G711_A`)かμ-law(`G711_MU`)で、`len`組のでたらめな符号を並べる。
///
/// 復号した値は、G.711の表1と表2の値を、16ビットになるように左に詰めたもの。
pub fn g711(tag: u16, channels: u16, len: usize) -> Coded {
    let decode = |code: u8| -> i16 {
        let (is_positive, magnitude) = if tag == G711_A {
            // 1ビットおきに反転してある。
            let code = code ^ 0x55;
            let (segment, step) = (code >> 4 & 7, i32::from(code & 15));
            let magnitude = match segment {
                0 => (step * 2 + 1) << 3,
                _ => (step * 2 + 33) << (segment + 2),
            };
            (code & 0x80 != 0, magnitude)
        } else {
            let code = !code;
            let (segment, step) = (code >> 4 & 7, i32::from(code & 15));
            (code & 0x80 == 0, (((step * 2 + 33) << segment) - 33) << 2)
        };
        (if is_positive { magnitude } else { -magnitude }) as i16
    };
    let data: Vec<_> = noise().take(len * usize::from(channels)).collect();
    Coded {
        format: format(
            tag,
            channels,
            44100 * u32::from(channels),
            [channels, 8],
            &[],
        ),
        samples: data.iter().map(|code| decode(*code)).collect(),
        data,
    }
}

/// IMA ADPCM(`IMA_ADPCM`)の`blocks`個のブロックに、でたらめな符号を並べる。
///
/// 復号の方法は、IMA Digital Audio Focus and Technical Working Groupの推奨方式と、Microsoftの
/// `Multimedia Data Standards Update`にあるDVI ADPCMのブロックの並びによる。
pub fn ima_adpcm(channels: u16, blocks: usize) -> Coded {
    const STEPS: [i32; 89] = [
        7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60,
        66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371,
        408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878,
        2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845,
        8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086,
        29794, 32767,
    ];
    const INDEXES: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
    /// 1チャンネルの、1ブロックのバイト数。
    const BYTES: usize = 1024;
    const SAMPLES: usize = (BYTES - 4) * 2 + 1;

    let channel_num = usize::from(channels);
    let mut noise = noise();
    let mut data = Vec::new();
    let mut samples = Vec::new();
    for _ in 0..blocks {
        let mut states = Vec::new();
        for _ in 0..channels {
            let low = noise.next().unwrap();
            let predictor = i16::from_le_bytes([low, noise.next().unwrap()]);
            let index = noise.next().unwrap() % 89;
            data.extend(predictor.to_le_bytes());
            data.extend([index, 0]);
            states.push((i32::from(predictor), i32::from(index), vec![predictor]));
        }
        // チャンネルごとに4バイトずつ、下の4ビットから並べる。
        for _ in 0..(BYTES - 4) / 4 {
            for (predictor, index, decoded) in &mut states {
                for code in noise.by_ref().take(4) {
                    data.push(code);
                    for code in [code & 15, code >> 4] {
                        let step = STEPS[*index as usize];
                        let mut difference = step >> 3;
                        for (bit, value) in [(4, step), (2, step >> 1), (1, step >> 2)] {
                            if code & bit != 0 {
                                difference += value;
                            }
                        }
                        if code & 8 != 0 {
                            difference = -difference;
                        }
                        *predictor = (*predictor + difference).clamp(-32768, 32767);
                        *index = (*index + INDEXES[usize::from(code & 7)]).clamp(0, 88);
                        decoded.push(*predictor as i16);
                    }
                }
            }
        }
        for position in 0..SAMPLES {
            samples.extend(states.iter().map(|(.., decoded)| decoded[position]));
        }
    }
    let block_align = BYTES * channel_num;
    let byte_rate = 44100 * block_align / SAMPLES;
    Coded {
        format: format(
            IMA_ADPCM,
            channels,
            byte_rate as u32,
            [block_align as u16, 4],
            &[SAMPLES as u16],
        ),
        data,
        samples,
    }
}

/// Microsoft ADPCM(`MS_ADPCM`)の`blocks`個のブロックに、でたらめな符号を並べる。
///
/// 復号の方法は、Microsoftの`Multimedia Data Standards Update`による。予測の割り算の丸めが問題にならないように、
/// 256で割り切れる係数だけを使う。
pub fn ms_adpcm(channels: u16, blocks: usize) -> Coded {
    const COEFFICIENTS: [(i32, i32); 7] = [
        (256, 0),
        (512, -256),
        (0, 0),
        (192, 64),
        (240, 0),
        (460, -208),
        (392, -232),
    ];
    const ADAPTATION: [i32; 16] = [
        230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230,
    ];
    /// 1チャンネルの、1ブロックのバイト数。
    const BYTES: usize = 1024;
    const SAMPLES: usize = (BYTES - 7) * 2 + 2;

    struct State {
        coefficients: (i32, i32),
        delta: i32,
        sample1: i32,
        sample2: i32,
    }

    let channel_num = usize::from(channels);
    let mut noise = noise();
    let mut data = Vec::new();
    let mut samples = Vec::new();
    for block in 0..blocks {
        let mut states: Vec<_> = (0..channel_num)
            .map(|channel| (block + channel) % 3)
            .map(|index| {
                data.push(index as u8);
                State {
                    coefficients: COEFFICIENTS[index],
                    delta: 0,
                    sample1: 0,
                    sample2: 0,
                }
            })
            .collect();
        for field in 0..3 {
            for state in &mut states {
                let value = i16::from(noise.next().unwrap()) * 16 + 16;
                data.extend(value.to_le_bytes());
                *match field {
                    0 => &mut state.delta,
                    1 => &mut state.sample1,
                    _ => &mut state.sample2,
                } = value.into();
            }
        }
        samples.extend(states.iter().map(|state| state.sample2 as i16));
        samples.extend(states.iter().map(|state| state.sample1 as i16));
        // 上の4ビットから、チャンネルの順に並べる。
        let mut channel = 0;
        for _ in 0..(BYTES - 7) * channel_num {
            let mut byte = 0;
            for _ in 0..2 {
                let state = &mut states[channel];
                let mut code = noise.next().unwrap() & 15;
                if state.delta > 1000 {
                    // 幅が限りなく大きくならないように、幅を小さくする符号(0から3まで)だけを使う。
                    code &= 3;
                }
                byte = byte << 4 | code;
                let (first, second) = state.coefficients;
                let predictor = (state.sample1 * first + state.sample2 * second) / 256;
                let signed = i32::from(code) - if code & 8 != 0 { 16 } else { 0 };
                let sample = (predictor + signed * state.delta).clamp(-32768, 32767);
                state.sample2 = state.sample1;
                state.sample1 = sample;
                state.delta = (ADAPTATION[usize::from(code)] * state.delta / 256).max(16);
                samples.push(sample as i16);
                channel = (channel + 1) % channel_num;
            }
            data.push(byte);
        }
    }
    let block_align = BYTES * channel_num;
    let byte_rate = 44100 * block_align / SAMPLES;
    let mut extra = vec![SAMPLES as u16, COEFFICIENTS.len() as u16];
    extra.extend(
        COEFFICIENTS
            .iter()
            .flat_map(|(a, b)| [*a as u16, *b as u16]),
    );
    Coded {
        format: format(
            MS_ADPCM,
            channels,
            byte_rate as u32,
            [block_align as u16, 4],
            &extra,
        ),
        data,
        samples,
    }
}
