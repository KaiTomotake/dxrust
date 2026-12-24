//! 動画の形式ごとの、映像の復号に共通の形。

use dxrust_core::BaseImage;

use super::timeline::FrameRate;
use crate::error::OsError;

/// 動画の映像の情報。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MovieInfo {
    /// 幅と高さ。
    pub(super) size: (u32, u32),
    pub(super) rate: FrameRate,
    /// フレームの数。1以上。
    pub(super) total_frames: u64,
    /// 画像のアルファを不透明度として使うか。
    pub(super) has_alpha: bool,
}

/// 動画の映像を復号する処理。形式を増やすときは、これを実装する。
pub(super) trait MovieDecoder {
    fn info(&self) -> MovieInfo;

    /// 次の`read`で、`frame`の画像を返せるようにする。
    fn seek(&mut self, frame: u64) -> Result<(), OsError>;

    /// `frame`の時点で表示する画像まで進む。前の呼び出しと同じ画像なら`None`を返す。
    ///
    /// `frame`は、前の呼び出しか`seek`で渡した番号以上とする。開いた後と`seek`の後は、画像があれば必ず返す。
    /// 画像は`info`の大きさで、形式は`has_alpha`なら`ARGB8`、そうでなければ`XRGB8`とする。
    fn read(&mut self, frame: u64) -> Result<Option<BaseImage>, OsError>;
}
