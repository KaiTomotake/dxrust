use crate::Rect;

/// 色の形式と、基本イメージの処理で起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ImageError {
    /// 幅か高さが0か、大きすぎます。
    #[error("イメージの大きさが不正です: {width}x{height}")]
    InvalidSize {
        /// 幅。
        width: u32,
        /// 高さ。
        height: u32,
    },
    /// 1行のバイト数が、幅に対して足りません。
    #[error("ピッチが{required}バイト以上必要ですが、{pitch}バイトです")]
    InvalidPitch {
        /// 指定したピッチ。
        pitch: usize,
        /// 必要なバイト数。
        required: usize,
    },
    /// 画素のデータの大きさが、形式と大きさに合いません。
    #[error("データが{required}バイト必要ですが、{actual}バイトです")]
    InvalidDataSize {
        /// 必要なバイト数。
        required: usize,
        /// 指定したバイト数。
        actual: usize,
    },
    /// メモリを確保できません。
    #[error("{bytes}バイトのメモリを確保できません")]
    OutOfMemory {
        /// 確保しようとしたバイト数。
        bytes: usize,
    },
    /// 座標がイメージの外にあります。
    #[error("座標({x}, {y})はイメージの外です")]
    OutOfRange {
        /// X座標。
        x: i32,
        /// Y座標。
        y: i32,
    },
    /// 矩形が空か、イメージからはみ出しています。
    #[error("矩形{0:?}が空か、イメージからはみ出しています")]
    InvalidRect(Rect),
    /// パレットを持つ形式ではありません。
    #[error("パレットを持つイメージではありません")]
    NotPalette,
    /// この処理が対応していない形式です。
    #[error("この処理が対応していない形式です")]
    UnsupportedFormat,
    /// [`PackedFormat`](crate::PackedFormat)のビット数かマスクが不正です。
    #[error("ビット数かマスクが不正です")]
    InvalidMask,
    /// [`ChannelFormat`](crate::ChannelFormat)の成分の数が、1から4の範囲にありません。
    #[error("成分の数は1から4の範囲にしてください: {0}")]
    InvalidChannelNum(u8),
    /// ミップマップの数が0か、大きさに対して多すぎます。
    #[error("ミップマップの数が不正です: {0}")]
    InvalidMipMapCount(u32),
    /// 指定した面かミップマップがありません。
    #[error("面{surface}のミップマップ{mip_map}はありません")]
    SurfaceNotFound {
        /// 面の番号。
        surface: u32,
        /// ミップマップの番号。
        mip_map: u32,
    },
    /// アルファマスクが、転送する範囲を覆っていません。
    #[error("アルファマスクが転送する範囲より小さいです")]
    AlphaMaskTooSmall,
}
