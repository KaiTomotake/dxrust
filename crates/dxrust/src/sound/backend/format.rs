//! 機器に渡すステレオの標本の形式。

use dxrust_core::SampleFormat;
use windows::Win32::Media::Audio::{WAVE_FORMAT_PCM, WAVEFORMATEX};

/// 標本が32ビット浮動小数点数であることを表す形式タグ。
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

/// 標本を隙間なく並べたステレオの形式を作る。
pub(super) fn stereo_format(samples_per_sec: u32, sample: SampleFormat) -> WAVEFORMATEX {
    let is_float = matches!(sample, SampleFormat::F32 | SampleFormat::F64);
    let block_align = sample.bytes() as u16 * 2;
    WAVEFORMATEX {
        wFormatTag: if is_float {
            WAVE_FORMAT_IEEE_FLOAT
        } else {
            WAVE_FORMAT_PCM as u16
        },
        nChannels: 2,
        nSamplesPerSec: samples_per_sec,
        nAvgBytesPerSec: samples_per_sec * u32::from(block_align),
        nBlockAlign: block_align,
        wBitsPerSample: block_align * 4,
        cbSize: 0,
    }
}

/// 16ビットの標本のステレオの、1フレームのバイト数。
pub(super) const I16_FRAME: usize = 4;

/// 音を、16ビットの標本に変換して`bytes`に入れる。
pub(super) fn encode_i16(frames: &[[f32; 2]], bytes: &mut Vec<u8>) {
    bytes.resize(frames.len() * I16_FRAME, 0);
    SampleFormat::I16.encode(frames.as_flattened(), bytes);
}
