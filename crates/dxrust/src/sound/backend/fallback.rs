//! 使えない出力方式を飛ばして、次の方式を使う出力。

use std::sync::Arc;

use windows::Win32::Foundation::E_NOTIMPL;

use super::{Backend, Body};
use crate::error::OsError;

/// 並んだ順に試し、初めに使えたもので出力する。
///
/// 出力している途中で使えなくなったときも、次の方式に移る。すべて使えないときは、最初の方式の失敗の原因を返す。
#[derive(Debug)]
pub(crate) struct Fallback(pub(crate) Vec<Arc<dyn Backend>>);

impl Backend for Fallback {
    fn run(&self, samples_per_sec: u32, body: Body<'_>) -> Result<(), OsError> {
        let mut first_error = None;
        for backend in &self.0 {
            match backend.run(samples_per_sec, body) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        // 方式が1つもないことは、初期化で拒否している。
        Err(first_error.unwrap_or_else(|| OsError::new("音を出力する処理", E_NOTIMPL)))
    }
}
