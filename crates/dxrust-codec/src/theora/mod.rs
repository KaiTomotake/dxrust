//! Ogg Theoraの読み取り。
//!
//! 仕様は、Xiph.Org Foundationの[Theora Specification](https://www.theora.org/doc/Theora.pdf)です。

mod bits;
mod blocks;
mod decoder;
mod frame;
mod header;
mod idct;
mod layout;
mod reader;
mod reconstruct;
mod rgb;
mod setup;
mod sound;

use dxrust_core::FileIoError;

pub use self::{
    frame::{TheoraFrame, YuvPlane},
    reader::TheoraReader,
    sound::{TheoraSound, TheoraTiming},
};

/// Ogg Theoraの動画の読み込みで起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TheoraError {
    /// Oggのファイルではないか、Theoraの映像を含みません。
    #[error("Ogg Theoraのファイルではありません")]
    UnknownFileFormat,
    /// ファイルの内容が壊れています。
    #[error("Ogg Theoraのファイルが壊れています: {reason}")]
    InvalidData {
        /// 壊れていると判断した理由。
        reason: &'static str,
    },
    /// 対応していない機能を使っています。
    #[error("対応していないOgg Theoraのファイルです: {reason}")]
    Unsupported {
        /// 対応していない機能の説明。
        reason: &'static str,
    },
    /// フレームの番号が、動画の長さを超えています。
    #[error("フレームの番号{frame}が、フレームの数{total}を超えています")]
    FrameOutOfRange {
        /// 指定した番号。
        frame: u64,
        /// 動画全体のフレームの数。
        total: u64,
    },
    /// ファイルの読み取りに失敗しました。
    #[error("Ogg Theoraのファイルの読み取りに失敗しました")]
    Read {
        /// 原因。
        source: FileIoError,
    },
    /// メモリが足りません。
    #[error("Ogg Theoraの復号に必要なメモリが足りません")]
    OutOfMemory,
}

/// 色差の面の細かさです。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TheoraPixelFormat {
    /// 色差の面は、幅と高さが輝度の面の半分です。
    Yuv420,
    /// 色差の面は、幅が輝度の面の半分で、高さは同じです。
    Yuv422,
    /// 色差の面は、輝度の面と同じ大きさです。
    Yuv444,
}

impl TheoraPixelFormat {
    /// 色差の面で、横と縦の画素を半分に間引いているか。
    const fn halves(self) -> [bool; 2] {
        match self {
            Self::Yuv420 => [true, true],
            Self::Yuv422 => [true, false],
            Self::Yuv444 => [false, false],
        }
    }
}

/// 動画の情報です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TheoraInfo {
    /// 表示する範囲の幅。
    pub width: u32,
    /// 表示する範囲の高さ。
    pub height: u32,
    /// 色差の面の細かさ。
    pub pixel_format: TheoraPixelFormat,
    /// 1秒当たりのフレームの数の分子。
    pub frame_rate_numerator: u32,
    /// 1秒当たりのフレームの数の分母。
    pub frame_rate_denominator: u32,
}

impl TheoraInfo {
    /// 1秒当たりのフレームの数を返します。
    pub fn frame_rate(&self) -> f64 {
        f64::from(self.frame_rate_numerator) / f64::from(self.frame_rate_denominator)
    }
}

const fn invalid(reason: &'static str) -> TheoraError {
    TheoraError::InvalidData { reason }
}

fn read_error(error: std::io::Error) -> TheoraError {
    TheoraError::Read {
        source: error.into(),
    }
}

/// `value`を`len`個並べた配列を作る。
fn try_vec<T: Clone>(value: T, len: usize) -> Result<Vec<T>, TheoraError> {
    let mut values = reserved(len)?;
    values.resize(len, value);
    Ok(values)
}

/// `capacity`個まで、メモリを確保し直さずに入る、空の配列を作る。
fn reserved<T>(capacity: usize) -> Result<Vec<T>, TheoraError> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(capacity)
        .map_err(|_| TheoraError::OutOfMemory)?;
    Ok(values)
}
