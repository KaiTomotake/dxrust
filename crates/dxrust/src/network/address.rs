//! IPアドレスと、名前からのアドレスの取得。

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6},
};

use super::socket;
use crate::{Error, NetworkError};

/// IPv6のアドレスです。`IPDATA_IPv6`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[doc(alias = "IPDATA_IPv6")]
pub struct Ipv6Data {
    /// アドレス。
    pub address: Ipv6Addr,
    /// スコープID。`fe80::`で始まるリンクローカルアドレスで、使うネットワークを区別する番号です。
    /// 区別しないときは0です。
    pub scope_id: u32,
}

impl From<Ipv6Addr> for Ipv6Data {
    /// スコープIDを0にします。
    fn from(address: Ipv6Addr) -> Self {
        Self {
            address,
            scope_id: 0,
        }
    }
}

impl fmt::Display for Ipv6Data {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.scope_id == 0 {
            write!(f, "{}", self.address)
        } else {
            write!(f, "{}%{}", self.address, self.scope_id)
        }
    }
}

/// 通信相手のIPアドレスです。`IPDATA`と`IPDATA_IPv6`に当たります。
///
/// 通信の関数には、[`Ipv4Addr`]、[`Ipv6Addr`]、[`Ipv6Data`]、[`IpAddr`]、`[127, 0, 0, 1]`のような配列も渡せます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[doc(alias = "IPDATA")]
pub enum IpData {
    /// IPv4のアドレス。
    V4(Ipv4Addr),
    /// IPv6のアドレス。
    V6(Ipv6Data),
}

impl IpData {
    pub(super) fn with_port(self, port: u16) -> SocketAddr {
        match self {
            Self::V4(address) => SocketAddrV4::new(address, port).into(),
            Self::V6(data) => SocketAddrV6::new(data.address, port, 0, data.scope_id).into(),
        }
    }
}

impl From<SocketAddr> for IpData {
    /// ポート番号を除きます。
    fn from(address: SocketAddr) -> Self {
        match address {
            SocketAddr::V4(address) => Self::V4(*address.ip()),
            SocketAddr::V6(address) => Self::V6(Ipv6Data {
                address: *address.ip(),
                scope_id: address.scope_id(),
            }),
        }
    }
}

impl From<Ipv4Addr> for IpData {
    fn from(address: Ipv4Addr) -> Self {
        Self::V4(address)
    }
}

impl From<[u8; 4]> for IpData {
    fn from(address: [u8; 4]) -> Self {
        Self::V4(address.into())
    }
}

impl From<Ipv6Addr> for IpData {
    fn from(address: Ipv6Addr) -> Self {
        Self::V6(address.into())
    }
}

impl From<Ipv6Data> for IpData {
    fn from(data: Ipv6Data) -> Self {
        Self::V6(data)
    }
}

impl From<IpAddr> for IpData {
    fn from(address: IpAddr) -> Self {
        match address {
            IpAddr::V4(address) => address.into(),
            IpAddr::V6(address) => address.into(),
        }
    }
}

impl fmt::Display for IpData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::V4(address) => address.fmt(f),
            Self::V6(data) => data.fmt(f),
        }
    }
}

fn look_up(name: &str) -> Result<Vec<IpData>, Error> {
    let addresses = socket::look_up(name).map_err(NetworkError::HostNotFound)?;
    Ok(unique(addresses.into_iter().map(IpData::from)))
}

/// 2回目以降に出たアドレスを除く。
fn unique(addresses: impl Iterator<Item = IpData>) -> Vec<IpData> {
    let mut found = Vec::new();
    for address in addresses {
        if !found.contains(&address) {
            found.push(address);
        }
    }
    found
}

fn only_v4(addresses: Vec<IpData>) -> Vec<Ipv4Addr> {
    let v4 = |address| match address {
        IpData::V4(address) => Some(address),
        IpData::V6(_) => None,
    };
    addresses.into_iter().filter_map(v4).collect()
}

fn only_v6(addresses: Vec<IpData>) -> Vec<Ipv6Data> {
    let v6 = |address| match address {
        IpData::V4(_) => None,
        IpData::V6(data) => Some(data),
    };
    addresses.into_iter().filter_map(v6).collect()
}

fn not_empty<T>(addresses: Vec<T>) -> Result<Vec<T>, Error> {
    if addresses.is_empty() {
        return Err(NetworkError::AddressNotFound.into());
    }
    Ok(addresses)
}

/// ホスト名から、IPv4のアドレスをすべて取得します。`GetHostIPbyName`に当たります。
///
/// `"192.168.0.1"`のようなアドレスの文字列も渡せます。空の文字列では、このPCのアドレスを返します。
/// DNSサーバーの応答を待つため、数秒以上かかることがあります。[`Dx`](crate::Dx)がなくても、
/// 別のスレッドからでも呼べます。
///
/// ```no_run
/// let addresses = dxrust::host_ip_by_name("example.com")?;
/// println!("{}", addresses[0]);
/// # Ok::<(), dxrust::Error>(())
/// ```
///
/// # Errors
///
/// - 名前が見つからないときや、DNSサーバーに問い合わせられないときは[`NetworkError::HostNotFound`]。
/// - 名前はあってもIPv4のアドレスがないときは[`NetworkError::AddressNotFound`]。
///
/// 成功したときは、1つ以上のアドレスを返します。
#[doc(alias = "GetHostIPbyName")]
#[doc(alias = "GetHostIPbyNameWithStrLen")]
pub fn host_ip_by_name(host_name: &str) -> Result<Vec<Ipv4Addr>, Error> {
    not_empty(only_v4(look_up(host_name)?))
}

/// ホスト名から、IPv6のアドレスをすべて取得します。`GetHostIPbyName_IPv6`に当たります。
///
/// 返すアドレスの種類を除き、[`host_ip_by_name`]と同じです。
///
/// # Errors
///
/// [`host_ip_by_name`]と同じです。
#[doc(alias = "GetHostIPbyName_IPv6")]
#[doc(alias = "GetHostIPbyName_IPv6WithStrLen")]
pub fn host_ip_by_name_ipv6(host_name: &str) -> Result<Vec<Ipv6Data>, Error> {
    not_empty(only_v6(look_up(host_name)?))
}

/// このPCのIPv4のアドレスをすべて取得します。`GetMyIPAddress`に当たります。
///
/// アドレスがなければ空です。呼ぶたびに調べます。[`Dx`](crate::Dx)がなくても呼べます。
///
/// # Errors
///
/// 取得できないときは[`NetworkError::HostNotFound`]を返します。
#[doc(alias = "GetMyIPAddress")]
pub fn my_ip_address() -> Result<Vec<Ipv4Addr>, Error> {
    // 空の名前は、このPCを表す。
    Ok(only_v4(look_up("")?))
}

/// このPCのIPv6のアドレスをすべて取得します。`GetMyIPAddress_IPv6`に当たります。
///
/// 返すアドレスの種類を除き、[`my_ip_address`]と同じです。
///
/// # Errors
///
/// [`my_ip_address`]と同じです。
#[doc(alias = "GetMyIPAddress_IPv6")]
pub fn my_ip_address_ipv6() -> Result<Vec<Ipv6Data>, Error> {
    Ok(only_v6(look_up("")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK_LOCAL: Ipv6Data = Ipv6Data {
        address: Ipv6Addr::new(0xFE80, 0, 0, 0, 0, 0, 0, 1),
        scope_id: 7,
    };

    #[test]
    fn 同じアドレスを除く() {
        let addresses = [
            IpData::from([1, 2, 3, 4]),
            LINK_LOCAL.into(),
            // スコープIDが違えば、別のアドレスである。
            LINK_LOCAL.address.into(),
            [1, 2, 3, 4].into(),
            LINK_LOCAL.into(),
        ];
        assert_eq!(unique(addresses.into_iter()), addresses[..3]);
    }

    #[test]
    fn 種類ごとに分ける() {
        let addresses = vec![
            IpData::from([1, 2, 3, 4]),
            LINK_LOCAL.into(),
            IpData::from([5, 6, 7, 8]),
        ];
        assert_eq!(
            only_v4(addresses.clone()),
            [Ipv4Addr::new(1, 2, 3, 4), Ipv4Addr::new(5, 6, 7, 8)]
        );
        assert_eq!(only_v6(addresses), [LINK_LOCAL]);
        assert_eq!(not_empty(vec![1]), Ok(vec![1]));
        assert_eq!(
            not_empty::<u8>(Vec::new()),
            Err(NetworkError::AddressNotFound.into())
        );
    }

    #[test]
    fn ソケットのアドレスとの変換でスコープを保つ() {
        let address = IpData::from(LINK_LOCAL).with_port(80);
        assert_eq!(address.to_string(), "[fe80::1%7]:80");
        assert_eq!(IpData::from(address), IpData::V6(LINK_LOCAL));
        let address = IpData::from([1, 2, 3, 4]).with_port(81);
        assert_eq!(address.to_string(), "1.2.3.4:81");
        assert_eq!(IpData::from(address), IpData::from([1, 2, 3, 4]));
    }

    #[test]
    fn 文字列にする() {
        assert_eq!(IpData::from([1, 2, 3, 4]).to_string(), "1.2.3.4");
        assert_eq!(IpData::from(Ipv6Addr::LOCALHOST).to_string(), "::1");
        assert_eq!(IpData::from(LINK_LOCAL).to_string(), "fe80::1%7");
    }
}
