//! 1プロセスに1つという制限と、`Dx`ごとの識別子。

use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use crate::Error;

const NONE: u8 = 0;
const INITIALIZING: u8 = 1;
const READY: u8 = 2;

static STATE: AtomicU8 = AtomicU8::new(NONE);
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// `Dx`ごとに異なる識別子。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InstanceId(u64);

/// 初期化の権利。破棄すると、次の初期化ができるようになる。
#[derive(Debug)]
pub(crate) struct InstanceSlot {
    id: InstanceId,
}

impl InstanceSlot {
    pub(crate) fn acquire() -> Result<Self, Error> {
        STATE
            .compare_exchange(NONE, INITIALIZING, Ordering::Acquire, Ordering::Relaxed)
            .map_err(|_| Error::AlreadyInitialized)?;
        Ok(Self {
            id: InstanceId(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
        })
    }

    pub(crate) fn id(&self) -> InstanceId {
        self.id
    }

    pub(crate) fn mark_ready(&self) {
        STATE.store(READY, Ordering::Release);
    }
}

impl Drop for InstanceSlot {
    fn drop(&mut self) {
        STATE.store(NONE, Ordering::Release);
    }
}

pub(crate) fn is_ready() -> bool {
    STATE.load(Ordering::Acquire) == READY
}
