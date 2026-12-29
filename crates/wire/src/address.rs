//! Address selection is local only. No DNS, discovery probes or wildcard
//! binds. Numeric IPv6 link-local zones are specific to a single host.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use std::{
    collections::BTreeSet,
    net::{IpAddr, SocketAddr},
};
use zeroize::Zeroizing;

const SCHEME: &str = "mdraw-lan-v1";
const BAD: &str = "连接信息无效，请重新复制完整的局域网连接信息";
const NETWORK: &str = "仅允许明确的私网、链路本地或环回地址";
const ZONE: &str = "无法唯一确定 IPv6 本地网卡，请选择对应网卡或改用 IPv4 地址";

pub(crate) fn allowed(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(addr) => addr.is_private() || addr.is_link_local() || addr.is_loopback(),
        IpAddr::V6(addr) => {
            addr.is_unique_local() || addr.is_unicast_link_local() || addr.is_loopback()
        }
    }
}

fn local() -> Result<Vec<(IpAddr, Option<u32>)>, String> {
    let entries = if_addrs::get_if_addrs().map_err(|_| "读取本机网络接口失败")?;
    Ok(entries
        .into_iter()
        .filter(|entry| entry.is_oper_up() && allowed(entry.ip()))
        .map(|entry| (entry.ip(), entry.index))
        .collect())
}

/// Enumerate only the current machine's active private, link-local and
/// loopback addresses. Prefer an ordinary LAN address over loopback.
pub fn addresses() -> Result<Vec<IpAddr>, String> {
    let mut addresses: Vec<_> = local()?.into_iter().map(|(ip, _)| ip).collect();
    addresses.sort_unstable_by_key(|ip| (ip.is_loopback(), ip.is_ipv6(), *ip));
    addresses.dedup();
    Ok(addresses)
}

fn select_zone(
    candidates: &[(IpAddr, Option<u32>)],
    local_ip: Option<IpAddr>,
) -> Result<u32, String> {
    let ids: BTreeSet<u32> = candidates
        .iter()
        .filter(|(ip, _)| {
            matches!(ip, IpAddr::V6(v) if v.is_unicast_link_local())
                && local_ip.is_none_or(|hint| *ip == hint)
        })
        .filter_map(|(_, index)| *index)
        .filter(|&i| i != 0)
        .collect();
    if ids.len() == 1 {
        Ok(*ids.first().unwrap())
    } else {
        Err(ZONE.into())
    }
}

pub(crate) fn binding(mut address: SocketAddr) -> Result<SocketAddr, String> {
    if !allowed(address.ip()) {
        return Err(NETWORK.into());
    }
    if let SocketAddr::V6(addr) = &mut address
        && addr.ip().is_unicast_link_local()
        && addr.scope_id() == 0
    {
        let zone = select_zone(&local()?, Some((*addr.ip()).into()))?;
        addr.set_scope_id(zone);
    }
    Ok(address)
}

// No Debug, Display, serialization or persistent representation. The only
// text representation is moved exactly once to the caller for manual pairing.
pub(crate) struct Access {
    pub target: SocketAddr,
    pub key: Zeroizing<[u8; 32]>,
}

impl Access {
    pub fn fresh(target: SocketAddr) -> Result<Self, String> {
        let mut key = Zeroizing::new([0; 32]);
        getrandom::fill(&mut key[..]).map_err(|_| "无法生成本次会话密钥")?;
        Ok(Self { target, key })
    }

    pub fn invitation(&self) -> Zeroizing<String> {
        let mut address = self.target;
        if let SocketAddr::V6(addr) = &mut address {
            addr.set_scope_id(0);
        }
        let mut text = Zeroizing::new(String::with_capacity(144));
        text.push_str(SCHEME);
        text.push('|');
        text.push_str(&address.to_string());
        text.push('|');
        URL_SAFE_NO_PAD.encode_string(&self.key[..], &mut text);
        text
    }

    pub fn parse(text: &str, via: Option<IpAddr>) -> Result<Self, String> {
        if text.len() > 192 || !text.is_ascii() {
            return Err(BAD.into());
        }
        let mut input = text.trim().split('|');
        if input.next() != Some(SCHEME) {
            return Err(BAD.into());
        }
        let mut target: SocketAddr = input.next().ok_or(BAD)?.parse().map_err(|_| BAD)?;
        if !allowed(target.ip()) || target.port() == 0 {
            return Err(NETWORK.into());
        }
        let encoded = input.next().ok_or(BAD)?;
        if encoded.len() != 43 || input.next().is_some() {
            return Err(BAD.into());
        }
        let mut key = Zeroizing::new([0; 32]);
        if URL_SAFE_NO_PAD
            .decode_slice(encoded, &mut key[..])
            .map_err(|_| BAD)?
            != key.len()
        {
            return Err(BAD.into());
        }
        if let SocketAddr::V6(addr) = &mut target {
            if addr.scope_id() != 0 {
                return Err(BAD.into());
            }
            if addr.ip().is_unicast_link_local() {
                addr.set_scope_id(select_zone(&local()?, via)?);
            } else if via.is_some() {
                return Err(ZONE.into());
            }
        } else if via.is_some() {
            return Err(ZONE.into());
        }
        Ok(Self { target, key })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_lan_only_and_no_implicit_interfaces() {
        for s in [
            "10.1.2.3",
            "172.16.0.9",
            "172.31.1.1",
            "192.168.1.8",
            "127.0.0.1",
            "169.254.1.8",
            "::1",
            "fd00:abcd::1",
            "fe80::11",
        ] {
            assert!(allowed(s.parse().unwrap()));
        }
        for s in [
            "0.0.0.0",
            "172.32.0.1",
            "100.64.0.1",
            "192.0.2.1",
            "255.255.255.255",
            "224.0.0.251",
            "::",
            "::ffff:127.0.0.1",
            "::ffff:192.168.1.1",
            "ff02::1",
            "2001:db8::1",
        ] {
            assert!(!allowed(s.parse().unwrap()));
        }
    }

    #[test]
    fn host_zone_never_becomes_client_zone() {
        let one = "fe80::1".parse().unwrap();
        let two = "fe80::2".parse().unwrap();
        let choices = [(one, Some(2)), (two, Some(7))];
        assert!(select_zone(&choices, None).is_err());
        assert_eq!(select_zone(&choices, Some(two)).unwrap(), 7);
        let access = Access::fresh("[fe80::1%9]:5432".parse().unwrap()).unwrap();
        assert!(!access.invitation().contains('%'));
    }

    #[test]
    fn pairing_rejects_host_names_and_invalid_secrets_without_echo() {
        let host = Access::fresh("127.0.0.1:4321".parse().unwrap()).unwrap();
        let code = host.invitation();
        let peer = Access::parse(&code, None).unwrap();
        assert_eq!(host.target, peer.target);
        assert!(host.key[..] == peer.key[..]);
        for bad in [
            code.replace("127.0.0.1", "localhost"),
            code.replace("127.0.0.1", "192.0.2.1"),
            code.replace("4321|", "0|"),
            code[..code.len() - 1].to_owned(),
            format!("{}|extra", code.as_str()),
        ] {
            let error = Access::parse(&bad, None).err().unwrap();
            assert!(!error.contains(code.as_str()));
        }
    }
}
