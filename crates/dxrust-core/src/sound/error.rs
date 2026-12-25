use crate::FileIoError;

/// 音のデータのエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SoundDataError {
    /// 3D音響で鳴らす音ではありません。
    #[error("3D音響で鳴らす音ではありません")]
    Not3dSound,
    /// 対応する音声ファイルの形式ではありません。使わない設定の形式も含みます。
    #[error("対応する音声ファイルの形式ではありません")]
    UnknownFileFormat,
    /// WAVファイルの内容が壊れています。
    #[error("WAVファイルが壊れています: {reason}")]
    InvalidWav {
        /// 壊れていると判断した理由。
        reason: &'static str,
    },
    /// WAVファイルの標本の形式に対応していません。
    #[error("対応していない標本の形式です(形式タグ0x{format_tag:04X}、{bits_per_sample}ビット)")]
    UnsupportedSampleFormat {
        /// 標本の形式を表す値。`WAVE_FORMAT_EXTENSIBLE`では、その中の値です。
        format_tag: u16,
        /// 1つの標本のビット数。
        bits_per_sample: u16,
    },
    /// Ogg Vorbisのファイルの内容が壊れています。
    #[error("Ogg Vorbisのファイルが壊れています: {reason}")]
    InvalidOgg {
        /// 壊れていると判断した理由。
        reason: &'static str,
    },
    /// Ogg Vorbisのファイルが、対応していない機能を使っています。
    #[error("対応していないOgg Vorbisのファイルです: {reason}")]
    UnsupportedOgg {
        /// 対応していない機能の説明。
        reason: &'static str,
    },
    /// OSに、この音声ファイルを復号する機能(コーデック)がありません。
    #[error("OSに、音声ファイルを復号する機能がありません({operation}の戻り値: 0x{code:08X})")]
    CodecUnavailable {
        /// 失敗したOSの処理の名前。
        operation: &'static str,
        /// OSのエラーコード。Media Foundationでは`HRESULT`、ACMでは`MMRESULT`の値です。
        code: i32,
    },
    /// OSの復号の機能(コーデック)が失敗しました。多くは、ファイルの内容が壊れているときに起きます。
    #[error("OSの機能で音声ファイルを復号できません({operation}の戻り値: 0x{code:08X})")]
    Codec {
        /// 失敗したOSの処理の名前。
        operation: &'static str,
        /// OSのエラーコード。[`Self::CodecUnavailable`]と同じです。
        code: i32,
    },
    /// 音声ファイルの読み取りに失敗しました。
    #[error("音声ファイルの読み取りに失敗しました")]
    Read {
        /// 原因。
        source: FileIoError,
    },
    /// チャンネルの数かサンプリング周波数が、扱える範囲にありません。
    #[error("扱えない音の形式です({channels}チャンネル、{samples_per_sec}Hz)")]
    UnsupportedFormat {
        /// チャンネルの数。1から8までを扱えます。
        channels: u16,
        /// サンプリング周波数。1以上を扱えます。
        samples_per_sec: u32,
    },
    /// 2つの音の形式が異なります。つなげるときや、標本を渡すときなどは、同じ形式でなければなりません。
    #[error("2つの音の形式が異なります")]
    FormatMismatch,
    /// 標本を置くメモリを確保できません。
    #[error("音の標本を置くメモリを確保できません")]
    OutOfMemory,
    /// 繰り返しを含めた音の長さが、数えられる範囲を超えます。
    #[error("音が長すぎます")]
    TooLong,
    /// ループ範囲を指定するテキストファイルを読み取れません。
    #[error("ループ範囲を指定するテキストファイルを読み取れません")]
    InvalidLoopText,
    /// 位置が、音の長さの範囲にありません。
    #[error("位置{position}が、音の長さ{total}の範囲にありません")]
    PositionOutOfRange {
        /// 指定した位置(サンプル数)。
        position: u64,
        /// 音の長さ(サンプル数)。
        total: u64,
    },
    /// ループ範囲の始まりが、終わりより前にありません。
    #[error("ループ範囲の始まり{start}が、終わり{end}より前にありません")]
    EmptyLoopArea {
        /// 始まりの位置(サンプル数)。
        start: u64,
        /// 終わりの位置(サンプル数)。
        end: u64,
    },
    /// 音に、その番号のチャンネルがありません。
    #[error("{channel}番のチャンネルはありません。音のチャンネルの数は{channels}です")]
    ChannelNotFound {
        /// 指定した番号。
        channel: usize,
        /// 音のチャンネルの数。
        channels: usize,
    },
}
