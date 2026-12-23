//! 日付と時刻の型。

/// 日付と時刻です。DxLibの`DATEDATA`に当たります。
///
/// 新しい日時ほど大きい値として比較できます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateData {
    /// 年。
    pub year: u16,
    /// 月(1から12)。
    pub mon: u8,
    /// 日(1から31)。
    pub day: u8,
    /// 時(0から23)。
    pub hour: u8,
    /// 分(0から59)。
    pub min: u8,
    /// 秒(0から59)。
    pub sec: u8,
}
