//! 標準ライブラリにないソケットの処理。待たないTCPの接続と、Unicodeの名前の解決と、UDPの設定。

use std::{
    net::{SocketAddr, SocketAddrV4, SocketAddrV6, TcpStream, UdpSocket},
    os::windows::io::{AsRawSocket as _, FromRawSocket as _, RawSocket},
    sync::OnceLock,
};

use windows::{
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG, WIN32_ERROR},
        Networking::WinSock::{
            ADDRINFOW,
            AF_INET,
            AF_INET6,
            FD_SET,
            FreeAddrInfoW,
            GetAddrInfoW,
            IPPROTO_TCP,
            SIO_UDP_CONNRESET,
            SIO_UDP_NETRESET,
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
            WSAIoctl,
            WSASocketW,
            WSAStartup,
            connect,
            select,
        },
    },
    core::{BOOL, HSTRING, PCWSTR},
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

/// 名前からアドレスを調べる。ポート番号は0になる。
///
/// 標準ライブラリの`ToSocketAddrs`は、ASCII以外の名前を正しく渡せない。
pub(super) fn look_up(name: &str) -> Result<Vec<SocketAddr>, OsError> {
    if name.contains('\0') {
        return Err(OsError::new("GetAddrInfoW", E_INVALIDARG));
    }
    start_up()?;
    let name = HSTRING::from(name);
    let hints = ADDRINFOW {
        ai_socktype: SOCK_STREAM.0,
        ..Default::default()
    };
    let mut list = std::ptr::null_mut();
    // SAFETY: `name`はヌル文字で終わり、`list`は書き込み可能である。
    let code = unsafe { GetAddrInfoW(&name, PCWSTR::null(), Some(&hints), &mut list) };
    if code != 0 {
        let code = WIN32_ERROR(code as u32).to_hresult();
        return Err(OsError::new("GetAddrInfoW", code));
    }
    let mut addresses = Vec::new();
    let mut next = list.cast_const();
    // SAFETY: `next`は、`GetAddrInfoW`が作り、まだ解放していない一覧の要素か、終わりを表すヌルである。
    while let Some(info) = unsafe { next.as_ref() } {
        // SAFETY: `ai_addr`は、`ai_addrlen`バイトの、読み取り可能なアドレスを指す。
        addresses.extend(unsafe { read_address(info) });
        next = info.ai_next;
    }
    // SAFETY: `GetAddrInfoW`が作った一覧で、以後は使わない。
    unsafe { FreeAddrInfoW(Some(list)) };
    Ok(addresses)
}

/// IPv4とIPv6のアドレスを読む。ほかの種類なら`None`。
///
/// # Safety
///
/// `info.ai_addr`は、`info.ai_addrlen`バイトの、読み取り可能なアドレスを指さなければならない。
unsafe fn read_address(info: &ADDRINFOW) -> Option<SocketAddr> {
    if info.ai_family == i32::from(AF_INET.0) && info.ai_addrlen >= size_of::<SOCKADDR_IN>() {
        // SAFETY: 種類と大きさを確かめた。
        let address = unsafe { info.ai_addr.cast::<SOCKADDR_IN>().read_unaligned() };
        Some(SocketAddrV4::new(address.sin_addr.into(), 0).into())
    } else if info.ai_family == i32::from(AF_INET6.0)
        && info.ai_addrlen >= size_of::<SOCKADDR_IN6>()
    {
        // SAFETY: 種類と大きさを確かめた。
        let address = unsafe { info.ai_addr.cast::<SOCKADDR_IN6>().read_unaligned() };
        // SAFETY: 共用体のどちらの項目も`u32`で、どの値も有効である。
        let scope_id = unsafe { address.Anonymous.sin6_scope_id };
        Some(SocketAddrV6::new(address.sin6_addr.into(), 0, 0, scope_id).into())
    } else {
        None
    }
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
    match stream.take_error() {
        Ok(Some(error)) | Err(error) => Err(OsError::from_io("connect", &error)),
        // `failed`は、接続した後に帯域外データが届いたときにも残る。
        Ok(None) if connected.fd_count > 0 => Ok(true),
        Ok(None) => Err(OsError::new("connect", E_FAIL)),
    }
}

/// 前に送ったデータが届かなかったことを、次の送受信の失敗として知らせないようにする。
///
/// 知らせると、どのデータが届かなかったか分からないうえに、取り除かずに読むときは通知が残り続け、
/// 後から届いたデータが見えなくなる。
pub(super) fn ignore_unreachable(socket: &UdpSocket) -> Result<(), OsError> {
    stop_udp_notification(socket, SIO_UDP_CONNRESET)?;
    // 転送できる回数を超えたという通知。古いWindowsにはこの設定がないため、失敗は無視する。
    let _ = stop_udp_notification(socket, SIO_UDP_NETRESET);
    Ok(())
}

fn stop_udp_notification(socket: &UdpSocket, code: u32) -> Result<(), OsError> {
    let enabled = BOOL::from(false);
    let mut written = 0;
    // SAFETY: 開いているソケットに、読み取り可能な`BOOL`と、その大きさを渡す。`written`は書き込み可能である。
    let result = unsafe {
        WSAIoctl(
            SOCKET(socket.as_raw_socket() as usize),
            code,
            Some((&raw const enabled).cast()),
            size_of::<BOOL>() as u32,
            None,
            0,
            &mut written,
            None,
            None,
        )
    };
    if result == SOCKET_ERROR {
        return Err(OsError::last("WSAIoctl"));
    }
    Ok(())
}
