//! TCPとUDPの通信。
//!
//! 原典は、隠しウィンドウに届く通知を`ProcessNetMessage`で処理する。ここでは、待たない設定のソケットを
//! `Inner::process_net_message`のたびに調べる。別のスレッドは使わない。

mod address;
mod buffer;
mod socket;
mod tcp;
mod udp;

use std::{
    cell::RefCell,
    collections::VecDeque,
    time::{Duration, Instant},
};

pub use self::{
    address::{
        IpData,
        Ipv6Data,
        host_ip_by_name,
        host_ip_by_name_ipv6,
        my_ip_address,
        my_ip_address_ipv6,
    },
    tcp::{NetWork, NetWorkOptions, NetWorkState},
    udp::{UdpReceived, UdpSocket},
};
use self::{
    tcp::{Listener, NetWorkResource},
    udp::UdpResource,
};
use crate::{
    Dx,
    app::Inner,
    handle::{Handle, WeakHandle},
};

/// 接続を閉じるときに、未送信のデータを送り終えるまで待つ時間。原典と同じ値。
const CLOSE_TIME_OUT: Duration = Duration::from_secs(1);
/// ソケットの状態が変わるのを待つときに、調べ直す間隔。
const POLL_INTERVAL: Duration = Duration::from_millis(1);

/// 通信の状態。
#[derive(Default)]
pub(crate) struct NetworkState {
    listener: RefCell<Option<Listener>>,
    /// 相手から接続され、まだ利用者に渡していない接続。
    accepted: RefCell<VecDeque<Handle<NetWorkResource>>>,
    /// 作った順に並べた、すべての接続。
    connections: RefCell<Vec<WeakHandle<NetWorkResource>>>,
    udp_sockets: RefCell<Vec<WeakHandle<UdpResource>>>,
}

/// 破棄されていないハンドルを返し、破棄されたものを一覧から取り除く。
fn live<T>(list: &RefCell<Vec<WeakHandle<T>>>) -> Vec<Handle<T>> {
    let mut handles = Vec::new();
    list.borrow_mut().retain(|weak| match weak.upgrade() {
        Some(handle) => {
            handles.push(handle);
            true
        }
        None => false,
    });
    handles
}

impl NetworkState {
    /// 終了処理。未送信のデータを、合わせて最大1秒の間だけ送り、すべてのソケットを閉じる。
    pub(crate) fn shut_down(&self) {
        self.listener.take();
        let connections = live(&self.connections);
        let start = Instant::now();
        loop {
            let mut pending = false;
            for connection in &connections {
                let mut connection = connection.resource().connection.borrow_mut();
                connection.pump();
                pending |= connection.is_sending();
            }
            if !pending || start.elapsed() >= CLOSE_TIME_OUT {
                break;
            }
            std::thread::sleep(POLL_INTERVAL);
        }
        for connection in &connections {
            connection.resource().connection.borrow_mut().close();
        }
        for socket in live(&self.udp_sockets) {
            socket.resource().close();
        }
        self.accepted.take();
    }
}

impl Inner {
    /// 接続の受け付けと、すべての接続の送受信を進める。
    pub(crate) fn process_net_message(&self) {
        self.accept_net_work();
        for connection in live(&self.network.connections) {
            connection.resource().connection.borrow_mut().pump();
        }
    }
}

/// 通信の関数です。
///
/// TCPの受け付けと送受信は、[`Dx::process_message`]の中で進みます。長い間呼ばないと、送信待ちのデータが
/// 相手に届きません。[`NetWork`]を渡す関数も、[`Dx::net_work_ip`]を除き、渡した接続の送受信を進めます。
impl Dx {
    /// 接続の受け付けと、データの送受信を進めます。`ProcessNetMessage`に当たります。
    ///
    /// [`Dx::process_message`]が同じ処理をするため、普段は呼ぶ必要がありません。
    /// メインループの外で通信の完了を待つときに使います。
    #[doc(alias = "ProcessNetMessage")]
    pub fn process_net_message(&self) {
        self.enter().process_net_message();
    }
}
