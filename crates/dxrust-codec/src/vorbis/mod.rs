//! Ogg Vorbisの読み取り。
//!
//! 仕様は、Xiph.Org Foundationの[Vorbis I specification](https://xiph.org/vorbis/doc/Vorbis_I_spec.html)です。

mod bits;
mod codebook;
mod decoder;
mod floor;
mod header;
mod mdct;
mod reader;
mod residue;
mod stream;

use std::io::{Cursor, Read, Seek};

use dxrust_core::{LoopArea, PcmSound, SampleFormat, SoundDataError, SoundFormat};

pub(crate) use self::reader::Span;
pub use self::{reader::VorbisReader, stream::VorbisStream};

/// Ogg Vorbisのファイルに書かれたコメントの1つです。曲名などを表します。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OggComment {
    /// 項目の名前。`TITLE`など。`=`のない、仕様に合わないコメントでは空です。
    pub name: String,
    /// 内容。
    pub comment: String,
}

const fn invalid(reason: &'static str) -> SoundDataError {
    SoundDataError::InvalidOgg { reason }
}

const TRUNCATED_SETUP: SoundDataError = invalid("設定ヘッダーが途中で終わっています");

/// 設定ヘッダーを展開した表に使える、値の数を減らす。
fn spend(budget: &mut usize, count: usize) -> Result<(), SoundDataError> {
    *budget = budget
        .checked_sub(count)
        .ok_or(SoundDataError::UnsupportedOgg {
            reason: "設定ヘッダーの表が大きすぎます",
        })?;
    Ok(())
}

/// `capacity`個の要素の場所を確保した、空の配列を作る。
fn try_vec<T>(capacity: usize) -> Result<Vec<T>, SoundDataError> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(capacity)
        .map_err(|_| SoundDataError::OutOfMemory)?;
    Ok(values)
}

/// ファイル全体を復号し、16ビット整数の音にします。
///
/// コメントにループ範囲があれば、[`PcmSound::loop_area`]で得られます。
///
/// # Errors
///
/// - メモリが足りないときは[`SoundDataError::OutOfMemory`]。
/// - ほかは[`VorbisReader::new`]と同じです。
pub fn read_sound(file_image: &[u8]) -> Result<PcmSound, SoundDataError> {
    /// 1回に復号するサンプル数。
    const CHUNK: usize = 4096;

    let mut reader = VorbisReader::new(Cursor::new(file_image))?;
    let format = SoundFormat {
        sample: SampleFormat::I16,
        ..reader.format()
    };
    let size = usize::try_from(reader.total_samples())
        .ok()
        .and_then(|samples| samples.checked_mul(format.block_align()))
        .ok_or(SoundDataError::OutOfMemory)?;
    let channels = usize::from(format.channels);
    let mut bytes = try_vec(size)?;
    let mut samples = vec![0.0; CHUNK * channels];
    loop {
        let count = reader.read(&mut samples)?;
        if count == 0 {
            break;
        }
        for &sample in &samples[..count * channels] {
            bytes.extend_from_slice(&to_i16(sample).to_le_bytes());
        }
    }
    let sound = PcmSound::new(format, bytes)?;
    Ok(match reader.loop_area() {
        Some(area) => sound.with_loop_area(area),
        None => sound,
    })
}

/// 16ビットの整数に丸める。範囲を超える値は端に収める。
fn to_i16(sample: f32) -> i16 {
    (sample * 32768.0).round_ties_even() as i16
}

/// コメントだけを、書かれた順に読みます。
///
/// ファイルの先頭の部分だけを読み、コメントより後の内容は確かめません。複数のストリームをつないだファイルでは、最初のストリームのものを返します。
///
/// # Errors
///
/// - Vorbisの音がないときは[`SoundDataError::UnknownFileFormat`]。
/// - ヘッダーが壊れているときは[`SoundDataError::InvalidOgg`]。
/// - Vorbisの版が新しいときは[`SoundDataError::UnsupportedOgg`]。
/// - ファイルを読めないときは[`SoundDataError::Read`]。
pub fn read_comments(source: impl Read + Seek) -> Result<Vec<OggComment>, SoundDataError> {
    reader::scan_comments(source)
}

fn loop_area(comments: &[OggComment]) -> Option<LoopArea> {
    // 同じ名前が複数あれば、原典と同じく最後のものを使う。整数でないものは、ないものとする。
    let find = |name: &str| {
        comments
            .iter()
            .rev()
            .filter(|comment| comment.name.eq_ignore_ascii_case(name))
            .find_map(|comment| comment.comment.trim().parse::<u64>().ok())
    };
    let start = find("LOOPSTART");
    let length = find("LOOPLENGTH").filter(|&length| length > 0);
    match (start, length) {
        (None, None) => None,
        (start, None) => Some(LoopArea { start, end: None }),
        (start, Some(length)) => {
            let start = start.unwrap_or(0);
            Some((start..start.saturating_add(length)).into())
        }
    }
}
