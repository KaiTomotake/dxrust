//! 時刻、乱数、クリップボード、リソース、OSとPCの情報。

mod clipboard;
mod info;
mod private_profile;
mod random;
mod resource;
mod time;

use std::cell::{Cell, RefCell};

use dxrust_core::RandHandle;
use windows::Win32::Foundation::HMODULE;

pub use self::{
    info::{
        PcInfo,
        VideoInfo,
        WindowsVersion,
        battery_life_percent,
        task_instance,
        use_mmx_flag,
        use_sse_flag,
        use_sse2_flag,
        window_os_version,
    },
    private_profile::open_private_profile,
    resource::ResourceId,
    time::{
        conv_micro_seconds_to_sys_performance_count,
        conv_milli_seconds_to_sys_performance_count,
        conv_nano_seconds_to_sys_performance_count,
        conv_seconds_to_sys_performance_count,
        conv_sys_performance_count_to_micro_seconds,
        conv_sys_performance_count_to_milli_seconds,
        conv_sys_performance_count_to_nano_seconds,
        conv_sys_performance_count_to_seconds,
        date_time,
        now_count,
        now_hi_performance_count,
        now_sys_performance_count,
        sys_performance_frequency,
    },
};

/// 初期化後の、OSに関わる状態。
pub(crate) struct SystemState {
    random: RefCell<RandHandle>,
    /// リソースを読むモジュール。`None`なら実行ファイル。
    resource_module: Cell<Option<HMODULE>>,
}

impl SystemState {
    pub(crate) fn new() -> Self {
        Self {
            // 実行のたびに変わる初期値にする。下位32ビットだけを使う。
            random: RefCell::new(RandHandle::new(now_sys_performance_count() as u32)),
            resource_module: Cell::new(None),
        }
    }
}
