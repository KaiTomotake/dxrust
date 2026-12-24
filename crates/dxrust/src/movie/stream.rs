//! ファイルを、OSに渡せるCOMのストリームにする処理。

use std::{
    any::Any,
    ffi::c_void,
    io::{self, SeekFrom},
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use dxrust_core::FileRead;
use windows::{
    Win32::{
        Foundation::{
            E_FAIL,
            E_NOTIMPL,
            S_FALSE,
            S_OK,
            STG_E_ACCESSDENIED,
            STG_E_INVALIDFUNCTION,
            STG_E_INVALIDPOINTER,
            WIN32_ERROR,
        },
        System::Com::{
            ISequentialStream_Impl,
            IStream,
            IStream_Impl,
            LOCKTYPE,
            STATFLAG,
            STATSTG,
            STGC,
            STGM_READ,
            STGTY_STREAM,
            STREAM_SEEK,
            STREAM_SEEK_CUR,
            STREAM_SEEK_END,
            STREAM_SEEK_SET,
        },
    },
    core::{Error, HRESULT, Ref, Result, implement},
};

use crate::error::OsError;

/// ストリームを読む間に、利用者の[`Stream`](crate::Stream)で起きた失敗。
///
/// どちらも、OSの関数からは正しく伝わらない。読み込みの失敗を、OSがファイルの終わりとして扱うことがある。
#[derive(Clone, Default)]
pub(super) struct StreamFailure(Arc<Mutex<Failure>>);

#[derive(Default)]
struct Failure {
    /// OSのスレッドで捕捉し、OSの関数から戻った後に再開するpanic。
    panic: Option<Box<dyn Any + Send>>,
    /// 読み込みの、最初の失敗。
    error: Option<HRESULT>,
}

impl StreamFailure {
    fn lock(&self) -> MutexGuard<'_, Failure> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn catch<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        catch_unwind(AssertUnwindSafe(action)).unwrap_or_else(|payload| {
            let panic = &mut self.lock().panic;
            if panic.is_none() {
                *panic = Some(payload);
            } else {
                // 破棄がpanicしても、FFI境界を越えないようにする。
                std::mem::forget(payload);
            }
            Err(E_FAIL.into())
        })
    }

    /// 読み込みの失敗を記録し、OSに返すエラーを作る。
    fn record(&self, error: &io::Error) -> Error {
        // 0は、OSに成功として伝わってしまう。
        let code = (error.raw_os_error())
            .filter(|code| *code != 0)
            .map_or(E_FAIL, |code| WIN32_ERROR(code as u32).to_hresult());
        self.lock().error.get_or_insert(code);
        code.into()
    }

    /// 捕捉したpanicがあれば再開する。
    pub(super) fn resume_panic(&self) {
        let payload = self.lock().panic.take();
        if let Some(payload) = payload {
            resume_unwind(payload);
        }
    }

    /// 記録した読み込みの失敗を返す。
    pub(super) fn error(&self) -> Option<OsError> {
        let code = self.lock().error?;
        Some(OsError::new("動画ファイルの読み込み", code))
    }

    /// OSの関数から戻った後に呼ぶ。panicを再開し、失敗していれば、読み込みの失敗のほうを原因として返す。
    pub(super) fn check<T>(
        &self,
        result: std::result::Result<T, OsError>,
    ) -> std::result::Result<T, OsError> {
        self.resume_panic();
        result.map_err(|error| self.error().unwrap_or(error))
    }

    /// 記録した読み込みの失敗を忘れる。記録があったかを返す。
    pub(super) fn clear_error(&self) -> bool {
        self.lock().error.take().is_some()
    }
}

/// 複製したストリームが共有するファイル。
struct SharedFile {
    /// `Drop`で取り出すまで、必ず`Some`である。
    file: Mutex<Option<FileRead>>,
    failure: StreamFailure,
}

impl Drop for SharedFile {
    fn drop(&mut self) {
        // OSが`Release`を呼んだときに破棄されることがあるので、利用者の`Stream`の破棄で起きたpanicも、
        // FFI境界を越えないように捕捉する。開く途中ならその後に再開し、動画を閉じるときは捨てる。
        let file = (self.file.get_mut().unwrap_or_else(PoisonError::into_inner)).take();
        let _ = self.failure.catch(|| {
            drop(file);
            Ok(())
        });
    }
}

/// 読み取り専用のストリーム。OSの複数のスレッドから呼ばれる。
#[implement(IStream)]
struct ReadStream {
    file: Arc<SharedFile>,
    /// 複製したストリームが互いに影響しないように、別々に持つ位置。
    position: Mutex<u64>,
    failed: std::sync::atomic::AtomicBool,
}

fn policy() -> u32 {
    std::env::var("DXRUST_POLICY").map_or(0, |v| v.parse().unwrap())
}

// `#[implement]`は確かめないので、ここで確かめる。
const _: () = {
    const fn assert_shared<T: Send + Sync>() {}
    assert_shared::<ReadStream>();
};

/// `file`を読むストリームを作る。
pub(super) fn create_stream(file: FileRead, failure: StreamFailure) -> IStream {
    let file = Mutex::new(Some(file));
    ReadStream {
        file: Arc::new(SharedFile { file, failure }),
        position: Mutex::new(0),
        failed: std::sync::atomic::AtomicBool::new(false),
    }
    .into()
}

impl ReadStream {
    fn with_file<T>(&self, action: impl FnOnce(&mut FileRead) -> Result<T>) -> Result<T> {
        self.file.failure.catch(|| {
            let mut position = self.position.lock().unwrap_or_else(PoisonError::into_inner);
            let mut file = (self.file.file.lock()).unwrap_or_else(PoisonError::into_inner);
            let file = file.as_mut().ok_or(E_FAIL)?;
            file.seek(SeekFrom::Start(*position));
            let result = action(file);
            *position = file.tell();
            result
        })
    }
}

impl ISequentialStream_Impl for ReadStream_Impl {
    fn Read(&self, buffer: *mut c_void, len: u32, read: *mut u32) -> HRESULT {
        if buffer.is_null() {
            return STG_E_INVALIDPOINTER;
        }
        let len = len as usize;
        // SAFETY: `ISequentialStream::Read`の約束により、`buffer`は`len`バイトの書き込み可能な領域である。
        // 0で埋めるため、初期化した値への参照になる。
        let bytes = unsafe {
            buffer.write_bytes(0, len);
            std::slice::from_raw_parts_mut(buffer.cast::<u8>(), len)
        };
        // 0: 今のまま、1: 失敗し続ける、2: 初めから終わりとして返す、3: 1回だけ失敗を返し、後は終わりとして返す
        let policy = policy();
        let order = std::sync::atomic::Ordering::SeqCst;
        let was_failed = policy != 0 && self.failed.load(order);
        let mut result = if was_failed {
            Err(E_FAIL.into())
        } else {
            self.with_file(|file| {
                io::Read::read(file, bytes).map_err(|error| self.file.failure.record(&error))
            })
        };
        if result.is_err() {
            self.failed.store(true, order);
            if policy == 2 || policy == 3 && was_failed {
                result = Ok(0);
            }
        }
        if !read.is_null() {
            let count = result.as_ref().map_or(0, |count| *count);
            // SAFETY: 約束により、ヌルでない`read`は書き込み可能である。`count`は`len`以下である。
            unsafe { read.write(count as u32) };
        }
        match result {
            Ok(count) if count == len => S_OK,
            Ok(_) => S_FALSE,
            Err(error) => error.code(),
        }
    }

    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        STG_E_ACCESSDENIED
    }
}

impl IStream_Impl for ReadStream_Impl {
    fn Seek(&self, offset: i64, origin: STREAM_SEEK, position: *mut u64) -> Result<()> {
        let from = match origin {
            // 先頭からの位置は、符号なしの値として渡される。
            STREAM_SEEK_SET => SeekFrom::Start(offset as u64),
            STREAM_SEEK_CUR => SeekFrom::Current(offset),
            STREAM_SEEK_END => SeekFrom::End(offset),
            _ => return Err(STG_E_INVALIDFUNCTION.into()),
        };
        let new = self.with_file(|file| Ok(file.seek(from)))?;
        if !position.is_null() {
            // SAFETY: `IStream::Seek`の約束により、ヌルでない`position`は書き込み可能である。
            unsafe { position.write(new) };
        }
        Ok(())
    }

    fn SetSize(&self, _: u64) -> Result<()> {
        Err(STG_E_ACCESSDENIED.into())
    }

    fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Commit(&self, _: &STGC) -> Result<()> {
        Ok(())
    }

    fn Revert(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }

    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }

    fn Stat(&self, stat: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        if stat.is_null() {
            return Err(STG_E_INVALIDPOINTER.into());
        }
        let size = self.with_file(|file| Ok(file.size()))?;
        // SAFETY: `IStream::Stat`の約束により、ヌルでない`stat`は書き込み可能である。
        // 名前はヌルなので、呼び出し側が解放するものはない。
        unsafe {
            stat.write(STATSTG {
                r#type: STGTY_STREAM.0 as u32,
                cbSize: size,
                grfMode: STGM_READ,
                ..STATSTG::default()
            });
        }
        Ok(())
    }

    fn Clone(&self) -> Result<IStream> {
        let position = self.with_file(|file| Ok(file.tell()))?;
        Ok(ReadStream {
            file: Arc::clone(&self.file),
            position: Mutex::new(position),
            failed: std::sync::atomic::AtomicBool::new(
                self.failed.load(std::sync::atomic::Ordering::SeqCst),
            ),
        }
        .into())
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::{Foundation::ERROR_DISK_FULL, System::Com::STATFLAG_NONAME};

    use super::*;

    fn stream(data: &'static [u8]) -> IStream {
        create_stream(FileRead::open_mem(data), StreamFailure::default())
    }

    fn read(stream: &IStream, len: usize) -> (HRESULT, Vec<u8>) {
        let mut buffer = vec![0xAA; len];
        let mut count = 0;
        // SAFETY: `buffer`は`len`バイトで、`count`は書き込み可能である。
        let result =
            unsafe { stream.Read(buffer.as_mut_ptr().cast(), len as u32, Some(&mut count)) };
        buffer.truncate(count as usize);
        (result, buffer)
    }

    fn seek(stream: &IStream, offset: i64, origin: STREAM_SEEK) -> Result<u64> {
        let mut position = 0;
        // SAFETY: `position`は書き込み可能である。
        unsafe { stream.Seek(offset, origin, Some(&mut position)) }.map(|()| position)
    }

    #[test]
    fn 読み取りと位置の移動ができる() {
        let stream = stream(b"0123456789");
        assert_eq!(read(&stream, 4), (S_OK, b"0123".to_vec()));
        assert_eq!(seek(&stream, 2, STREAM_SEEK_CUR), Ok(6));
        assert_eq!(read(&stream, 4), (S_OK, b"6789".to_vec()));
        assert_eq!(read(&stream, 1), (S_FALSE, vec![]));
        assert_eq!(seek(&stream, -3, STREAM_SEEK_END), Ok(7));
        assert_eq!(read(&stream, 5), (S_FALSE, b"789".to_vec()));
        assert_eq!(seek(&stream, 1, STREAM_SEEK_SET), Ok(1));
        assert_eq!(read(&stream, 1), (S_OK, b"1".to_vec()));
        assert_eq!(
            seek(&stream, 0, STREAM_SEEK(9)).unwrap_err().code(),
            STG_E_INVALIDFUNCTION
        );
        // SAFETY: 位置を受け取らないことは、認められている。
        unsafe { stream.Seek(5, STREAM_SEEK_SET, None) }.unwrap();
        assert_eq!(read(&stream, 1), (S_OK, b"5".to_vec()));
    }

    #[test]
    fn 大きさを返す() {
        let mut stat = STATSTG::default();
        // SAFETY: `stat`は書き込み可能である。
        unsafe { stream(b"12345").Stat(&mut stat, STATFLAG_NONAME) }.unwrap();
        assert_eq!((stat.cbSize, stat.r#type), (5, STGTY_STREAM.0 as u32));
        assert!(stat.pwcsName.is_null());
        assert_eq!(stat.grfMode, STGM_READ);
    }

    #[test]
    fn ヌルのポインターを扱う() {
        let stream = stream(b"12345");
        // SAFETY: ヌルを渡したときの動作を調べる。書き込む先は、どれも1バイト以上ある。
        unsafe {
            assert_eq!(
                stream.Read(std::ptr::null_mut(), 1, None),
                STG_E_INVALIDPOINTER
            );
            let mut byte = 0_u8;
            assert_eq!(stream.Read((&raw mut byte).cast(), 1, None), S_OK);
            assert_eq!(byte, b'1');
            let result = stream.Stat(std::ptr::null_mut(), STATFLAG_NONAME);
            assert_eq!(result.unwrap_err().code(), STG_E_INVALIDPOINTER);
        }
    }

    #[test]
    fn 対応しない操作をエラーにする() {
        let stream = stream(b"12345");
        // SAFETY: 渡す参照は有効である。
        unsafe {
            let code = |result: Result<()>| result.unwrap_err().code();
            assert_eq!(code(stream.CopyTo(&stream, 1, None, None)), E_NOTIMPL);
            assert_eq!(code(stream.Revert()), E_NOTIMPL);
            let lock = LOCKTYPE(1);
            assert_eq!(code(stream.LockRegion(0, 1, lock)), STG_E_INVALIDFUNCTION);
            assert_eq!(code(stream.UnlockRegion(0, 1, 1)), STG_E_INVALIDFUNCTION);
            // 書き込まないので、確定するものはない。
            stream.Commit(STGC(0)).unwrap();
        }
    }

    #[test]
    fn 位置の移動と破棄でのpanicを捕捉する() {
        struct Panicking {
            seeks: u32,
        }
        impl io::Read for Panicking {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Ok(0)
            }
        }
        impl io::Seek for Panicking {
            fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
                self.seeks += 1;
                // 大きさを調べた後の移動で、panicする。
                assert!(self.seeks <= 3, "移動でのpanic");
                Ok(5)
            }
        }
        impl Drop for Panicking {
            fn drop(&mut self) {
                panic!("破棄でのpanic");
            }
        }

        let failure = StreamFailure::default();
        let file = FileRead::new(Panicking { seeks: 0 }).unwrap();
        let stream = create_stream(file, failure.clone());
        let resume = || catch_unwind(AssertUnwindSafe(|| failure.resume_panic()));
        resume().unwrap();
        let mut results = (0..5).map(|_| {
            let mut byte = 0_u8;
            // SAFETY: `byte`は1バイトの書き込み可能な領域である。
            let _ = unsafe { stream.Read((&raw mut byte).cast(), 1, None) };
            let _ = seek(&stream, 1, STREAM_SEEK_SET);
            resume()
        });
        let payload = results.find_map(std::result::Result::err).unwrap();
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"移動でのpanic"));
        drop(stream);
        let payload = resume().unwrap_err();
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"破棄でのpanic"));
    }

    #[test]
    fn 複製したストリームは別の位置を読む() {
        let stream = stream(b"0123456789");
        assert_eq!(read(&stream, 3), (S_OK, b"012".to_vec()));
        // SAFETY: 前提条件はない。
        let clone = unsafe { stream.Clone() }.unwrap();
        assert_eq!(read(&clone, 2), (S_OK, b"34".to_vec()));
        assert_eq!(read(&stream, 1), (S_OK, b"3".to_vec()));
        assert_eq!(seek(&stream, 8, STREAM_SEEK_SET), Ok(8));
        assert_eq!(read(&clone, 1), (S_OK, b"5".to_vec()));
        // 元のストリームを破棄しても、ファイルは開いたままになる。
        drop(stream);
        assert_eq!(read(&clone, 2), (S_OK, b"67".to_vec()));
    }

    #[test]
    fn 読み込みの失敗を原因として優先する() {
        let failure = StreamFailure::default();
        let other = OsError::new("ReadSample", E_NOTIMPL);
        assert_eq!(failure.check::<()>(Err(other.clone())), Err(other.clone()));
        failure.record(&io::Error::from_raw_os_error(ERROR_DISK_FULL.0 as i32));
        let cause = OsError::new("動画ファイルの読み込み", ERROR_DISK_FULL.to_hresult());
        assert_eq!(failure.check::<()>(Err(other)), Err(cause));
        assert_eq!(failure.check(Ok(1)), Ok(1));
    }

    #[test]
    fn 書き込みを拒む() {
        let stream = stream(b"12345");
        // SAFETY: 渡すデータは1バイトである。
        let result = unsafe { stream.Write([1_u8].as_ptr().cast(), 1, None) };
        assert_eq!(result, STG_E_ACCESSDENIED);
        // SAFETY: 前提条件はない。
        let result = unsafe { stream.SetSize(0) };
        assert_eq!(result.unwrap_err().code(), STG_E_ACCESSDENIED);
    }

    #[test]
    fn 読み込みの失敗とpanicをエラーにする() {
        struct Failing(Option<io::Error>);
        impl io::Read for Failing {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(self.0.take().expect("試験のためのpanic"))
            }
        }
        impl io::Seek for Failing {
            fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
                Ok(if position == SeekFrom::End(0) { 100 } else { 0 })
            }
        }

        let disk_full = ERROR_DISK_FULL.to_hresult();
        for (error, code) in [
            (None, None),
            (Some(io::ErrorKind::PermissionDenied.into()), Some(E_FAIL)),
            (Some(io::Error::from_raw_os_error(0)), Some(E_FAIL)),
            (
                Some(io::Error::from_raw_os_error(ERROR_DISK_FULL.0 as i32)),
                Some(disk_full),
            ),
        ] {
            let failure = StreamFailure::default();
            let file = FileRead::new(Failing(error)).unwrap();
            let stream = create_stream(file, failure.clone());
            assert_eq!(read(&stream, 4), (code.unwrap_or(E_FAIL), vec![]));
            let resumed = catch_unwind(AssertUnwindSafe(|| failure.resume_panic()));
            assert_eq!(resumed.is_err(), code.is_none());
            let error = |code| OsError::new("動画ファイルの読み込み", code);
            assert_eq!(failure.error(), code.map(error));
            // 2回目の読み込みはpanicするが、記録したエラーは変わらない。
            assert_eq!(read(&stream, 4), (E_FAIL, vec![]));
            assert_eq!(failure.error(), code.map(error));
            catch_unwind(AssertUnwindSafe(|| failure.resume_panic())).unwrap_err();
            failure.resume_panic();
            assert_eq!(failure.clear_error(), code.is_some());
            assert_eq!(failure.error(), None);
            assert!(!failure.clear_error());
        }
    }
}
