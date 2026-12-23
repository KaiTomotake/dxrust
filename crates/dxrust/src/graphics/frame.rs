//! フレームごとの統計。

use crate::system::sys_performance_frequency;

/// 直前のフレームの統計。原典の`GSYS.PerformanceInfo`に当たる。
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct FrameInfo {
    /// 最後の2回の表示の間に、GPUに描画を命令した回数。
    pub(super) draw_call_count: u32,
    /// 最後の2回の表示の時刻。新しい順に並ぶ。
    flip_times: [Option<u64>; 2],
}

impl FrameInfo {
    /// 画面を表示したときに呼ぶ。`time`は高精度カウンターの値。
    pub(super) fn next(self, draw_call_count: u32, time: u64) -> Self {
        Self {
            draw_call_count,
            flip_times: [Some(time), self.flip_times[0]],
        }
    }

    pub(super) fn fps(self) -> Option<f32> {
        let [Some(last), Some(previous)] = self.flip_times else {
            return None;
        };
        let elapsed = last.checked_sub(previous).filter(|&elapsed| elapsed > 0)?;
        Some((sys_performance_frequency() as f64 / elapsed as f64) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 最後の2回の間隔からフレーム数を計算する() {
        let frequency = sys_performance_frequency();
        let info = FrameInfo::default().next(3, 1000);
        assert_eq!((info.draw_call_count, info.fps()), (3, None));

        // 1秒の間隔。
        let info = info.next(5, 1000 + frequency);
        assert_eq!((info.draw_call_count, info.fps()), (5, Some(1.0)));

        // 4分の1秒の間隔。最初の時刻は使わない。
        let info = info.next(0, 1000 + frequency + frequency / 4);
        assert_eq!((info.draw_call_count, info.fps()), (0, Some(4.0)));
    }

    #[test]
    fn 時刻が進んでいなければ計算できない() {
        let info = FrameInfo::default().next(0, 7).next(0, 7);
        assert_eq!(info.fps(), None);
    }
}
