//! UDPの通信。

use std::{
    cell::RefCell,
    fmt,
    io,
    net::{self, Ipv4Addr, Ipv6Addr, SocketAddr},
};

use windows::Win32::Networking::WinSock::{WSAECONNRESET, WSAEMSGSIZE, WSAENETRESET};

use super::IpData;
use crate::{
    Dx,
    Error,
    NetworkError,
    OsError,
    handle::{Handle, HandleType, Resource},
};

/// 1回の送信や受信で、前に送ったデータの不達の通知を読み飛ばす回数。
const MAX_SKIPS: u32 = 1000;

/// UDPで通信するソケットです。
///
/// [`Dx::make_udp_socket`]などで作ります。複製(`clone`)した値は、同じソケットを指します。
/// 最後の値を破棄すると、ソケットを閉じます。`DeleteUDPSocket`に当たる関数はありません。
#[derive(Clone)]
#[doc(alias = "DeleteUDPSocket")]
pub struct UdpSocket(Handle<UdpResource>);

impl fmt::Debug for UdpSocket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UdpSocket").finish_non_exhaustive()
    }
}

impl PartialEq for UdpSocket {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_resource(&other.0)
    }
}

impl Eq for UdpSocket {}

/// UDPで受信したデータの情報です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UdpReceived {
    /// 受信したデータの長さ。
    pub length: usize,
    /// 送信元のIPアドレス。
    pub ip: IpData,
    /// 送信元のポート番号。
    pub port: u16,
}

/// UDPのソケットの資源。
pub(super) struct UdpResource {
    /// `Dx`が終了すると`None`になる。
    socket: RefCell<Option<net::UdpSocket>>,
    is_ipv6: bool,
    /// 受信に使うポート番号。送信専用なら`None`。
    recv_port: Option<u16>,
}

impl Resource for UdpResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::Network);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let version = if self.is_ipv6 { "IPv6" } else { "IPv4" };
        write!(f, "UDP、{version}")?;
        match self.recv_port {
            Some(port) => write!(f, "、ポート {port}"),
            None => write!(f, "、送信専用"),
        }
    }
}

impl UdpResource {
    fn new(is_ipv6: bool, recv_port: Option<u16>) -> io::Result<Self> {
        let port = recv_port.unwrap_or(0);
        let address = if is_ipv6 {
            SocketAddr::from((Ipv6Addr::UNSPECIFIED, port))
        } else {
            SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))
        };
        let socket = net::UdpSocket::bind(address)?;
        socket.set_nonblocking(true)?;
        if !is_ipv6 {
            socket.set_broadcast(true)?;
        }
        let port = socket.local_addr()?.port();
        Ok(Self {
            socket: RefCell::new(Some(socket)),
            is_ipv6,
            recv_port: recv_port.map(|_| port),
        })
    }

    pub(super) fn close(&self) {
        self.socket.take();
    }

    fn with_socket<T>(&self, f: impl FnOnce(&net::UdpSocket) -> io::Result<T>) -> io::Result<T> {
        match &*self.socket.borrow() {
            Some(socket) => f(socket),
            None => Err(io::ErrorKind::NotConnected.into()),
        }
    }

    fn send(&self, ip: IpData, port: Option<u16>, data: &[u8]) -> Result<(), NetworkError> {
        if matches!(ip, IpData::V6(_)) != self.is_ipv6 {
            return Err(NetworkError::AddressFamilyMismatch);
        }
        let port = port.or(self.recv_port).ok_or(NetworkError::NoSendPort)?;
        let address = ip.with_port(port);
        let mut skips = 0;
        loop {
            let error = match self.with_socket(|socket| socket.send_to(data, address)) {
                Ok(_) => return Ok(()),
                Err(error) => error,
            };
            if error.kind() == io::ErrorKind::WouldBlock {
                return Err(NetworkError::NotReady);
            }
            if is(&error, WSAEMSGSIZE.0) {
                return Err(NetworkError::DataTooLarge);
            }
            // 前に送ったデータの不達の通知なら、送り直す。
            if !is_unreachable(&error) || skips == MAX_SKIPS {
                return Err(OsError::from_io("sendto", &error).into());
            }
            skips += 1;
        }
    }

    /// 次に受信するデータを、取り除かずに読む。
    fn peek(&self, buffer: &mut [u8]) -> Result<Option<UdpReceived>, NetworkError> {
        self.read(|socket| socket.peek_from(buffer))
    }

    fn recv(&self, buffer: &mut [u8]) -> Result<Option<UdpReceived>, NetworkError> {
        self.read(|socket| socket.recv_from(buffer))
    }

    fn read(
        &self,
        mut read: impl FnMut(&net::UdpSocket) -> io::Result<(usize, SocketAddr)>,
    ) -> Result<Option<UdpReceived>, NetworkError> {
        for _ in 0..MAX_SKIPS {
            let error = match self.with_socket(&mut read) {
                Ok((length, address)) => {
                    return Ok(Some(UdpReceived {
                        length,
                        ip: address.into(),
                        port: address.port(),
                    }));
                }
                Err(error) => error,
            };
            if error.kind() == io::ErrorKind::WouldBlock {
                return Ok(None);
            }
            if is(&error, WSAEMSGSIZE.0) {
                return Err(NetworkError::BufferTooSmall);
            }
            // 前に送ったデータが届かなかったという通知である。どのデータかは分からず、受信とは
            // 関係がないため、読み飛ばす。通知は、一度読むと取り除かれる。
            if !is_unreachable(&error) {
                return Err(OsError::from_io("recvfrom", &error).into());
            }
        }
        Ok(None)
    }
}

fn is(error: &io::Error, code: i32) -> bool {
    error.raw_os_error() == Some(code)
}

/// 前に送ったデータが届かなかったという通知か。
fn is_unreachable(error: &io::Error) -> bool {
    is(error, WSAECONNRESET.0) || is(error, WSAENETRESET.0)
}

/// UDPの通信の関数です。
///
/// UDPでは、送ったデータが届かないこと、順序が入れ替わること、重複することがあります。
impl Dx {
    /// IPv4のUDPで通信するソケットを作ります。`MakeUDPSocket`に当たります。
    ///
    /// `recv_port`は、受信に使うポート番号です。0にすると、空いている番号をOSが選びます。
    /// `None`にすると送信専用とし、OSが選んだ番号から送ります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let socket = dx.make_udp_socket(Some(10001))?;
    /// dx.net_work_send_udp(&socket, [192, 168, 0, 2], None, b"hello")?;
    ///
    /// let mut buffer = vec![0; 65535];
    /// while let Some(received) = dx.net_work_recv_udp(&socket, &mut buffer)? {
    ///     println!("{}から{:?}", received.ip, &buffer[..received.length]);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// ポートが使われているときなど、ソケットを作れないときは[`NetworkError::Os`]を返します。
    #[doc(alias = "MakeUDPSocket")]
    pub fn make_udp_socket(&self, recv_port: Option<u16>) -> Result<UdpSocket, Error> {
        self.make_udp_socket_base(false, recv_port)
    }

    /// IPv6のUDPで通信するソケットを作ります。`MakeUDPSocket_IPv6`に当たります。
    ///
    /// アドレスの種類を除き、[`Dx::make_udp_socket`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::make_udp_socket`]と同じです。
    #[doc(alias = "MakeUDPSocket_IPv6")]
    pub fn make_udp_socket_ipv6(&self, recv_port: Option<u16>) -> Result<UdpSocket, Error> {
        self.make_udp_socket_base(true, recv_port)
    }

    fn make_udp_socket_base(
        &self,
        is_ipv6: bool,
        recv_port: Option<u16>,
    ) -> Result<UdpSocket, Error> {
        let inner = self.enter();
        let resource = UdpResource::new(is_ipv6, recv_port)
            .map_err(|error| NetworkError::Os(OsError::from_io("bind", &error)))?;
        let handle = Handle::new(inner, resource);
        super::live(&inner.network.udp_sockets);
        inner
            .network
            .udp_sockets
            .borrow_mut()
            .push(handle.downgrade());
        Ok(UdpSocket(handle))
    }

    /// UDPでデータを送ります。`NetWorkSendUDP`と`NetWorkSendUDP_IPv6`に当たります。
    ///
    /// `port`が`None`なら、[`Dx::make_udp_socket`]に渡した`recv_port`と同じ番号に送ります。
    /// データの長さは、IPv4では65507バイトまでです。
    ///
    /// `255.255.255.255`や`192.168.0.255`のようなブロードキャストアドレスにも送れます。
    ///
    /// 成功しても、相手に届いたとは限りません。
    ///
    /// # Errors
    ///
    /// - 別の[`Dx`]で作ったソケットを渡したときは[`Error::HandleOwnerMismatch`]。
    /// - ソケットと`ip`の一方がIPv4で、もう一方がIPv6のときは[`NetworkError::AddressFamilyMismatch`]。
    /// - 送信専用のソケットで、`port`が`None`のときは[`NetworkError::NoSendPort`]。
    /// - データが長すぎるときは[`NetworkError::DataTooLarge`]。
    /// - OSの送信の準備ができていないときは[`NetworkError::NotReady`]。後でもう一度呼ぶと送れます。
    /// - ほかの理由で送れないときは[`NetworkError::Os`]。
    #[doc(alias = "NetWorkSendUDP")]
    #[doc(alias = "NetWorkSendUDP_IPv6")]
    pub fn net_work_send_udp(
        &self,
        socket: &UdpSocket,
        ip: impl Into<IpData>,
        port: Option<u16>,
        data: &[u8],
    ) -> Result<(), Error> {
        Ok(socket.0.get(self.enter())?.send(ip.into(), port, data)?)
    }

    /// UDPで届いたデータを1つ受信します。`NetWorkRecvUDP`と`NetWorkRecvUDP_IPv6`に当たります。
    ///
    /// データは`buffer`の先頭に入ります。届いていなければ`None`を返します。
    /// 送った側の1回の送信が、1つのデータになります。
    ///
    /// # Errors
    ///
    /// - 別の[`Dx`]で作ったソケットを渡したときは[`Error::HandleOwnerMismatch`]。
    /// - データが`buffer`より長いときは[`NetworkError::BufferTooSmall`]。そのデータは失われ、次に呼ぶと、
    ///   その次のデータを受信します。65535バイトあれば、必ず足ります。
    /// - ほかの理由で受信できないときは[`NetworkError::Os`]。
    ///
    /// `Error`のとき、`buffer`の内容は不定です。
    #[doc(alias = "NetWorkRecvUDP")]
    #[doc(alias = "NetWorkRecvUDP_IPv6")]
    pub fn net_work_recv_udp(
        &self,
        socket: &UdpSocket,
        buffer: &mut [u8],
    ) -> Result<Option<UdpReceived>, Error> {
        Ok(socket.0.get(self.enter())?.recv(buffer)?)
    }

    /// UDPで届いたデータを、取り除かずに読みます。`NetWorkRecvUDP`の`Peek`を`TRUE`にしたときに当たります。
    ///
    /// 次に[`Dx::net_work_recv_udp`]を呼ぶと、同じデータを受信します。
    ///
    /// # Errors
    ///
    /// [`Dx::net_work_recv_udp`]と同じです。ただし、[`NetworkError::BufferTooSmall`]を返しても、データは失われません。
    pub fn net_work_recv_udp_to_peek(
        &self,
        socket: &UdpSocket,
        buffer: &mut [u8],
    ) -> Result<Option<UdpReceived>, Error> {
        Ok(socket.0.get(self.enter())?.peek(buffer)?)
    }

    /// UDPのデータが届いているかを返します。`CheckNetWorkRecvUDP`に当たります。
    ///
    /// # Errors
    ///
    /// - 別の[`Dx`]で作ったソケットを渡したときは[`Error::HandleOwnerMismatch`]。
    /// - 調べられないときは[`NetworkError::Os`]。
    #[doc(alias = "CheckNetWorkRecvUDP")]
    pub fn check_net_work_recv_udp(&self, socket: &UdpSocket) -> Result<bool, Error> {
        match socket.0.get(self.enter())?.peek(&mut [0; 16]) {
            Ok(received) => Ok(received.is_some()),
            Err(NetworkError::BufferTooSmall) => Ok(true),
            Err(error) => Err(error.into()),
        }
    }
}
