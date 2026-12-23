//! 時刻とカウンター、待機。

use std::{sync::OnceLock, time::Duration};

use windows::Win32::System::{
    Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
    SystemInformation::GetLocalTime,
};

use crate::{DateData, Dx, Error};

/// [`Dx::wait_timer`]で、眠らずに待つ最後の時間(ミリ秒)。原典と同じ値。
const SPIN_MILLI_SECONDS: u32 = 4;

/// OSの高精度カウンターの値を、ミリ秒に変換して返します。`GetNowCount`に当たります。
///
/// 0になる時点は決まっていません。2つの値の差を経過時間として使います。値が減ることはありません。
pub fn now_count() -> u64 {
    conv_sys_performance_count_to_milli_seconds(now_sys_performance_count())
}

/// OSの高精度カウンターの値を、マイクロ秒に変換して返します。`GetNowHiPerformanceCount`に当たります。
///
/// [`now_count`]と同じ時点から数えます。
pub fn now_hi_performance_count() -> u64 {
    conv_sys_performance_count_to_micro_seconds(now_sys_performance_count())
}

/// OSの高精度カウンターの値を返します。`GetNowSysPerformanceCount`に当たります。
///
/// 1秒あたりに増える数は[`sys_performance_frequency`]で分かります。
pub fn now_sys_performance_count() -> u64 {
    let mut count = 0;
    // SAFETY: `count`は書き込み可能である。
    // 対応するすべてのWindowsで必ず成功すると、文書で定められている。
    let _ = unsafe { QueryPerformanceCounter(&mut count) };
    count.unsigned_abs()
}

/// OSの高精度カウンターが1秒あたりに増える数を返します。`GetSysPerformanceFrequency`に当たります。
///
/// 値は、OSが起動している間は変わりません。
pub fn sys_performance_frequency() -> u64 {
    static FREQUENCY: OnceLock<u64> = OnceLock::new();
    *FREQUENCY.get_or_init(|| {
        let mut frequency = 0;
        // SAFETY: `frequency`は書き込み可能である。
        // 対応するすべてのWindowsで必ず成功し、0にならないと、文書で定められている。
        let _ = unsafe { QueryPerformanceFrequency(&mut frequency) };
        // 文書に反して0が返っても、変換で0除算をしないようにする。
        frequency.unsigned_abs().max(1)
    })
}

/// 高精度カウンターの値を秒に変換します。`ConvSysPerformanceCountToSeconds`に当たります。
///
/// 1未満は切り捨てます。
pub fn conv_sys_performance_count_to_seconds(count: u64) -> u64 {
    count / sys_performance_frequency()
}

/// 高精度カウンターの値をミリ秒に変換します。`ConvSysPerformanceCountToMilliSeconds`に当たります。
///
/// 1未満は切り捨てます。`u64`で表せないときは`u64::MAX`を返します。
pub fn conv_sys_performance_count_to_milli_seconds(count: u64) -> u64 {
    mul_div(count, 1_000, sys_performance_frequency())
}

/// 高精度カウンターの値をマイクロ秒に変換します。`ConvSysPerformanceCountToMicroSeconds`に当たります。
///
/// 1未満は切り捨てます。`u64`で表せないときは`u64::MAX`を返します。
pub fn conv_sys_performance_count_to_micro_seconds(count: u64) -> u64 {
    mul_div(count, 1_000_000, sys_performance_frequency())
}

/// 高精度カウンターの値をナノ秒に変換します。`ConvSysPerformanceCountToNanoSeconds`に当たります。
///
/// 1未満は切り捨てます。`u64`で表せないときは`u64::MAX`を返します。
pub fn conv_sys_performance_count_to_nano_seconds(count: u64) -> u64 {
    mul_div(count, 1_000_000_000, sys_performance_frequency())
}

/// 秒を高精度カウンターの値に変換します。`ConvSecondsToSysPerformanceCount`に当たります。
///
/// `u64`で表せないときは`u64::MAX`を返します。
pub fn conv_seconds_to_sys_performance_count(seconds: u64) -> u64 {
    seconds.saturating_mul(sys_performance_frequency())
}

/// ミリ秒を高精度カウンターの値に変換します。`ConvMilliSecondsToSysPerformanceCount`に当たります。
///
/// 1未満は切り捨てます。`u64`で表せないときは`u64::MAX`を返します。
pub fn conv_milli_seconds_to_sys_performance_count(milli_seconds: u64) -> u64 {
    mul_div(milli_seconds, sys_performance_frequency(), 1_000)
}

/// マイクロ秒を高精度カウンターの値に変換します。`ConvMicroSecondsToSysPerformanceCount`に当たります。
///
/// 1未満は切り捨てます。`u64`で表せないときは`u64::MAX`を返します。
pub fn conv_micro_seconds_to_sys_performance_count(micro_seconds: u64) -> u64 {
    mul_div(micro_seconds, sys_performance_frequency(), 1_000_000)
}

/// ナノ秒を高精度カウンターの値に変換します。`ConvNanoSecondsToSysPerformanceCount`に当たります。
///
/// 1未満は切り捨てます。`u64`で表せないときは`u64::MAX`を返します。
pub fn conv_nano_seconds_to_sys_performance_count(nano_seconds: u64) -> u64 {
    mul_div(nano_seconds, sys_performance_frequency(), 1_000_000_000)
}

/// 途中の桁あふれなしで、`value * mul / div`を求める。
fn mul_div(value: u64, mul: u64, div: u64) -> u64 {
    let result = u128::from(value) * u128::from(mul) / u128::from(div);
    u64::try_from(result).unwrap_or(u64::MAX)
}

/// 現在の日時を、PCに設定されたタイムゾーンで返します。`GetDateTime`に当たります。
pub fn date_time() -> DateData {
    // SAFETY: 前提条件はない。
    let time = unsafe { GetLocalTime() };
    // 年以外は、`u8`に収まる値だけが返る。
    DateData {
        year: time.wYear,
        mon: time.wMonth as u8,
        day: time.wDay as u8,
        hour: time.wHour as u8,
        min: time.wMinute as u8,
        sec: time.wSecond as u8,
    }
}

/// 待機の関数です。
impl Dx {
    /// `wait_time`ミリ秒が過ぎるまで待ちます。`WaitTimer`に当たります。
    ///
    /// 4ミリ秒より長く待つときは、その間も[`Dx::process_message`]でメッセージを処理します。
    /// 終了することが決まると、残りの時間を待たずに戻ります。
    ///
    /// # Errors
    ///
    /// [`Dx::process_message`]が失敗したときは、そのエラーを返します。
    pub fn wait_timer(&self, wait_time: u32) -> Result<(), Error> {
        self.enter();
        let start = now_sys_performance_count();
        let after = |milli_seconds: u32| {
            start.saturating_add(conv_milli_seconds_to_sys_performance_count(
                milli_seconds.into(),
            ))
        };

        let sleep_end = after(wait_time.saturating_sub(SPIN_MILLI_SECONDS));
        while now_sys_performance_count() < sleep_end {
            if !self.process_message()? {
                return Ok(());
            }
            // 標準ライブラリは高精度のタイマーを使うため、原典の`timeBeginPeriod`は要らない。
            std::thread::sleep(Duration::from_millis(1));
        }
        let end = after(wait_time);
        while now_sys_performance_count() < end {
            std::hint::spin_loop();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 途中の桁あふれなしで計算する() {
        assert_eq!(mul_div(0, 1_000, 10_000_000), 0);
        // 切り捨てる。
        assert_eq!(mul_div(9_999, 1_000, 10_000_000), 0);
        assert_eq!(mul_div(10_000, 1_000, 10_000_000), 1);
        assert_eq!(mul_div(19_999, 1_000, 10_000_000), 1);
        assert_eq!(mul_div(3, 1_000_000_000, 7), 428_571_428);
        // 積は64ビットを超えるが、商は収まる。
        assert_eq!(mul_div(u64::MAX, 1_000, 10_000_000), 1_844_674_407_370_955);
        assert_eq!(mul_div(u64::MAX, 7, 7), u64::MAX);
        // 2の53乗 + 1。`f64`では表せない。
        assert_eq!(
            mul_div(9_007_199_254_740_993, 1_000_000_000, 1_000_000_000),
            9_007_199_254_740_993
        );
        // 商も収まらない。
        assert_eq!(mul_div(u64::MAX, 8, 7), u64::MAX);
    }
}
