//! 標準MIDIファイルの読み取りと、機器に依存しない演奏の処理です。
//!
//! [`MidiSong`]がファイルの内容を時刻の付いたメッセージに変え、[`MidiSequencer`]が、経過した時間に合わせて
//! 音源に送るメッセージを決めます。

mod sequencer;
mod song;

pub use sequencer::MidiSequencer;
pub use song::MidiSong;

/// MIDIファイルのデータのエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MidiError {
    /// MIDIファイルの内容が壊れています。
    #[error("MIDIファイルが壊れています: {reason}")]
    Invalid {
        /// 壊れていると判断した理由。
        reason: &'static str,
    },
    /// 対応していない形式のMIDIファイルです。0と1の形式に対応しています。
    #[error("対応していないMIDIファイルの形式です(形式{format})")]
    UnsupportedFormat {
        /// ファイルに書かれた形式の番号。
        format: u16,
    },
    /// 演奏のデータを置くメモリを確保できません。
    #[error("MIDIのデータを置くメモリを確保できません")]
    OutOfMemory,
}
