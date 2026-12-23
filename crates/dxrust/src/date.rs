use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime, TIME_ZONE_INFORMATION},
};

use crate::{Error, error::OsResultExt as _};

/// 1601年1月1日から1970年1月1日までの、100ナノ秒を単位とする時間。
const UNIX_EPOCH_TICKS: i128 = 116_444_736_000_000_000;

/// 日付と時刻です。DxLibの`DATEDATA`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateData {
    /// 年。
    pub year: u16,
    /// 月。1から12です。
    pub mon: u8,
    /// 日。1から31です。
    pub day: u8,
    /// 時。0から23です。
    pub hour: u8,
    /// 分。0から59です。
    pub min: u8,
    /// 秒。0から59です。
    pub sec: u8,
}

impl DateData {
    /// [`FileInfo`](crate::FileInfo)などの日時を、PCに設定されたタイムゾーンの日付と時刻に変換します。
    ///
    /// 夏時間は、その日時に実施されていたかどうかで適用します。1秒に満たない部分は切り捨てます。
    ///
    /// # Errors
    ///
    /// Windowsが扱えない日時では[`Error::DateTime`]を返します。
    pub fn from_system_time(time: SystemTime) -> Result<Self, Error> {
        convert(time, None)
    }
}

/// `zone`が`None`なら、PCに設定されたタイムゾーンを使う。
fn convert(time: SystemTime, zone: Option<&TIME_ZONE_INFORMATION>) -> Result<DateData, Error> {
    let ticks = |duration: Duration| (duration.as_nanos() / 100) as i128;
    let ticks = UNIX_EPOCH_TICKS
        + match time.duration_since(UNIX_EPOCH) {
            Ok(after) => ticks(after),
            Err(before) => -ticks(before.duration()),
        };
    convert_ticks(ticks, zone)
}

/// `ticks`は、1601年1月1日からの、100ナノ秒を単位とする時間。
fn convert_ticks(ticks: i128, zone: Option<&TIME_ZONE_INFORMATION>) -> Result<DateData, Error> {
    // 負の値は、APIが受け付けない大きな値になる。
    let file_time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: 渡す参照は呼び出しの間有効で、出力先は書き込み可能である。
    unsafe {
        FileTimeToSystemTime(&file_time, &mut utc)
            .os("FileTimeToSystemTime")
            .map_err(Error::DateTime)?;
        SystemTimeToTzSpecificLocalTime(zone.map(std::ptr::from_ref), &utc, &mut local)
            .os("SystemTimeToTzSpecificLocalTime")
            .map_err(Error::DateTime)?;
    }
    // APIが返す月から秒までの値は、必ず`u8`に収まる。
    Ok(DateData {
        year: local.wYear,
        mon: local.wMonth as u8,
        day: local.wDay as u8,
        hour: local.wHour as u8,
        min: local.wMinute as u8,
        sec: local.wSecond as u8,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn date(year: u16, mon: u8, day: u8, hour: u8, min: u8, sec: u8) -> DateData {
        DateData {
            year,
            mon,
            day,
            hour,
            min,
            sec,
        }
    }

    fn unix(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    #[test]
    fn 協定世界時を日付に変換する() {
        let utc = TIME_ZONE_INFORMATION::default();
        let convert = |time| convert(time, Some(&utc)).unwrap();
        assert_eq!(convert(UNIX_EPOCH), date(1970, 1, 1, 0, 0, 0));
        // 2^31秒。2038年問題の境界。
        assert_eq!(convert(unix(0x8000_0000)), date(2038, 1, 19, 3, 14, 8));
        assert_eq!(convert(unix(951_782_400)), date(2000, 2, 29, 0, 0, 0));
        // FILETIMEの起点。
        let origin = UNIX_EPOCH - Duration::from_secs(11_644_473_600);
        assert_eq!(convert(origin), date(1601, 1, 1, 0, 0, 0));
        let fraction = unix(59) + Duration::from_millis(999);
        assert_eq!(convert(fraction), date(1970, 1, 1, 0, 0, 59));
    }

    #[test]
    fn 時差と夏時間を適用する() {
        // 日本。UTC+9。
        let japan = TIME_ZONE_INFORMATION {
            Bias: -540,
            ..Default::default()
        };
        assert_eq!(
            convert(unix(1_704_034_800), Some(&japan)).unwrap(),
            date(2024, 1, 1, 0, 0, 0)
        );
        // 米国の太平洋時間。3月の第2日曜日から11月の第1日曜日までが夏時間。
        let sunday = |month, week| SYSTEMTIME {
            wMonth: month,
            wDay: week,
            wHour: 2,
            ..Default::default()
        };
        let pacific = TIME_ZONE_INFORMATION {
            Bias: 480,
            StandardDate: sunday(11, 1),
            DaylightDate: sunday(3, 2),
            DaylightBias: -60,
            ..Default::default()
        };
        // 2024-01-15と2024-07-15の、UTCの20時。
        assert_eq!(
            convert(unix(1_705_348_800), Some(&pacific)).unwrap(),
            date(2024, 1, 15, 12, 0, 0)
        );
        assert_eq!(
            convert(unix(1_721_073_600), Some(&pacific)).unwrap(),
            date(2024, 7, 15, 13, 0, 0)
        );
    }

    #[test]
    fn 扱えない日時をエラーにする() {
        let utc = TIME_ZONE_INFORMATION::default();
        // FileTimeToSystemTimeは、2^63以上の値を受け付けない。
        for ticks in [1 << 63, -1] {
            assert!(
                matches!(convert_ticks(ticks, Some(&utc)), Err(Error::DateTime(_))),
                "{ticks}"
            );
        }
        // 地方時が1601年より前になる。
        let pacific = TIME_ZONE_INFORMATION {
            Bias: 480,
            ..Default::default()
        };
        assert!(matches!(
            convert_ticks(0, Some(&pacific)),
            Err(Error::DateTime(_))
        ));
    }
}
