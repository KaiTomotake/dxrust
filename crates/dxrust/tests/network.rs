//! 通信の試験。ブロードキャストを除き、ループバックだけを使う。
//!
//! 通信形式の期待値は、原典の`DxNetwork.cpp`の`SendSocket`と`RecvSocket`から決めた。データの前に、
//! その長さを表す4バイトの整数をリトルエンディアンで付ける。相手には標準ライブラリのソケットを使う。
#![cfg(windows)]

mod common;

use std::{
    io::{self, Read as _, Write as _},
    net::{self, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    time::{Duration, Instant},
};

use common::TempDir;
use dxrust::{
    Dx,
    Error,
    HandleType,
    IpData,
    Ipv6Data,
    NetWork,
    NetWorkOptions,
    NetWorkState,
    NetworkError,
    UdpReceived,
    UdpSocket,
    host_ip_by_name,
    host_ip_by_name_ipv6,
    my_ip_address,
    my_ip_address_ipv6,
    windows::Win32::UI::WindowsAndMessaging::WM_ACTIVATE,
};

const LOCALHOST: [u8; 4] = [127, 0, 0, 1];
const TIME_OUT: Duration = Duration::from_secs(20);

const WSAEADDRINUSE: u32 = 10048;
const WSAECONNRESET: u32 = 10054;
const WSAECONNREFUSED: u32 = 10061;

fn start() -> Dx {
    common::builder().init().unwrap()
}

fn dx_protocol() -> NetWorkOptions {
    NetWorkOptions::default()
}

fn raw() -> NetWorkOptions {
    NetWorkOptions {
        use_dx_protocol: false,
        ..Default::default()
    }
}

/// `f`が`Some`を返すまで繰り返す。
#[track_caller]
fn wait<T>(mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = f() {
            return value;
        }
        assert!(start.elapsed() < TIME_OUT, "時間内に終わりません");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[track_caller]
fn wait_until(mut f: impl FnMut() -> bool) {
    wait(|| f().then_some(()));
}

#[track_caller]
fn accept(dx: &Dx) -> NetWork {
    wait(|| dx.new_accept_net_work().unwrap())
}

#[track_caller]
fn wait_length(dx: &Dx, net_work: &NetWork, length: usize) {
    wait_until(|| dx.net_work_data_length(net_work).unwrap() == length);
}

/// 届いているデータが、ちょうど`expected`であることを確かめて読む。
#[track_caller]
fn assert_recv(dx: &Dx, net_work: &NetWork, expected: &[u8]) {
    wait_length(dx, net_work, expected.len());
    let mut data = vec![0; expected.len()];
    assert_eq!(
        dx.net_work_recv(net_work, &mut data).unwrap(),
        Some(expected.len())
    );
    assert_eq!(data, expected);
    assert_eq!(dx.net_work_data_length(net_work).unwrap(), 0);
}

/// `dx`から、標準ライブラリのソケットに接続する。
fn connect_to_std(dx: &Dx, options: &NetWorkOptions) -> (NetWork, TcpStream) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let net_work = dx.connect_net_work(LOCALHOST, port, options).unwrap();
    let (stream, _) = listener.accept().unwrap();
    stream.set_read_timeout(Some(TIME_OUT)).unwrap();
    (net_work, stream)
}

/// 標準ライブラリのソケットから、受け付けている`dx`に接続する。
fn std_client(port: u16) -> TcpStream {
    TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap()
}

/// 閉じたときに、接続をリセットするようにする。
fn reset(stream: TcpStream) {
    use std::os::windows::io::AsRawSocket as _;

    use dxrust::windows::Win32::Networking::WinSock::{
        LINGER,
        SO_LINGER,
        SOCKET,
        SOL_SOCKET,
        setsockopt,
    };

    let linger = LINGER {
        l_onoff: 1,
        l_linger: 0,
    };
    // SAFETY: `linger`は、`SO_LINGER`が受け取る、ポインターを含まない構造体である。
    let bytes = unsafe {
        std::slice::from_raw_parts((&raw const linger).cast::<u8>(), size_of::<LINGER>())
    };
    let socket = SOCKET(stream.as_raw_socket() as usize);
    // SAFETY: 開いているソケットに、正しい大きさの値を渡す。
    let result = unsafe { setsockopt(socket, SOL_SOCKET, SO_LINGER, Some(bytes)) };
    assert_eq!(result, 0);
}

/// `error`の原因になった、WinSockのエラーコード。
fn win_sock_code(error: &dxrust::OsError) -> u32 {
    // `HRESULT_FROM_WIN32`は、下位16ビットに元の値を残す。
    assert_eq!(error.code() as u32 >> 16, 0x8007);
    error.code() as u32 & 0xFFFF
}

#[track_caller]
fn network_error<T: std::fmt::Debug>(result: Result<T, Error>) -> NetworkError {
    match result {
        Err(Error::Network(error)) => error,
        other => panic!("通信のエラーではありません: {other:?}"),
    }
}

const DISCONNECTED: NetworkError = NetworkError::Disconnected { source: None };

/// `dx`どうしで接続し、両方向に送る。
fn check_both_sides(ip: IpData, options: &NetWorkOptions) {
    let dx = start();
    let port = match ip {
        IpData::V4(_) => dx.preparation_listen_net_work(0, options),
        IpData::V6(_) => dx.preparation_listen_net_work_ipv6(0, options),
    }
    .unwrap();
    assert_ne!(port, 0);
    assert_eq!(dx.new_accept_net_work().unwrap(), None);

    let client = dx.connect_net_work(ip, port, options).unwrap();
    let server = accept(&dx);
    assert_ne!(client, server);
    assert_eq!(dx.new_accept_net_work().unwrap(), None);
    assert_eq!(dx.handle_num(HandleType::Network), 2);
    for net_work in [&client, &server] {
        assert_eq!(
            dx.net_work_accept_state(net_work).unwrap(),
            NetWorkState::Connected
        );
        assert_eq!(dx.net_work_ip(net_work).unwrap(), ip);
        assert_eq!(dx.net_work_recv(net_work, &mut [0]).unwrap(), None);
    }

    dx.net_work_send(&client, b"from client").unwrap();
    dx.net_work_send(&server, b"from the server").unwrap();
    assert_recv(&dx, &server, b"from client");
    assert_recv(&dx, &client, b"from the server");

    drop(client);
    assert_eq!(wait(|| dx.lost_net_work()), server);
    dx.end().unwrap();
}

#[test]
fn ipv4で接続して両方向に送る() {
    let _lock = common::lock();
    check_both_sides(LOCALHOST.into(), &dx_protocol());
    check_both_sides(LOCALHOST.into(), &raw());
}

#[test]
fn ipv6で接続して両方向に送る() {
    let _lock = common::lock();
    check_both_sides(Ipv6Addr::LOCALHOST.into(), &dx_protocol());
    check_both_sides(Ipv6Addr::LOCALHOST.into(), &raw());
}

#[test]
fn 独自の形式ではデータの前に長さを付けて送る() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, mut peer) = connect_to_std(&dx, &dx_protocol());
    let long: Vec<u8> = (0..1000_u32).map(|i| i as u8).collect();
    dx.net_work_send(&net_work, b"").unwrap();
    dx.net_work_send(&net_work, b"abc").unwrap();
    dx.net_work_send(&net_work, &long).unwrap();
    assert_eq!(dx.net_work_send_data_length(&net_work).unwrap(), 0);
    let mut bytes = vec![0; 7 + 4 + 1000];
    peer.read_exact(&mut bytes).unwrap();
    assert_eq!(&bytes[..7], b"\x03\0\0\0abc");
    // 1000 = 0x03E8
    assert_eq!(&bytes[7..11], [0xE8, 0x03, 0, 0]);
    assert_eq!(&bytes[11..], long);
}

#[test]
fn 設定の既定値はdxlibと同じである() {
    // 原典の`NonUseDXNetWorkProtocolFlag`の初期値は`FALSE`、`WSA_TIMEOUTWAIT`は2000ミリ秒である。
    let expected = NetWorkOptions {
        use_dx_protocol: true,
        connect_time_out: Duration::from_millis(2000),
    };
    assert_eq!(NetWorkOptions::default(), expected);
}

#[test]
fn 独自の形式を使わなければデータだけを送る() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, mut peer) = connect_to_std(&dx, &raw());
    dx.net_work_send(&net_work, b"abc").unwrap();
    dx.net_work_send(&net_work, b"de").unwrap();
    drop(net_work);
    let mut bytes = Vec::new();
    peer.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"abcde");
}

#[test]
fn 独自の形式ではそろうまで読めない() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, mut peer) = connect_to_std(&dx, &dx_protocol());
    // 1つ目は完全で、2つ目は6バイトのうち2バイトだけ届く。
    peer.write_all(b"\x02\0\0\0ab\x06\0\0\0cd").unwrap();
    wait_length(&dx, &net_work, 2);
    let mut buffer = [0; 3];
    assert_eq!(dx.net_work_recv(&net_work, &mut buffer).unwrap(), None);
    assert_eq!(buffer, [0; 3]);
    peer.write_all(b"efgh").unwrap();
    wait_length(&dx, &net_work, 8);

    // 送った単位と異なる長さでも読める。
    assert_eq!(
        dx.net_work_recv_to_peek(&net_work, &mut buffer).unwrap(),
        Some(3)
    );
    assert_eq!(&buffer, b"abc");
    assert_eq!(dx.net_work_data_length(&net_work).unwrap(), 8);
    assert_eq!(dx.net_work_recv(&net_work, &mut buffer).unwrap(), Some(3));
    assert_eq!(&buffer, b"abc");
    assert_eq!(dx.net_work_recv(&net_work, &mut []).unwrap(), Some(0));
    assert_recv(&dx, &net_work, b"defgh");
}

#[test]
fn 独自の形式を使わなければ届いた分だけ読む() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, mut peer) = connect_to_std(&dx, &raw());
    peer.write_all(b"\x02\0\0\0ab").unwrap();
    wait_length(&dx, &net_work, 6);
    let mut buffer = [9; 8];
    for _ in 0..2 {
        let count = dx.net_work_recv_to_peek(&net_work, &mut buffer).unwrap();
        assert_eq!(count, Some(6));
        assert_eq!(&buffer, b"\x02\0\0\0ab\x09\x09");
    }
    assert_eq!(
        dx.net_work_recv(&net_work, &mut buffer[..4]).unwrap(),
        Some(4)
    );
    assert_eq!(dx.net_work_recv(&net_work, &mut buffer).unwrap(), Some(2));
    assert_eq!(&buffer[..4], b"ab\0\0");
    assert_eq!(dx.net_work_recv(&net_work, &mut buffer).unwrap(), None);
}

#[test]
fn 受信したデータを捨てる() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, mut peer) = connect_to_std(&dx, &dx_protocol());
    peer.write_all(b"\x02\0\0\0ab\x03\0\0\0c").unwrap();
    wait_length(&dx, &net_work, 2);
    dx.net_work_recv_buffer_clear(&net_work).unwrap();
    assert_eq!(dx.net_work_data_length(&net_work).unwrap(), 0);
    // 一部だけ届いていたデータは、残りが届くと全体を読める。
    peer.write_all(b"de").unwrap();
    assert_recv(&dx, &net_work, b"cde");

    let (net_work, mut peer) = connect_to_std(&dx, &raw());
    peer.write_all(b"abc").unwrap();
    wait_length(&dx, &net_work, 3);
    dx.net_work_recv_buffer_clear(&net_work).unwrap();
    peer.write_all(b"d").unwrap();
    assert_recv(&dx, &net_work, b"d");
}

#[test]
fn 読む関数だけを呼んでも受信が進む() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, mut peer) = connect_to_std(&dx, &dx_protocol());
    let mut buffer = [0; 3];
    for i in 0..2 {
        peer.write_all(&[3, 0, 0, 0, i, 5, 6]).unwrap();
        let count = wait(|| match i {
            0 => dx.net_work_recv(&net_work, &mut buffer).unwrap(),
            _ => dx.net_work_recv_to_peek(&net_work, &mut buffer).unwrap(),
        });
        assert_eq!(count, 3);
        assert_eq!(buffer, [i, 5, 6]);
    }

    // 捨てる関数は、OSにだけ届いているデータも捨てる。
    let (net_work, mut peer) = connect_to_std(&dx, &raw());
    peer.write_all(b"abc").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    dx.net_work_recv_buffer_clear(&net_work).unwrap();
    assert_eq!(dx.net_work_data_length(&net_work).unwrap(), 0);
}

#[test]
fn 負の長さが届くと切断する() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, mut peer) = connect_to_std(&dx, &dx_protocol());
    peer.write_all(b"\x01\0\0\0a\xFF\xFF\xFF\xFFb").unwrap();
    assert_eq!(wait(|| dx.lost_net_work()), net_work);
    assert_recv(&dx, &net_work, b"a");
    let expected = NetworkError::InvalidDataLength { length: -1 };
    assert_eq!(
        network_error(dx.net_work_recv(&net_work, &mut [0])),
        expected
    );
    assert_eq!(network_error(dx.net_work_send(&net_work, b"c")), expected);
    // 相手からも、接続が切れたように見える。
    match peer.read(&mut [0]) {
        Ok(count) => assert_eq!(count, 0),
        Err(error) => assert!(
            matches!(
                error.kind(),
                io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
            ),
            "{error}"
        ),
    }
}

#[test]
fn 切断を検出した後も届いたデータを読める() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, mut peer) = connect_to_std(&dx, &dx_protocol());
    assert_eq!(dx.lost_net_work(), None);
    // 2つ目は、一部だけ届いたところで切断される。
    peer.write_all(b"\x03\0\0\0abc\x03\0\0\0de").unwrap();
    drop(peer);
    let lost = wait(|| dx.lost_net_work());
    assert_eq!(lost, net_work);
    assert_eq!(dx.lost_net_work(), None);
    assert_eq!(
        dx.net_work_accept_state(&net_work).unwrap(),
        NetWorkState::Lost
    );
    assert_eq!(dx.net_work_ip(&net_work).unwrap(), LOCALHOST.into());
    assert_eq!(dx.net_work_data_length(&net_work).unwrap(), 3);
    assert_eq!(
        network_error(dx.net_work_send(&net_work, b"x")),
        DISCONNECTED
    );
    let mut buffer = [0; 4];
    assert_eq!(
        network_error(dx.net_work_recv(&net_work, &mut buffer)),
        DISCONNECTED
    );
    assert_recv(&dx, &net_work, b"abc");
    assert_eq!(
        network_error(dx.net_work_recv(&net_work, &mut buffer[..1])),
        DISCONNECTED
    );
}

#[test]
fn 独自の形式を使わない接続の切断を検出する() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, mut peer) = connect_to_std(&dx, &raw());
    peer.write_all(b"abc").unwrap();
    drop(peer);
    // 状態を調べて切断を知ったときは、`lost_net_work`では返さない。
    wait_until(|| dx.net_work_accept_state(&net_work).unwrap() == NetWorkState::Lost);
    assert_eq!(dx.lost_net_work(), None);
    let mut buffer = [0; 8];
    assert_eq!(dx.net_work_recv(&net_work, &mut buffer).unwrap(), Some(3));
    assert_eq!(&buffer[..3], b"abc");
    assert_eq!(
        network_error(dx.net_work_recv(&net_work, &mut buffer)),
        DISCONNECTED
    );
}

#[test]
fn リセットされた原因を返す() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, peer) = connect_to_std(&dx, &dx_protocol());
    reset(peer);
    assert_eq!(wait(|| dx.lost_net_work()), net_work);
    let NetworkError::Disconnected {
        source: Some(source),
    } = network_error(dx.net_work_send(&net_work, b"x"))
    else {
        panic!("原因がありません");
    };
    assert_eq!(win_sock_code(&source), WSAECONNRESET);

    // 受信の関数のエラーで切断を知った後も、`lost_net_work`で返す。
    let (net_work, peer) = connect_to_std(&dx, &dx_protocol());
    reset(peer);
    wait(|| dx.net_work_recv(&net_work, &mut [0]).err());
    assert_eq!(dx.lost_net_work(), Some(net_work));

    // 送れなかったデータの長さは、切断された後も分かる。
    let (net_work, peer) = connect_to_std(&dx, &dx_protocol());
    fill(&dx, &net_work);
    let waiting = dx.net_work_send_data_length(&net_work).unwrap();
    reset(peer);
    assert_eq!(wait(|| dx.lost_net_work()), net_work);
    assert_eq!(dx.net_work_send_data_length(&net_work).unwrap(), waiting);
}

#[test]
fn 受け付ける前に接続が切られても受け付けを続ける() {
    let _lock = common::lock();
    let dx = start();
    let port = dx.preparation_listen_net_work(0, &raw()).unwrap();
    reset(std_client(port));
    let mut peer = std_client(port);
    peer.write_all(b"a").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    // 切られた接続は、得られることも、得られないこともある。
    let server = wait(|| {
        let server = dx.new_accept_net_work().unwrap()?;
        let mut buffer = [0];
        wait(|| dx.net_work_recv(&server, &mut buffer).transpose())
            .is_ok()
            .then_some(server)
    });
    assert_eq!(
        dx.net_work_accept_state(&server).unwrap(),
        NetWorkState::Connected
    );
}

#[test]
fn 切断された接続を順に1回ずつ返す() {
    let _lock = common::lock();
    let dx = start();
    let port = dx.preparation_listen_net_work(0, &dx_protocol()).unwrap();
    let mut peers = Vec::new();
    let mut servers = Vec::new();
    for _ in 0..4 {
        peers.push(std_client(port));
        servers.push(accept(&dx));
    }
    assert_eq!(dx.handle_num(HandleType::Network), 4);
    // 破棄した接続は返さない。
    drop(servers.remove(1));
    assert_eq!(dx.handle_num(HandleType::Network), 3);
    let kept = peers.remove(2);
    drop(peers);
    // どちらの切断も検出してから調べる。
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(wait(|| dx.lost_net_work()), servers[0]);
    assert_eq!(wait(|| dx.lost_net_work()), servers[2]);
    assert_eq!(dx.lost_net_work(), None);
    assert_eq!(
        dx.net_work_accept_state(&servers[1]).unwrap(),
        NetWorkState::Connected
    );
    drop(kept);
    assert_eq!(wait(|| dx.lost_net_work()), servers[1]);
}

#[test]
fn 接続された順に返し受け取る前に切断されたものも返す() {
    let _lock = common::lock();
    let dx = start();
    let port = dx.preparation_listen_net_work(0, &dx_protocol()).unwrap();
    let mut peers = Vec::new();
    for i in 0..3 {
        let mut peer = std_client(port);
        peer.write_all(&[1, 0, 0, 0, i]).unwrap();
        peers.push(peer);
    }
    drop(peers.remove(0));
    // 受け取るまでは、切断された接続として返さない。
    wait_until(|| {
        dx.process_net_message();
        dx.handle_num(HandleType::Network) == 3
    });
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(dx.lost_net_work(), None);

    let servers: Vec<_> = (0..3).map(|_| accept(&dx)).collect();
    for (i, server) in servers.iter().enumerate() {
        assert_recv(&dx, server, &[i as u8]);
    }
    assert_eq!(dx.lost_net_work().as_ref(), Some(&servers[0]));
    assert_eq!(dx.lost_net_work(), None);
}

#[test]
fn 受け付けをやめる() {
    let _lock = common::lock();
    let dx = start();
    assert_eq!(
        network_error(dx.stop_listen_net_work()),
        NetworkError::NotListening
    );
    let port = dx.preparation_listen_net_work(0, &raw()).unwrap();
    for result in [
        dx.preparation_listen_net_work(0, &raw()),
        dx.preparation_listen_net_work_ipv6(0, &raw()),
    ] {
        assert_eq!(network_error(result), NetworkError::AlreadyListening);
    }

    let mut peer = std_client(port);
    // 相手の接続が、受け付けられる状態になるのを待つ。
    std::thread::sleep(Duration::from_millis(200));
    dx.stop_listen_net_work().unwrap();
    assert_eq!(
        network_error(dx.stop_listen_net_work()),
        NetworkError::NotListening
    );
    // 受け付けた接続は、そのまま使える。
    let server = accept(&dx);
    peer.write_all(b"a").unwrap();
    assert_recv(&dx, &server, b"a");
    assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());

    // もう一度、別の設定で受け付けられる。
    let port = dx.preparation_listen_net_work(0, &dx_protocol()).unwrap();
    let mut peer = std_client(port);
    let server = accept(&dx);
    peer.write_all(b"\x01\0\0\0b").unwrap();
    assert_recv(&dx, &server, b"b");
}

#[test]
fn 使われているポートでは受け付けられない() {
    let _lock = common::lock();
    let dx = start();
    let other = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
    let port = other.local_addr().unwrap().port();
    let NetworkError::Os(error) = network_error(dx.preparation_listen_net_work(port, &raw()))
    else {
        panic!("OSのエラーではありません");
    };
    assert_eq!(win_sock_code(&error), WSAEADDRINUSE);
    // 失敗した後は、受け付けていない状態のままである。
    drop(other);
    assert_eq!(dx.preparation_listen_net_work(port, &raw()).unwrap(), port);
}

/// どのソケットも受け付けていないポート番号。
fn closed_port() -> u16 {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.local_addr().unwrap().port()
}

#[test]
fn 接続を断られるとエラーを返す() {
    let _lock = common::lock();
    let dx = start();
    let options = NetWorkOptions {
        connect_time_out: TIME_OUT,
        ..Default::default()
    };
    let result = dx.connect_net_work(LOCALHOST, closed_port(), &options);
    let NetworkError::Connect(error) = network_error(result) else {
        panic!("接続のエラーではありません");
    };
    assert_eq!(win_sock_code(&error), WSAECONNREFUSED);
    assert_eq!(dx.handle_num(HandleType::Network), 0);
}

#[test]
fn 待たない接続の完了と失敗を調べる() {
    let _lock = common::lock();
    let dx = start();
    let net_work = dx
        .connect_net_work_async(LOCALHOST, closed_port(), &dx_protocol())
        .unwrap();
    let error = wait(|| match dx.net_work_accept_state(&net_work) {
        Ok(NetWorkState::Connecting) => None,
        result => Some(network_error(result)),
    });
    assert!(matches!(&error, NetworkError::Connect(os) if win_sock_code(os) == WSAECONNREFUSED));
    // 失敗した接続は、切断された接続としては返さない。
    assert_eq!(dx.lost_net_work(), None);
    assert_eq!(dx.net_work_data_length(&net_work).unwrap(), 0);
    assert_eq!(network_error(dx.net_work_recv(&net_work, &mut [0])), error);
    assert_eq!(network_error(dx.net_work_send(&net_work, b"x")), error);

    let port = dx.preparation_listen_net_work(0, &dx_protocol()).unwrap();
    let client = dx
        .connect_net_work_async(LOCALHOST, port, &dx_protocol())
        .unwrap();
    wait_until(|| dx.net_work_accept_state(&client).unwrap() == NetWorkState::Connected);
    let server = accept(&dx);
    dx.net_work_send(&client, b"abc").unwrap();
    assert_recv(&dx, &server, b"abc");
}

#[test]
fn すべてのアドレスで受け付ける() {
    let _lock = common::lock();
    let dx = start();
    // 127.で始まるアドレスは、どれもこのPCを指す。127.0.0.1だけで受け付けていれば、届かない。
    let other = Ipv4Addr::new(127, 0, 0, 2);
    let port = dx.preparation_listen_net_work(0, &raw()).unwrap();
    let _client = dx.connect_net_work(other, port, &raw()).unwrap();
    accept(&dx);

    let socket = dx.make_udp_socket(Some(0)).unwrap();
    dx.net_work_send_udp(&socket, other, None, b"abc").unwrap();
    wait_until(|| dx.check_net_work_recv_udp(&socket).unwrap());

    // IPv6では、このPCの、ループバックでないアドレスを使う。なければ、確かめられない。
    dx.stop_listen_net_work().unwrap();
    for other in my_ip_address_ipv6().unwrap() {
        let port = dx.preparation_listen_net_work_ipv6(0, &raw()).unwrap();
        let _client = dx.connect_net_work(other, port, &raw()).unwrap();
        accept(&dx);
        dx.stop_listen_net_work().unwrap();

        let socket = dx.make_udp_socket_ipv6(Some(0)).unwrap();
        dx.net_work_send_udp(&socket, other, None, b"abc").unwrap();
        wait_until(|| dx.check_net_work_recv_udp(&socket).unwrap());
    }
}

#[test]
fn 帯域外データが届いた接続も完了する() {
    use std::os::windows::io::AsRawSocket as _;

    use dxrust::windows::Win32::Networking::WinSock::{MSG_OOB, SOCKET, send};

    let _lock = common::lock();
    let dx = start();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let net_work = dx.connect_net_work_async(LOCALHOST, port, &raw()).unwrap();
    let (peer, _) = listener.accept().unwrap();
    // SAFETY: 開いているソケットに送る。
    let sent = unsafe { send(SOCKET(peer.as_raw_socket() as usize), b"x", MSG_OOB) };
    assert_eq!(sent, 1);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        dx.net_work_accept_state(&net_work).unwrap(),
        NetWorkState::Connected
    );
}

#[test]
fn 接続が完了するまでは送れない() {
    let _lock = common::lock();
    let log = TempDir::new();
    let dx = start_with_log(&log);
    // 完了を調べる前は、相手の応答がないときと同じ状態である。Windowsは、断られた接続を約2秒間試し続ける。
    let net_work = dx
        .connect_net_work_async(LOCALHOST, closed_port(), &dx_protocol())
        .unwrap();
    assert_eq!(
        dx.net_work_accept_state(&net_work).unwrap(),
        NetWorkState::Connecting
    );
    assert_eq!(
        network_error(dx.net_work_send(&net_work, b"x")),
        NetworkError::NotConnected
    );
    assert_eq!(dx.net_work_recv(&net_work, &mut [0]).unwrap(), None);
    assert_eq!(dx.net_work_send_data_length(&net_work).unwrap(), 0);
    let text = dump(&dx, &log);
    assert!(text.contains("、接続中、未読 0バイト"), "{text}");
}

#[test]
fn 制限時間までに接続できなければエラーを返す() {
    let _lock = common::lock();
    let dx = start();
    let options = NetWorkOptions {
        connect_time_out: Duration::from_millis(100),
        ..Default::default()
    };
    // Windowsは、断られた接続を約2秒間試し続ける。
    let start = Instant::now();
    let result = dx.connect_net_work(LOCALHOST, closed_port(), &options);
    let elapsed = start.elapsed();
    assert_eq!(network_error(result), NetworkError::ConnectTimeOut);
    assert!(elapsed >= options.connect_time_out);
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");

    let options = NetWorkOptions {
        connect_time_out: Duration::ZERO,
        ..Default::default()
    };
    let result = dx.connect_net_work(LOCALHOST, closed_port(), &options);
    assert_eq!(network_error(result), NetworkError::ConnectTimeOut);
    assert_eq!(dx.handle_num(HandleType::Network), 0);
}

#[test]
fn 接続できないアドレスを拒む() {
    let _lock = common::lock();
    let dx = start();
    // ポート番号の0には接続できない。
    let results = [
        dx.connect_net_work(LOCALHOST, 0, &raw()),
        dx.connect_net_work_async(LOCALHOST, 0, &raw()),
        dx.connect_net_work_async(Ipv6Addr::LOCALHOST, 0, &raw()),
    ];
    for result in results {
        assert!(matches!(network_error(result), NetworkError::Connect(_)));
    }
    assert_eq!(dx.handle_num(HandleType::Network), 0);
}

#[test]
fn 同じ相手に別々に接続する() {
    let _lock = common::lock();
    let dx = start();
    let port = dx.preparation_listen_net_work(0, &raw()).unwrap();
    let first = dx.connect_net_work(LOCALHOST, port, &raw()).unwrap();
    let first_server = accept(&dx);
    let second = dx.connect_net_work(LOCALHOST, port, &raw()).unwrap();
    let second_server = accept(&dx);
    assert_ne!(first, second);
    assert_eq!(first.clone(), first);
    dx.net_work_send(&second, b"2").unwrap();
    dx.net_work_send(&first, b"1").unwrap();
    assert_recv(&dx, &first_server, b"1");
    assert_recv(&dx, &second_server, b"2");
}

/// OSが受け取らなくなるまで送り、送ったデータを返す。
fn fill(dx: &Dx, net_work: &NetWork) -> Vec<u8> {
    let mut sent = Vec::new();
    // OSは、しばらくしてから続きを受け取ることがある。未送信の長さが変わらなくなるまで続ける。
    let mut unchanged = 0;
    let mut waiting = 0;
    while unchanged < 20 {
        if waiting == 0 {
            assert!(sent.len() < 256 << 20, "OSが受け取り続けています");
            let start = sent.len() as u32 / 4;
            let part: Vec<u8> = (start..start + (256 << 10))
                .flat_map(u32::to_le_bytes)
                .collect();
            dx.net_work_send(net_work, &part).unwrap();
            sent.extend(part);
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
        let length = dx.net_work_send_data_length(net_work).unwrap();
        unchanged = if length == waiting && length > 0 {
            unchanged + 1
        } else {
            0
        };
        waiting = length;
    }
    sent
}

/// 独自の形式のデータを、終わりまで読む。
fn read_frames(mut stream: impl io::Read) -> Vec<u8> {
    let mut data = Vec::new();
    let mut header = [0; 4];
    loop {
        match stream.read_exact(&mut header) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return data,
            Err(error) => panic!("{error}"),
        }
        let start = data.len();
        data.resize(start + u32::from_le_bytes(header) as usize, 0);
        stream.read_exact(&mut data[start..]).unwrap();
    }
}

#[test]
fn 送れなかった分を後で送る() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, peer) = connect_to_std(&dx, &dx_protocol());
    let mut sent = fill(&dx, &net_work);
    let waiting = dx.net_work_send_data_length(&net_work).unwrap();
    dx.net_work_send(&net_work, b"last").unwrap();
    sent.extend(b"last");
    assert_eq!(
        dx.net_work_send_data_length(&net_work).unwrap(),
        waiting + 4
    );
    let reader = std::thread::spawn(move || read_frames(peer));
    // `process_message`を呼ぶだけで、残りが送られる。
    wait_until(|| {
        assert!(dx.process_message().unwrap());
        reader.is_finished() || dx.net_work_send_data_length(&net_work).unwrap() == 0
    });
    drop(net_work);
    assert!(reader.join().unwrap() == sent);
}

#[test]
fn 相手が送信を終えても待っているデータを送る() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, peer) = connect_to_std(&dx, &dx_protocol());
    let sent = fill(&dx, &net_work);
    peer.shutdown(Shutdown::Write).unwrap();
    assert_eq!(wait(|| dx.lost_net_work()), net_work);
    assert_ne!(dx.net_work_send_data_length(&net_work).unwrap(), 0);
    let reader = std::thread::spawn(move || read_frames(peer));
    wait_until(|| dx.net_work_send_data_length(&net_work).unwrap() == 0);
    assert!(reader.join().unwrap() == sent);
}

#[test]
fn 破棄するときに待っているデータを送る() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, peer) = connect_to_std(&dx, &dx_protocol());
    let sent = fill(&dx, &net_work);
    let reader = std::thread::spawn(move || read_frames(peer));
    drop(net_work);
    assert!(reader.join().unwrap() == sent);

    // 終了処理でも同じように送る。
    let (net_work, peer) = connect_to_std(&dx, &dx_protocol());
    let sent = fill(&dx, &net_work);
    let reader = std::thread::spawn(move || read_frames(peer));
    dx.end().unwrap();
    assert!(reader.join().unwrap() == sent);
    drop(net_work);
}

#[test]
fn 届いたデータを読まずに破棄しても送ったデータは届く() {
    let _lock = common::lock();
    let dx = start();
    let (net_work, mut peer) = connect_to_std(&dx, &raw());
    dx.net_work_send(&net_work, b"abc").unwrap();
    peer.write_all(b"unread").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    drop(net_work);
    let mut bytes = Vec::new();
    peer.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"abc");
}

#[test]
fn 相手が読まなければ1秒で諦めて閉じる() {
    let _lock = common::lock();
    // 通信を除いた終了処理の時間。
    let dx = start();
    let start_time = Instant::now();
    dx.end().unwrap();
    let base = start_time.elapsed();

    let dx = start();
    let (first, _first_peer) = connect_to_std(&dx, &dx_protocol());
    let (second, _second_peer) = connect_to_std(&dx, &dx_protocol());
    let (third, _third_peer) = connect_to_std(&dx, &dx_protocol());
    let (fourth, _fourth_peer) = connect_to_std(&dx, &dx_protocol());
    for net_work in [&first, &second, &third, &fourth] {
        fill(&dx, net_work);
    }
    let start = Instant::now();
    drop(first);
    let elapsed = start.elapsed();
    let range = Duration::from_secs(1)..Duration::from_millis(1900);
    assert!(range.contains(&elapsed), "{elapsed:?}");
    // 終了処理は、接続の数によらず1秒までである。
    let start = Instant::now();
    dx.end().unwrap();
    let elapsed = start.elapsed();
    assert!(elapsed >= Duration::from_secs(1), "{elapsed:?}");
    assert!(
        elapsed < base + Duration::from_millis(2900),
        "{elapsed:?}、{base:?}"
    );
    // 終了処理で閉じているので、待たない。
    let start = Instant::now();
    drop((second, third, fourth));
    assert!(start.elapsed() < Duration::from_millis(500));
}

#[test]
fn 終了すると接続を閉じる() {
    let _lock = common::lock();
    let dx = start();
    let port = dx.preparation_listen_net_work(0, &raw()).unwrap();
    let mut peer = std_client(port);
    peer.set_read_timeout(Some(TIME_OUT)).unwrap();
    let mut waiting = std_client(port);
    waiting.set_read_timeout(Some(TIME_OUT)).unwrap();
    let net_work = accept(&dx);
    let udp_port = {
        let unused = net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        unused.local_addr().unwrap().port()
    };
    let socket = dx.make_udp_socket(Some(udp_port)).unwrap();
    assert!(net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, udp_port)).is_err());
    wait_until(|| {
        dx.process_net_message();
        dx.handle_num(HandleType::Network) == 3
    });
    dx.end().unwrap();
    net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, udp_port)).unwrap();
    // ハンドルが残っていても、相手には切断が伝わる。
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    assert_eq!(waiting.read(&mut [0]).unwrap(), 0);
    assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());

    let dx = start();
    let mut buffer = [0; 1];
    let ip = LOCALHOST;
    let errors = [
        dx.net_work_accept_state(&net_work).unwrap_err(),
        dx.net_work_data_length(&net_work).unwrap_err(),
        dx.net_work_send_data_length(&net_work).unwrap_err(),
        dx.net_work_recv(&net_work, &mut buffer).unwrap_err(),
        dx.net_work_recv_to_peek(&net_work, &mut buffer)
            .unwrap_err(),
        dx.net_work_recv_buffer_clear(&net_work).unwrap_err(),
        dx.net_work_send(&net_work, &buffer).unwrap_err(),
        dx.net_work_ip(&net_work).unwrap_err(),
        dx.net_work_send_udp(&socket, ip, Some(1), &buffer)
            .unwrap_err(),
        dx.net_work_recv_udp(&socket, &mut buffer).unwrap_err(),
        dx.net_work_recv_udp_to_peek(&socket, &mut buffer)
            .unwrap_err(),
        dx.check_net_work_recv_udp(&socket).unwrap_err(),
    ];
    for error in errors {
        assert_eq!(error, Error::HandleOwnerMismatch);
    }
}

#[test]
fn process_messageで受け付けと受信が進む() {
    let _lock = common::lock();
    for builder in [common::builder(), common::builder().not_win(true)] {
        let dx = builder.init().unwrap();
        let port = dx.preparation_listen_net_work(0, &raw()).unwrap();
        let _peer = std_client(port);
        wait_until(|| {
            assert!(dx.process_message().unwrap());
            dx.handle_num(HandleType::Network) == 1
        });
    }
}

#[test]
fn 非アクティブで待っている間も通信する() {
    let _lock = common::lock();
    let dx = common::builder().always_run_flag(false).init().unwrap();
    dx.process_message().unwrap();
    let (net_work, peer) = connect_to_std(&dx, &dx_protocol());
    let sent = fill(&dx, &net_work);
    // 非アクティブになると、`process_message`は、アクティブに戻るまで返らない。
    // 相手がすべて読み終えてから、アクティブに戻す。
    let activate = common::poster(&dx, WM_ACTIVATE, 1);
    let expected = sent.len();
    let reader = std::thread::spawn(move || {
        let mut peer = peer;
        let mut data = Vec::new();
        let mut result = Ok(());
        while data.len() < expected && result.is_ok() {
            let mut header = [0; 4];
            result = peer.read_exact(&mut header).and_then(|()| {
                let start = data.len();
                data.resize(start + u32::from_le_bytes(header) as usize, 0);
                peer.read_exact(&mut data[start..])
            });
        }
        activate();
        result.map(|()| data)
    });
    common::post(&dx, WM_ACTIVATE, 0);
    assert!(dx.process_message().unwrap());
    assert!(reader.join().unwrap().unwrap() == sent);
}

/// ログを出力する`Dx`を作る。
fn start_with_log(log: &TempDir) -> Dx {
    common::builder()
        .out_application_log_valid_flag(true)
        .application_log_save_directory(&log.0)
        .init()
        .unwrap()
}

/// 通信のハンドルの情報をログに出し、ログの全体を返す。送受信は進めない。
fn dump(dx: &Dx, log: &TempDir) -> String {
    dx.dump_handle_info(HandleType::Network).unwrap();
    let text = std::fs::read(log.0.join("Log.txt")).unwrap();
    String::from_utf8_lossy(&text).into_owned()
}

#[test]
fn 接続を待つ間もほかの接続の送信を進める() {
    let _lock = common::lock();
    let log = TempDir::new();
    let dx = start_with_log(&log);
    let (net_work, peer) = connect_to_std(&dx, &dx_protocol());
    let sent = fill(&dx, &net_work);
    assert!(!dump(&dx, &log).contains("未送信 0バイト"));
    let reader = std::thread::spawn(move || read_frames(peer));
    let options = NetWorkOptions {
        connect_time_out: Duration::from_millis(1500),
        ..Default::default()
    };
    // Windowsは、断られた接続を約2秒間試し続ける。
    let result = dx.connect_net_work(LOCALHOST, closed_port(), &options);
    assert_eq!(network_error(result), NetworkError::ConnectTimeOut);
    let text = dump(&dx, &log);
    assert!(text.contains("未送信 0バイト"), "{text}");
    drop(net_work);
    assert!(reader.join().unwrap() == sent);
}

#[test]
fn ハンドルの情報に状態を出す() {
    let _lock = common::lock();
    let log = TempDir::new();
    let dx = start_with_log(&log);
    let (net_work, mut peer) = connect_to_std(&dx, &raw());
    let sender = dx.make_udp_socket(None).unwrap();
    let _receiver = dx.make_udp_socket_ipv6(Some(0)).unwrap();
    peer.write_all(b"abc").unwrap();
    wait_length(&dx, &net_work, 3);
    let text = dump(&dx, &log);
    let port = peer.local_addr().unwrap().port();
    for expected in [
        &*format!("TCP、相手 127.0.0.1:{port}、接続済み、未読 3バイト、未送信 0バイト"),
        "UDP、IPv4、送信専用",
        "UDP、IPv6、ポート ",
        "Networkの合計: 3",
    ] {
        assert!(text.contains(expected), "{expected}がありません: {text}");
    }
    drop(peer);
    wait(|| dx.lost_net_work());
    assert!(dump(&dx, &log).contains("、切断、未読 3バイト"));
    // 受け付けた接続でも、相手のアドレスを出す。
    let port = dx.preparation_listen_net_work(0, &raw()).unwrap();
    let peer = std_client(port);
    let _server = accept(&dx);
    let expected = format!("相手 {}、接続済み", peer.local_addr().unwrap());
    let text = dump(&dx, &log);
    assert!(text.contains(&expected), "{expected}がありません: {text}");
    assert_eq!(format!("{net_work:?}"), "NetWork { .. }");
    assert_eq!(format!("{sender:?}"), "UdpSocket { .. }");
}

#[test]
fn udpで送受信する() {
    let _lock = common::lock();
    let dx = start();
    for is_ipv6 in [false, true] {
        let ip: IpData = if is_ipv6 {
            Ipv6Addr::LOCALHOST.into()
        } else {
            LOCALHOST.into()
        };
        let make = |port| {
            if is_ipv6 {
                dx.make_udp_socket_ipv6(port).unwrap()
            } else {
                dx.make_udp_socket(port).unwrap()
            }
        };
        let peer = match ip {
            IpData::V4(_) => net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap(),
            IpData::V6(_) => net::UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).unwrap(),
        };
        peer.set_read_timeout(Some(TIME_OUT)).unwrap();
        let peer_port = peer.local_addr().unwrap().port();

        let socket = make(Some(0));
        assert!(!dx.check_net_work_recv_udp(&socket).unwrap());
        let mut buffer = [0; 100];
        assert_eq!(dx.net_work_recv_udp(&socket, &mut buffer).unwrap(), None);
        dx.net_work_send_udp(&socket, ip, Some(peer_port), b"abc")
            .unwrap();
        let (length, address) = peer.recv_from(&mut buffer).unwrap();
        assert_eq!(&buffer[..length], b"abc");
        assert_eq!(IpData::from(address), ip);

        // 1回の送信が、1つのデータになる。
        peer.send_to(b"first", address).unwrap();
        peer.send_to(b"", address).unwrap();
        peer.send_to(&[7; 50], address).unwrap();
        let received = |length| UdpReceived {
            length,
            ip,
            port: peer_port,
        };
        wait_until(|| dx.check_net_work_recv_udp(&socket).unwrap());
        let mut buffer = [0; 60];
        for _ in 0..2 {
            assert_eq!(
                dx.net_work_recv_udp_to_peek(&socket, &mut buffer).unwrap(),
                Some(received(5))
            );
            assert_eq!(&buffer[..6], b"first\0");
        }
        let mut buffer = [0; 60];
        assert_eq!(
            dx.net_work_recv_udp(&socket, &mut buffer).unwrap(),
            Some(received(5))
        );
        assert_eq!(&buffer[..6], b"first\0");
        wait_until(|| dx.check_net_work_recv_udp(&socket).unwrap());
        assert_eq!(
            dx.net_work_recv_udp(&socket, &mut []).unwrap(),
            Some(received(0))
        );
        // 調べるときの内部のバッファーより長いデータも、届いていると分かる。
        wait_until(|| dx.check_net_work_recv_udp(&socket).unwrap());
        // 取り除かずに読むときは、バッファーが足りなくてもデータを失わない。
        for _ in 0..2 {
            assert_eq!(
                network_error(dx.net_work_recv_udp_to_peek(&socket, &mut buffer[..49])),
                NetworkError::BufferTooSmall
            );
        }
        assert_eq!(
            dx.net_work_recv_udp(&socket, &mut buffer[..50]).unwrap(),
            Some(received(50))
        );
        assert_eq!(buffer[..50], [7; 50]);
        assert!(!dx.check_net_work_recv_udp(&socket).unwrap());

        // 受信するときにバッファーが足りないと、そのデータだけを失い、次のデータは受信できる。
        peer.send_to(&[8; 50], address).unwrap();
        peer.send_to(b"next", address).unwrap();
        wait_until(|| dx.check_net_work_recv_udp(&socket).unwrap());
        assert_eq!(
            network_error(dx.net_work_recv_udp(&socket, &mut buffer[..49])),
            NetworkError::BufferTooSmall
        );
        let next = wait(|| dx.net_work_recv_udp(&socket, &mut buffer).unwrap());
        assert_eq!(next, received(4));
        assert_eq!(&buffer[..4], b"next");

        // 破棄すると、同じポートをもう一度使える。
        let clone = socket.clone();
        assert_eq!(clone, socket);
        drop(socket);
        assert!(!dx.check_net_work_recv_udp(&clone).unwrap());
        drop(clone);
        make(Some(address.port()));
    }
}

#[test]
fn udpの送信先のポートを省略する() {
    let _lock = common::lock();
    let dx = start();
    // 省略すると、受信に使うポートと同じ番号に送る。自分自身に届く。
    let socket = dx.make_udp_socket(Some(0)).unwrap();
    dx.net_work_send_udp(&socket, LOCALHOST, None, b"self")
        .unwrap();
    let mut buffer = [0; 10];
    let received = wait(|| dx.net_work_recv_udp(&socket, &mut buffer).unwrap());
    assert_eq!(&buffer[..received.length], b"self");

    let sender = dx.make_udp_socket(None).unwrap();
    assert_ne!(sender, socket);
    assert_eq!(
        network_error(dx.net_work_send_udp(&sender, LOCALHOST, None, b"x")),
        NetworkError::NoSendPort
    );
    dx.net_work_send_udp(&sender, LOCALHOST, Some(received.port), b"from sender")
        .unwrap();
    wait_until(|| dx.check_net_work_recv_udp(&socket).unwrap());
    assert_eq!(dx.handle_num(HandleType::Network), 2);
}

#[test]
fn udpで送れないデータと相手を拒む() {
    let _lock = common::lock();
    let dx = start();
    let v4 = dx.make_udp_socket(Some(0)).unwrap();
    let v6 = dx.make_udp_socket_ipv6(Some(0)).unwrap();
    for result in [
        dx.net_work_send_udp(&v4, Ipv6Addr::LOCALHOST, Some(1), b"x"),
        dx.net_work_send_udp(&v6, LOCALHOST, Some(1), b"x"),
    ] {
        assert_eq!(network_error(result), NetworkError::AddressFamilyMismatch);
    }
    // 65507 = 65535 - 20(IPv4のヘッダー) - 8(UDPのヘッダー)
    let data = vec![3; 65508];
    assert_eq!(
        network_error(dx.net_work_send_udp(&v4, LOCALHOST, None, &data)),
        NetworkError::DataTooLarge
    );
    assert!(!dx.check_net_work_recv_udp(&v4).unwrap());
    dx.net_work_send_udp(&v4, LOCALHOST, None, &data[..65507])
        .unwrap();
    let mut buffer = vec![0; 65535];
    let received = wait(|| dx.net_work_recv_udp(&v4, &mut buffer).unwrap());
    assert_eq!(received.length, 65507);
    assert!(buffer[..65507] == data[..65507]);

    let other = net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
    let port = other.local_addr().unwrap().port();
    let NetworkError::Os(error) = network_error(dx.make_udp_socket(Some(port))) else {
        panic!("OSのエラーではありません");
    };
    assert_eq!(win_sock_code(&error), WSAEADDRINUSE);
}

#[test]
fn udpの不達の通知を受信の失敗にしない() {
    let _lock = common::lock();
    let dx = start();
    let sockets = [(); 3].map(|()| dx.make_udp_socket(Some(0)).unwrap());
    // `sockets`と同じ番号にならないように、後で決める。
    let closed = {
        let closed = net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        closed.local_addr().unwrap().port()
    };
    // Windowsは、設定を変えなければ、送ったデータの不達を、次の受信のWSAECONNRESETで知らせる。
    let send_to_closed = |socket: &UdpSocket| {
        for _ in 0..3 {
            dx.net_work_send_udp(socket, LOCALHOST, Some(closed), b"x")
                .unwrap();
        }
    };
    let mut buffer = [0; 10];
    // どの関数も、不達の後に1回呼ぶだけで、届いたデータを見つける。
    for (function, socket) in sockets.iter().enumerate() {
        send_to_closed(socket);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!dx.check_net_work_recv_udp(socket).unwrap());
        send_to_closed(socket);
        dx.net_work_send_udp(socket, LOCALHOST, None, b"abc")
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let received = match function {
            0 => {
                assert!(dx.check_net_work_recv_udp(socket).unwrap());
                continue;
            }
            1 => dx.net_work_recv_udp_to_peek(socket, &mut buffer),
            _ => dx.net_work_recv_udp(socket, &mut buffer),
        };
        let length = received.unwrap().unwrap().length;
        assert_eq!(&buffer[..length], b"abc");
    }
}

#[test]
fn udpのブロードキャストを許可する() {
    let _lock = common::lock();
    let dx = start();
    let socket = dx.make_udp_socket(Some(0)).unwrap();
    // 許可していなければ、WSAEACCES(10013)で失敗する。環境によっては経路がないため、ほかの失敗は認める。
    let result = dx.net_work_send_udp(&socket, Ipv4Addr::BROADCAST, None, b"abc");
    if let Err(Error::Network(NetworkError::Os(error))) = &result {
        assert_ne!(win_sock_code(error), 10013);
    } else {
        result.unwrap();
    }
}

#[test]
fn ホスト名からアドレスを取得する() {
    assert_eq!(host_ip_by_name("127.0.0.1").unwrap(), [Ipv4Addr::LOCALHOST]);
    assert!(
        host_ip_by_name("localhost")
            .unwrap()
            .contains(&Ipv4Addr::LOCALHOST)
    );
    assert_eq!(
        host_ip_by_name_ipv6("::1").unwrap(),
        [Ipv6Data::from(Ipv6Addr::LOCALHOST)]
    );
    // 種類が違うアドレスだけがある。
    assert_eq!(
        network_error(host_ip_by_name("::1")),
        NetworkError::AddressNotFound
    );
    assert_eq!(
        network_error(host_ip_by_name_ipv6("127.0.0.1")),
        NetworkError::AddressNotFound
    );
    // リンクローカルアドレスのスコープIDを保つ。
    let data = host_ip_by_name_ipv6("fe80::1%1").unwrap();
    assert_eq!(data[0].address, Ipv6Addr::new(0xFE80, 0, 0, 0, 0, 0, 0, 1));
    assert_eq!(data[0].scope_id, 1);
    // ヌル文字の前だけを使わない。
    for name in ["127.0.0.1\0b", "::1\0b"] {
        for error in [
            network_error(host_ip_by_name(name)),
            network_error(host_ip_by_name_ipv6(name)),
        ] {
            assert!(matches!(error, NetworkError::HostNotFound(_)), "{error:?}");
        }
    }
    // `.invalid`は、存在しないことがRFC 2606で決められている。
    for name in ["dxrust.invalid", "日本語.invalid"] {
        assert!(matches!(
            network_error(host_ip_by_name(name)),
            NetworkError::HostNotFound(_)
        ));
        assert!(matches!(
            network_error(host_ip_by_name_ipv6(name)),
            NetworkError::HostNotFound(_)
        ));
    }
}

#[test]
fn 自分のアドレスを取得する() {
    // 得たアドレスは、このPCのものなので、どれも割り当てられる。
    let v4 = my_ip_address().unwrap();
    assert_eq!(host_ip_by_name("").unwrap(), v4);
    for ip in &v4 {
        net::UdpSocket::bind((*ip, 0)).unwrap();
    }
    for ip in my_ip_address_ipv6().unwrap() {
        let address = net::SocketAddrV6::new(ip.address, 0, 0, ip.scope_id);
        net::UdpSocket::bind(address).unwrap();
    }
    // 外に出るときに使うアドレスを含む。経路がなければ、確かめられない。
    let socket = net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
    if socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).is_ok() {
        let SocketAddr::V4(address) = socket.local_addr().unwrap() else {
            unreachable!();
        };
        assert!(v4.contains(address.ip()), "{address}が{v4:?}にありません");
    }
}
