//! 標準ライブラリにない、待たないTCPの接続。

use std::{
    net::{SocketAddr, TcpStream},
    os::windows::io::{AsRawSocket as _, FromRawSocket as _, RawSocket},
    sync::OnceLock,
};

use windows::Win32::{
    Foundation::{E_FAIL, WIN32_ERROR},
    Networking::WinSock::{
        AF_INET,
        AF_INET6,
        FD_SET,
        IPPROTO_TCP,
        SOCK_STREAM,
        SOCKADDR_IN,
        SOCKADDR_IN6,
        SOCKADDR_INET,
        SOCKET,
        SOCKET_ERROR,
        TIMEVAL,
        WSA_FLAG_NO_HANDLE_INHERIT,
        WSA_FLAG_OVERLAPPED,
        WSADATA,
        WSAEWOULDBLOCK,
        WSAGetLastError,
        WSASocketW,
        WSAStartup,
        connect,
        select,
    },
};

use crate::{OsError, error::OsResultExt as _};

/// WinSockの使用を始める。標準ライブラリと同じく、プロセスの終了まで使い続ける。
fn start_up() -> Result<(), OsError> {
    static RESULT: OnceLock<i32> = OnceLock::new();
    let code = *RESULT.get_or_init(|| {
        let mut data = WSADATA::default();
        // SAFETY: `data`は書き込み可能である。
        unsafe { WSAStartup(0x0202, &mut data) }
    });
    if code != 0 {
        let code = WIN32_ERROR(code as u32).to_hresult();
        return Err(OsError::new("WSAStartup", code));
    }
    Ok(())
}

/// 待たない設定のソケットを作り、接続を始める。完了は`is_connected`で調べる。
pub(super) fn start_connect(address: SocketAddr) -> Result<TcpStream, OsError> {
    start_up()?;
    let (family, length) = match address {
        SocketAddr::V4(_) => (AF_INET, size_of::<SOCKADDR_IN>()),
        SocketAddr::V6(_) => (AF_INET6, size_of::<SOCKADDR_IN6>()),
    };
    let flags = WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT;
    // SAFETY: 値を渡すだけである。
    let socket = unsafe {
        WSASocketW(
            i32::from(family.0),
            SOCK_STREAM.0,
            IPPROTO_TCP.0,
            None,
            0,
            flags,
        )
    }
    .os("WSASocketW")?;
    // SAFETY: 作ったばかりで、ほかに所有者がないTCPのソケットである。
    let stream = unsafe { TcpStream::from_raw_socket(socket.0 as RawSocket) };
    stream
        .set_nonblocking(true)
        .map_err(|error| OsError::from_io("ioctlsocket", &error))?;
    let address = SOCKADDR_INET::from(address);
    // SAFETY: `address`は、`family`に対応する型の値を先頭に持ち、`length`はその大きさである。
    let result = unsafe { connect(socket, (&raw const address).cast(), length as i32) };
    // SAFETY: スレッドごとの値を読むだけである。
    if result == SOCKET_ERROR && unsafe { WSAGetLastError() } != WSAEWOULDBLOCK {
        return Err(OsError::last("connect"));
    }
    Ok(stream)
}

/// `start_connect`で始めた接続が完了したかを、待たずに調べる。失敗していれば`Error`を返す。
pub(super) fn is_connected(stream: &TcpStream) -> Result<bool, OsError> {
    let mut connected = FD_SET {
        fd_count: 1,
        ..Default::default()
    };
    connected.fd_array[0] = SOCKET(stream.as_raw_socket() as usize);
    let mut failed = connected;
    let no_wait = TIMEVAL::default();
    // SAFETY: `connected`と`failed`は書き込み可能で、開いている1つのソケットを持つ。
    let count = unsafe {
        select(
            0,
            None,
            Some(&mut connected),
            Some(&mut failed),
            Some(&no_wait),
        )
    };
    if count == SOCKET_ERROR {
        return Err(OsError::last("select"));
    }
    if failed.fd_count == 0 {
        return Ok(connected.fd_count > 0);
    }
    Err(match stream.take_error() {
        Ok(Some(error)) | Err(error) => OsError::from_io("connect", &error),
        Ok(None) => OsError::new("connect", E_FAIL),
    })
}
