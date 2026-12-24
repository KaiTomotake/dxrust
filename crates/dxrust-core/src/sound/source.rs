use std::sync::Arc;

use super::route::{PlayPlan, StreamSection};
use crate::SoundFormat;

/// 1つの音が持てるチャンネルの最大の数です。
pub const MAX_CHANNELS: usize = 8;

/// ミキサーが読む、音の標本の供給元です。
///
/// 再生位置とループはミキサーが管理します。供給元は、求められた位置の標本を返すだけです。
pub trait SampleSource: Send {
    /// 音の形式を返します。途中で変えることはできません。
    fn format(&self) -> SoundFormat;

    /// 音の長さをサンプル数で返します。途中で変えることはできません。
    fn total_samples(&self) -> u64;

    /// `position`からの標本を`samples`に書き込みます。値は、-1から1までを基準とします。
    ///
    /// `samples`には、チャンネルの順に並べた標本の組が、ちょうど収まります。
    /// 範囲は[`Self::total_samples`]を超えません。多くの場合は続きを求めますが、少し前に戻ることも、
    /// ループなどで離れた位置に移ることもあります。
    ///
    /// 音を出力するスレッドから呼びます。長い時間止まると、音が途切れます。
    fn read(&mut self, position: u64, samples: &mut [f32]);

    /// 直前の[`Self::read`]で、まだ用意していない標本などを無音にしたかを返します。
    ///
    /// `true`を返すと、次に混ぜるときに読み直します。
    fn is_incomplete(&self) -> bool {
        false
    }

    /// 途中を繰り返す音で、つなげた音のそれぞれの範囲を返します。空なら、全体を1つの音として扱います。
    ///
    /// [`StreamSource`](super::StreamSource)のためのものです。ほかの供給元では、空のままにします。
    fn sections(&self) -> Arc<[StreamSection]> {
        Arc::default()
    }

    /// これから再生する位置を伝えます。標本を先に用意する供給元が使います。
    ///
    /// 再生を始めたとき、止めたとき、設定が変わったときと、標本を混ぜるたびに呼びます。[`Self::read`]と同じく、
    /// 音を出力するスレッドから呼ぶことがあります。
    fn plan(&mut self, _plan: &PlayPlan) {}
}
