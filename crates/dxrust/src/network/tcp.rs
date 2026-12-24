//! TCPの通信。

use std::{
    cell::{Cell, RefCell},
    fmt,
    io::{self, Read as _, Write as _},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream},
    time::{Duration, Instant},
};

use windows::Win32::Networking::WinSock::WSAENOBUFS;

use super::{
    CLOSE_TIME_OUT,
    IpData,
    POLL_INTERVAL,
    buffer::{RecvBuffer, SendBuffer},
    socket,
};
use crate::{
    Dx,
    Error,
    NetworkError,
    OsError,
    app::Inner,
    handle::{Handle, HandleType, Resource},
};

/// 1回に受け付ける接続の数の上限。接続が続いても、戻れるようにする。
const MAX_ACCEPTS: u32 = 1000;
/// 1つの接続で、1回に受信する長さの目安。データが届き続けても、戻れるようにする。
const MAX_RECV_SIZE: usize = 16 << 20;

/// TCPの接続の設定です。DxLibの`SetUseDXNetWorkProtocol`などの、大域的な設定に当たります。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use std::time::Duration;
///
/// use dxrust::NetWorkOptions;
///
/// // DxLibやdxrustを使わないサーバーに、最大10秒待って接続する。
/// let options = NetWorkOptions {
///     use_dx_protocol: false,
///     connect_time_out: Duration::from_secs(10),
/// };
/// let net_work = dx.connect_net_work([192, 168, 0, 2], 8080, &options)?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NetWorkOptions {
    /// `true`なら、DxLib独自の通信形式を使います。既定値は`true`です。`SetUseDXNetWorkProtocol`に当たります。
    ///
    /// 独自の形式では、データの前に、その長さを付けて送ります。受信する側は、送った側が1回に送ったデータが
    /// すべて届くまで、読める長さに加えません。DxLibとも通信できます。通信する両方で、設定を同じにします。
    ///
    /// DxLibやdxrustを使わない相手と通信するときは、`false`にします。渡したデータだけを送り、
    /// 届いた分からすぐに読めます。
    ///
    /// 独自の形式では、1つのデータは2147483647バイトまでです。すべて届くまで、届いた分がメモリに残り、
    /// その間は読める長さが増えません。信頼できない相手と通信するときは、注意してください。
    #[doc(alias = "SetUseDXNetWorkProtocol")]
    #[doc(alias = "GetUseDXNetWorkProtocol")]
    #[doc(alias = "SetUseDXProtocol")]
    #[doc(alias = "GetUseDXProtocol")]
    pub use_dx_protocol: bool,
    /// [`Dx::connect_net_work`]が、接続の完了を待つ時間の上限。既定値は2秒です。`SetConnectTimeOutWait`に当たります。
    ///
    /// ほかの関数では使いません。
    #[doc(alias = "SetConnectTimeOutWait")]
    pub connect_time_out: Duration,
}

impl Default for NetWorkOptions {
    fn default() -> Self {
        Self {
            use_dx_protocol: true,
            connect_time_out: Duration::from_secs(2),
        }
    }
}

/// TCPの接続の状態です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetWorkState {
    /// [`Dx::connect_net_work_async`]で始めた接続が、まだ完了していません。
    Connecting,
    /// 接続しています。
    Connected,
    /// 接続が切れました。届いていたデータは、まだ読めます。
    Lost,
}

/// TCPの接続です。DxLibのネットワークハンドルに当たります。
///
/// [`Dx::connect_net_work`]か[`Dx::new_accept_net_work`]で得ます。
/// 複製(`clone`)した値は、同じ接続を指し、`==`で等しくなります。
///
/// 最後の値を破棄すると、接続を閉じます。`CloseNetWork`に当たる関数はありません。
/// 未送信のデータがあれば、最大1秒の間、送り終えるのを待ちます。複数の接続を破棄すると、接続ごとに待ちます。
/// 必ず送り終えたいときは、
/// [`Dx::net_work_send_data_length`]が0になってから破棄してください。
#[derive(Clone)]
#[doc(alias = "CloseNetWork")]
pub struct NetWork(Handle<NetWorkResource>);

impl fmt::Debug for NetWork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NetWork").finish_non_exhaustive()
    }
}

impl PartialEq for NetWork {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_resource(&other.0)
    }
}

impl Eq for NetWork {}

/// TCPの接続の資源。
pub(super) struct NetWorkResource {
    peer: SocketAddr,
    pub(super) connection: RefCell<Connection>,
    /// 切断を、利用者がまだ確認していないか。
    is_lost_unknown: Cell<bool>,
}

impl NetWorkResource {
    fn new(peer: SocketAddr, connection: Connection) -> Self {
        Self {
            peer,
            connection: RefCell::new(connection),
            is_lost_unknown: Cell::new(true),
        }
    }
}

impl Resource for NetWorkResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::Network);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let connection = self.connection.borrow();
        let state = match &connection.phase {
            Phase::Connecting => "接続中",
            Phase::Connected => "接続済み",
            Phase::Closed(_) => "切断",
        };
        write!(
            f,
            "TCP、相手 {}、{state}、未読 {}バイト、未送信 {}バイト",
            self.peer,
            connection.recv.len(),
            connection.send.len(),
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Phase {
    Connecting,
    Connected,
    /// 値は、これ以上通信できない原因。
    Closed(NetworkError),
}

pub(super) struct Connection {
    /// 使わなくなると`None`になる。
    stream: Option<TcpStream>,
    phase: Phase,
    recv: RecvBuffer,
    send: SendBuffer,
}

impl Connection {
    /// `stream`は、待たない設定でなければならない。
    fn new(stream: TcpStream, phase: Phase, use_dx_protocol: bool) -> Self {
        Self {
            stream: Some(stream),
            phase,
            recv: RecvBuffer::new(use_dx_protocol),
            send: SendBuffer::new(use_dx_protocol),
        }
    }

    /// 待たずにできるだけ送受信し、状態を更新する。
    pub(super) fn pump(&mut self) {
        let Some(stream) = &self.stream else {
            return;
        };
        if self.phase == Phase::Connecting {
            match socket::is_connected(stream) {
                Ok(true) => self.phase = Phase::Connected,
                Ok(false) => return,
                Err(error) => return self.fail(NetworkError::Connect(error)),
            }
        }
        let sent = write_all(stream, &mut self.send);
        if self.phase == Phase::Connected {
            // 送信に失敗しても、届いているデータは受信する。
            if let Err(error) = read_all(stream, &mut self.recv) {
                self.phase = Phase::Closed(error);
            }
        }
        match (&self.phase, sent) {
            (Phase::Connected, Err(error)) => {
                self.fail(NetworkError::Disconnected {
                    source: Some(error),
                });
            }
            // 相手が送信を終えただけなら、待っているデータはまだ届けられる。
            (Phase::Closed(NetworkError::Disconnected { source: None }), Ok(()))
                if self.send.len() > 0 => {}
            (Phase::Closed(_), _) => self.stream = None,
            _ => {}
        }
    }

    fn fail(&mut self, error: NetworkError) {
        self.phase = Phase::Closed(error);
        self.stream = None;
    }

    /// 送れる見込みがある、未送信のデータがあるか。
    pub(super) fn is_sending(&self) -> bool {
        self.stream.is_some() && self.phase != Phase::Connecting && self.send.len() > 0
    }

    /// ソケットを閉じる。
    pub(super) fn close(&mut self) {
        if self.stream.is_some() {
            self.fail(NetworkError::Disconnected { source: None });
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // 届いたデータを残して閉じると、送ったデータが相手に届く前に接続がリセットされることがある。
        // そのため、未送信のデータがなくても、一度は受信する。
        self.pump();
        let start = Instant::now();
        while self.is_sending() && start.elapsed() < CLOSE_TIME_OUT {
            std::thread::sleep(POLL_INTERVAL);
            self.pump();
        }
    }
}

/// 待たずに送れるだけ送る。
fn write_all(mut stream: &TcpStream, buffer: &mut SendBuffer) -> Result<(), OsError> {
    while buffer.len() > 0 {
        match stream.write_vectored(&buffer.next_slices()) {
            Ok(0) => break,
            Ok(count) => buffer.advance(count),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            // OSのメモリが一時的に足りない。後で送り直す。
            Err(error) if error.raw_os_error() == Some(WSAENOBUFS.0) => break,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(OsError::from_io("send", &error)),
        }
    }
    Ok(())
}

/// 届いているデータを受信する。接続が切れていれば、その原因を`Error`として返す。
fn read_all(mut stream: &TcpStream, buffer: &mut RecvBuffer) -> Result<(), NetworkError> {
    let mut bytes = [0; 16 << 10];
    let mut total = 0;
    while total < MAX_RECV_SIZE {
        match stream.read(&mut bytes) {
            Ok(0) => return Err(NetworkError::Disconnected { source: None }),
            Ok(count) => {
                buffer.feed(&bytes[..count])?;
                total += count;
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                return Err(NetworkError::Disconnected {
                    source: Some(OsError::from_io("recv", &error)),
                });
            }
        }
    }
    Ok(())
}

/// 接続の受け付け。
pub(super) struct Listener {
    socket: TcpListener,
    use_dx_protocol: bool,
    /// まだ利用者に伝えていない失敗。
    error: Option<OsError>,
}

impl Listener {
    fn new(address: SocketAddr, use_dx_protocol: bool) -> io::Result<(Self, u16)> {
        let socket = TcpListener::bind(address)?;
        socket.set_nonblocking(true)?;
        let port = socket.local_addr()?.port();
        let listener = Self {
            socket,
            use_dx_protocol,
            error: None,
        };
        Ok((listener, port))
    }

    /// 次の接続を受け付ける。なければ`None`。
    fn accept(&self) -> io::Result<Option<NetWorkResource>> {
        let (stream, peer) = match self.socket.accept() {
            Ok(accepted) => accepted,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(error) => return Err(error),
        };
        stream.set_nonblocking(true)?;
        let connection = Connection::new(stream, Phase::Connected, self.use_dx_protocol);
        Ok(Some(NetWorkResource::new(peer, connection)))
    }
}

/// 受け付ける前に、相手が接続を取りやめたか。
fn is_canceled(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::Interrupted
            // 相手のアドレスをもう得られないときに、標準ライブラリが返す。
            | io::ErrorKind::InvalidInput
    )
}

impl Inner {
    /// 届いている接続をすべて受け付ける。
    pub(super) fn accept_net_work(&self) {
        let mut listener = self.network.listener.borrow_mut();
        let Some(listener) = &mut *listener else {
            return;
        };
        for _ in 0..MAX_ACCEPTS {
            match listener.accept() {
                Ok(Some(resource)) => {
                    let handle = self.add_net_work(resource);
                    self.network.accepted.borrow_mut().push_back(handle);
                }
                Ok(None) => break,
                Err(error) if is_canceled(&error) => {}
                Err(error) => {
                    listener.error = Some(OsError::from_io("accept", &error));
                    break;
                }
            }
        }
    }

    fn add_net_work(&self, resource: NetWorkResource) -> Handle<NetWorkResource> {
        let handle = Handle::new(self, resource);
        self.network
            .connections
            .borrow_mut()
            .push(handle.downgrade());
        handle
    }

    /// 切断を利用者がまだ確認していない接続を、確認済みにして返す。
    fn next_lost_net_work(&self) -> Option<Handle<NetWorkResource>> {
        let accepted = self.network.accepted.borrow();
        super::live(&self.network.connections)
            .into_iter()
            .find(|handle| {
                let resource = handle.resource();
                let is_lost = match &resource.connection.borrow().phase {
                    Phase::Connecting | Phase::Closed(NetworkError::Connect(_)) => false,
                    Phase::Connected => false,
                    Phase::Closed(_) => true,
                };
                is_lost
                    && resource.is_lost_unknown.get()
                    && !accepted.iter().any(|new| new.same_resource(handle))
                    && resource.is_lost_unknown.replace(false)
            })
    }

    fn start_connect(
        &self,
        ip: IpData,
        port: u16,
        options: &NetWorkOptions,
    ) -> Result<Handle<NetWorkResource>, Error> {
        let peer = ip.with_port(port);
        let stream = socket::start_connect(peer).map_err(NetworkError::Connect)?;
        let connection = Connection::new(stream, Phase::Connecting, options.use_dx_protocol);
        Ok(self.add_net_work(NetWorkResource::new(peer, connection)))
    }

    fn listen(&self, address: SocketAddr, options: &NetWorkOptions) -> Result<u16, NetworkError> {
        let mut listener = self.network.listener.borrow_mut();
        if listener.is_some() {
            return Err(NetworkError::AlreadyListening);
        }
        let (new, port) = Listener::new(address, options.use_dx_protocol)
            .map_err(|error| OsError::from_io("bind", &error))?;
        *listener = Some(new);
        Ok(port)
    }
}

/// TCPの通信の関数です。
impl Dx {
    /// 相手に接続し、完了するまで待ちます。`ConnectNetWork`と`ConnectNetWork_IPv6`に当たります。
    ///
    /// 待つ間も、ほかの接続の送受信は進みます。ウィンドウのメッセージは処理しません。
    /// 待たずに接続するときは、[`Dx::connect_net_work_async`]を使います。
    ///
    /// DxLibでは、ポート番号を省略すると10001になります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let ip = dxrust::host_ip_by_name("localhost")?[0];
    /// let net_work = dx.connect_net_work(ip, 10001, &Default::default())?;
    /// dx.net_work_send(&net_work, b"hello")?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - 接続を断られたときや、相手までの経路がないときは[`NetworkError::Connect`]。
    /// - [`NetWorkOptions::connect_time_out`]までに完了しないときは[`NetworkError::ConnectTimeOut`]。
    ///   Windowsは、断られた接続を約2秒間試し続けるため、既定値では、断られたときもこちらになることがあります。
    #[doc(alias = "ConnectNetWork")]
    #[doc(alias = "ConnectNetWork_IPv6")]
    pub fn connect_net_work(
        &self,
        ip: impl Into<IpData>,
        port: u16,
        options: &NetWorkOptions,
    ) -> Result<NetWork, Error> {
        let inner = self.enter();
        let start = Instant::now();
        let handle = inner.start_connect(ip.into(), port, options)?;
        loop {
            inner.process_net_message();
            match &handle.resource().connection.borrow().phase {
                Phase::Connecting => {}
                Phase::Closed(error @ NetworkError::Connect(_)) => {
                    return Err(error.clone().into());
                }
                // 接続した直後に切断されたことは、ほかの切断と同じ方法で伝える。
                Phase::Connected | Phase::Closed(_) => break,
            }
            if start.elapsed() >= options.connect_time_out {
                return Err(NetworkError::ConnectTimeOut.into());
            }
            std::thread::sleep(POLL_INTERVAL);
        }
        Ok(NetWork(handle))
    }

    /// 相手への接続を始め、完了を待たずに戻ります。
    /// `ConnectNetWork_ASync`と`ConnectNetWork_IPv6_ASync`に当たります。
    ///
    /// 完了したかは[`Dx::net_work_accept_state`]で調べます。接続をやめるときは、返した値を破棄します。
    /// 諦めるまでの時間はOSが決めます。普通は20秒ほどです。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::NetWorkState;
    ///
    /// let net_work = dx.connect_net_work_async([192, 168, 0, 2], 10001, &Default::default())?;
    /// while dx.process_message()? {
    ///     if dx.net_work_accept_state(&net_work)? == NetWorkState::Connected {
    ///         dx.net_work_send(&net_work, b"hello")?;
    ///         break;
    ///     }
    ///     dx.screen_flip()?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// アドレスが不正なときなど、接続を始められないときは[`NetworkError::Connect`]を返します。
    /// 始めた後の失敗は、[`Dx::net_work_accept_state`]が返します。
    #[doc(alias = "ConnectNetWork_ASync")]
    #[doc(alias = "ConnectNetWork_IPv6_ASync")]
    pub fn connect_net_work_async(
        &self,
        ip: impl Into<IpData>,
        port: u16,
        options: &NetWorkOptions,
    ) -> Result<NetWork, Error> {
        let handle = self.enter().start_connect(ip.into(), port, options)?;
        Ok(NetWork(handle))
    }

    /// IPv4の接続の受け付けを始めます。`PreparationListenNetWork`に当たります。
    ///
    /// 受け付けた接続は、[`Dx::new_accept_net_work`]で得ます。`options`は、受け付けるすべての接続に使います。
    ///
    /// 受け付けるポート番号を返します。`port`を0にすると、空いている番号をOSが選びます。
    /// DxLibでは、省略すると10001になります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// dx.preparation_listen_net_work(10001, &Default::default())?;
    /// let mut clients = Vec::new();
    /// while dx.process_message()? {
    ///     while let Some(net_work) = dx.new_accept_net_work()? {
    ///         clients.push(net_work);
    ///     }
    ///     while let Some(lost) = dx.lost_net_work() {
    ///         clients.retain(|net_work| *net_work != lost);
    ///     }
    ///     dx.screen_flip()?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - IPv6を含め、すでに受け付けているときは[`NetworkError::AlreadyListening`]。
    /// - ポートが使われているときなど、受け付けられないときは[`NetworkError::Os`]。
    #[doc(alias = "PreparationListenNetWork")]
    pub fn preparation_listen_net_work(
        &self,
        port: u16,
        options: &NetWorkOptions,
    ) -> Result<u16, Error> {
        let address = (Ipv4Addr::UNSPECIFIED, port).into();
        Ok(self.enter().listen(address, options)?)
    }

    /// IPv6の接続の受け付けを始めます。`PreparationListenNetWork_IPv6`に当たります。
    ///
    /// アドレスの種類を除き、[`Dx::preparation_listen_net_work`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::preparation_listen_net_work`]と同じです。
    #[doc(alias = "PreparationListenNetWork_IPv6")]
    pub fn preparation_listen_net_work_ipv6(
        &self,
        port: u16,
        options: &NetWorkOptions,
    ) -> Result<u16, Error> {
        let address = (Ipv6Addr::UNSPECIFIED, port).into();
        Ok(self.enter().listen(address, options)?)
    }

    /// 接続の受け付けをやめます。`StopListenNetWork`に当たります。
    ///
    /// すでに受け付けた接続は、そのまま使えます。まだ受け取っていない接続も、
    /// [`Dx::new_accept_net_work`]で得られます。
    ///
    /// # Errors
    ///
    /// 受け付けていないときは[`NetworkError::NotListening`]を返します。
    #[doc(alias = "StopListenNetWork")]
    pub fn stop_listen_net_work(&self) -> Result<(), Error> {
        let inner = self.enter();
        inner.accept_net_work();
        match inner.network.listener.take() {
            Some(_) => Ok(()),
            None => Err(NetworkError::NotListening.into()),
        }
    }

    /// 相手から新しく接続された接続を、1つ返します。`GetNewAcceptNetWork`に当たります。
    ///
    /// なければ`None`を返します。複数あるときは、呼ぶたびに、接続された順に返します。
    /// すぐに切断された接続も返すので、届いたデータを読めます。
    ///
    /// # Errors
    ///
    /// 接続を受け付けられなかったときは[`NetworkError::Os`]を返します。受け付けは続けます。
    #[doc(alias = "GetNewAcceptNetWork")]
    pub fn new_accept_net_work(&self) -> Result<Option<NetWork>, Error> {
        let inner = self.enter();
        // 続けて受け取るときに、毎回すべての接続を調べないように、残っていれば先に返す。
        if let Some(handle) = inner.network.accepted.borrow_mut().pop_front() {
            return Ok(Some(NetWork(handle)));
        }
        inner.process_net_message();
        if let Some(handle) = inner.network.accepted.borrow_mut().pop_front() {
            return Ok(Some(NetWork(handle)));
        }
        let mut listener = inner.network.listener.borrow_mut();
        match listener.as_mut().and_then(|listener| listener.error.take()) {
            Some(error) => Err(NetworkError::Os(error).into()),
            None => Ok(None),
        }
    }

    /// 切断された接続を、1つ返します。`GetLostNetWork`に当たります。
    ///
    /// なければ`None`を返します。それぞれの接続を1回だけ返します。同時に見つかった切断は、
    /// 接続を作った順に返します。次の接続は返しません。
    ///
    /// - 破棄した接続
    /// - [`Dx::new_accept_net_work`]でまだ受け取っていない接続
    /// - [`Dx::net_work_accept_state`]が、すでに[`NetWorkState::Lost`]を返した接続
    /// - 接続に失敗したもの
    ///
    /// 切断されるまでに届いたデータは、まだ読めます。
    #[doc(alias = "GetLostNetWork")]
    pub fn lost_net_work(&self) -> Option<NetWork> {
        let inner = self.enter();
        // `new_accept_net_work`と同じく、すでに分かっている切断を先に返す。
        let lost = inner.next_lost_net_work().or_else(|| {
            inner.process_net_message();
            inner.next_lost_net_work()
        });
        lost.map(NetWork)
    }

    /// 接続の状態を返します。`GetNetWorkAcceptState`に当たります。
    ///
    /// [`NetWorkState::Lost`]を返した接続は、[`Dx::lost_net_work`]では返しません。
    ///
    /// # Errors
    ///
    /// - 別の[`Dx`]で作った接続を渡したときは[`Error::HandleOwnerMismatch`]。
    /// - [`Dx::connect_net_work_async`]で始めた接続に失敗したときは[`NetworkError::Connect`]。
    #[doc(alias = "GetNetWorkAcceptState")]
    pub fn net_work_accept_state(&self, net_work: &NetWork) -> Result<NetWorkState, Error> {
        let resource = net_work.0.get(self.enter())?;
        let mut connection = resource.connection.borrow_mut();
        connection.pump();
        match &connection.phase {
            Phase::Connecting => Ok(NetWorkState::Connecting),
            Phase::Connected => Ok(NetWorkState::Connected),
            Phase::Closed(error @ NetworkError::Connect(_)) => Err(error.clone().into()),
            Phase::Closed(_) => {
                resource.is_lost_unknown.set(false);
                Ok(NetWorkState::Lost)
            }
        }
    }

    /// 届いていて、読めるデータの長さを返します。`GetNetWorkDataLength`に当たります。
    ///
    /// [`NetWorkOptions::use_dx_protocol`]の設定では、一部だけ届いたデータを含みません。
    /// 切断された後も、残っているデータの長さを返します。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った接続を渡したときは[`Error::HandleOwnerMismatch`]を返します。
    #[doc(alias = "GetNetWorkDataLength")]
    pub fn net_work_data_length(&self, net_work: &NetWork) -> Result<usize, Error> {
        let mut connection = net_work.0.get(self.enter())?.connection.borrow_mut();
        connection.pump();
        Ok(connection.recv.len())
    }

    /// まだ送っていないデータの長さを返します。`GetNetWorkSendDataLength`に当たります。
    ///
    /// OSに渡したデータは、相手に届いていなくても含みません。
    /// 切断された後は、送れなかったデータの長さを返します。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った接続を渡したときは[`Error::HandleOwnerMismatch`]を返します。
    #[doc(alias = "GetNetWorkSendDataLength")]
    pub fn net_work_send_data_length(&self, net_work: &NetWork) -> Result<usize, Error> {
        let mut connection = net_work.0.get(self.enter())?.connection.borrow_mut();
        connection.pump();
        Ok(connection.send.len())
    }

    /// 届いたデータを読み、バッファから取り除きます。`NetWorkRecv`に当たります。
    ///
    /// 読んだ長さを返します。まだ読めないときは`None`を返します。
    ///
    /// - [`NetWorkOptions::use_dx_protocol`]が`true`の接続では、`buffer`の長さの分がそろっているときだけ、
    ///   `buffer`全体に読みます。
    /// - `false`の接続では、届いている分だけを、`buffer`の長さまで読みます。
    ///
    /// データは、読むまでメモリに残ります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, net_work: &dxrust::NetWork) -> Result<(), dxrust::Error> {
    /// // 届いているデータをすべて読む。
    /// let mut data = vec![0; dx.net_work_data_length(net_work)?];
    /// dx.net_work_recv(net_work, &mut data)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - 別の[`Dx`]で作った接続を渡したときは[`Error::HandleOwnerMismatch`]。
    /// - 読めるデータが足りず、接続が切れているため、もう届かないときは[`NetworkError::Disconnected`]。
    /// - 接続が切れた原因が、相手の切断でないときは[`NetworkError::Connect`]、[`NetworkError::InvalidDataLength`]、
    ///   [`NetworkError::OutOfMemory`]。
    #[doc(alias = "NetWorkRecv")]
    pub fn net_work_recv(
        &self,
        net_work: &NetWork,
        buffer: &mut [u8],
    ) -> Result<Option<usize>, Error> {
        self.net_work_recv_base(net_work, buffer, false)
    }

    /// 届いたデータを、バッファから取り除かずに読みます。`NetWorkRecvToPeek`に当たります。
    ///
    /// 取り除かないことを除き、[`Dx::net_work_recv`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::net_work_recv`]と同じです。
    #[doc(alias = "NetWorkRecvToPeek")]
    pub fn net_work_recv_to_peek(
        &self,
        net_work: &NetWork,
        buffer: &mut [u8],
    ) -> Result<Option<usize>, Error> {
        self.net_work_recv_base(net_work, buffer, true)
    }

    fn net_work_recv_base(
        &self,
        net_work: &NetWork,
        buffer: &mut [u8],
        peek: bool,
    ) -> Result<Option<usize>, Error> {
        let mut connection = net_work.0.get(self.enter())?.connection.borrow_mut();
        connection.pump();
        let count = connection.recv.read(buffer, peek);
        match &connection.phase {
            Phase::Closed(error) if count.is_none() => Err(error.clone().into()),
            _ => Ok(count),
        }
    }

    /// 届いているデータを捨てます。`NetWorkRecvBufferClear`に当たります。
    ///
    /// [`NetWorkOptions::use_dx_protocol`]の設定で、一部だけ届いたデータは捨てません。
    /// 残りが届くと、全体を読めます。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った接続を渡したときは[`Error::HandleOwnerMismatch`]を返します。
    #[doc(alias = "NetWorkRecvBufferClear")]
    pub fn net_work_recv_buffer_clear(&self, net_work: &NetWork) -> Result<(), Error> {
        let mut connection = net_work.0.get(self.enter())?.connection.borrow_mut();
        connection.pump();
        connection.recv.clear();
        Ok(())
    }

    /// データを送ります。`NetWorkSend`に当たります。
    ///
    /// すぐに送れない分は複製して残し、後で送ります。残っている長さは
    /// [`Dx::net_work_send_data_length`]で調べられます。
    ///
    /// 成功しても、相手に届いたとは限りません。
    ///
    /// # Errors
    ///
    /// - 別の[`Dx`]で作った接続を渡したときは[`Error::HandleOwnerMismatch`]。
    /// - [`Dx::connect_net_work_async`]で始めた接続が、まだ完了していないときは[`NetworkError::NotConnected`]。
    /// - 接続が切れているときは、[`Dx::net_work_recv`]と同じ、その原因。
    /// - メモリが足りないときは[`NetworkError::OutOfMemory`]。
    #[doc(alias = "NetWorkSend")]
    pub fn net_work_send(&self, net_work: &NetWork, data: &[u8]) -> Result<(), Error> {
        let mut connection = net_work.0.get(self.enter())?.connection.borrow_mut();
        connection.pump();
        match &connection.phase {
            Phase::Connecting => return Err(NetworkError::NotConnected.into()),
            Phase::Connected => {}
            Phase::Closed(error) => return Err(error.clone().into()),
        }
        connection.send.push(data)?;
        connection.pump();
        Ok(())
    }

    /// 接続先のIPアドレスを返します。`GetNetWorkIP`と`GetNetWorkIP_IPv6`に当たります。
    ///
    /// 切断された後も使えます。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った接続を渡したときは[`Error::HandleOwnerMismatch`]を返します。
    #[doc(alias = "GetNetWorkIP")]
    #[doc(alias = "GetNetWorkIP_IPv6")]
    pub fn net_work_ip(&self, net_work: &NetWork) -> Result<IpData, Error> {
        Ok(net_work.0.get(self.enter())?.peer.into())
    }
}
