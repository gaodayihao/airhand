//! 轻量 RFC 5389 STUN Binding 客户端（零外部依赖）。
//!
//! 当被控端与中转服务器位于同一内网（例如机房 OpenELB 内网 VIP）时，中转看到的 `observed`
//! 是内网 IP 而非公网出口 IP，导致跨网直连时对端拿不到真实公网候选地址。
//!
//! 这里复用连中转的同一个 QUIC UDP socket（见 [`super::socket::Punch`]）向公网 STUN 服务器
//! 发送 20 字节的 Binding Request，解析 `XOR-MAPPED-ADDRESS`（回退 `MAPPED-ADDRESS`）得到
//! 本端真实的公网 `IP:Port` 加入直连候选地址。
//!
//! 环境变量 `AIRHAND_STUN` 可覆盖默认列表（逗号分隔 `host:port`；设为 `off` / `none` 可禁用）。

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use tokio::net::lookup_host;
use tokio::sync::oneshot;
use tracing::debug;

use super::socket::Punch;
use super::{canonical, usable_ip};

pub(super) const HEADER_LEN: usize = 20;
pub(super) const MAGIC_COOKIE: [u8; 4] = [0x21, 0x12, 0xA4, 0x42];
const BINDING_REQUEST: [u8; 2] = [0x00, 0x01];
const BINDING_SUCCESS: [u8; 2] = [0x01, 0x01];
const ATTR_MAPPED_ADDRESS: u16 = 0x0001;
const ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;

pub(super) type TxId = [u8; 12];

/// 默认公网 STUN 服务器（兼顾中国大陆与港澳/海外线路）
const DEFAULT_SERVERS: &[&str] = &[
    "stun.miwifi.com:3478",
    "stun.qq.com:3478",
    "stun.cloudflare.com:3478",
];

/// 单次 STUN 探测总超时：在线时通常 15–50 ms 即返回，离线或被拦截时快速放弃不拖慢直连
const PROBE_TIMEOUT: Duration = Duration::from_millis(600);
/// 没收到回复时补发一次的间隔
const RETRY_AFTER: Duration = Duration::from_millis(250);

/// 构造 20 字节的 STUN Binding Request
pub(super) fn build_request(tx_id: TxId) -> [u8; HEADER_LEN] {
    let mut buf = [0u8; HEADER_LEN];
    buf[0..2].copy_from_slice(&BINDING_REQUEST);
    // length = 0
    buf[4..8].copy_from_slice(&MAGIC_COOKIE);
    buf[8..20].copy_from_slice(&tx_id);
    buf
}

/// 解析 STUN Binding Success Response，返回 `(tx_id, 公网地址)`。
/// 优先使用 `XOR-MAPPED-ADDRESS`，缺失时回退 `MAPPED-ADDRESS`。
pub(super) fn parse_response(packet: &[u8]) -> Option<(TxId, SocketAddr)> {
    if packet.len() < HEADER_LEN
        || packet[0..2] != BINDING_SUCCESS
        || packet[4..8] != MAGIC_COOKIE
    {
        return None;
    }
    let msg_len = u16::from_be_bytes([packet[2], packet[3]]) as usize;
    let body = packet.get(HEADER_LEN..HEADER_LEN.checked_add(msg_len)?)?;
    let tx_id: TxId = packet[8..20].try_into().ok()?;

    let mut mapped = None;
    let mut pos = 0;
    while pos + 4 <= body.len() {
        let attr_type = u16::from_be_bytes([body[pos], body[pos + 1]]);
        let attr_len = u16::from_be_bytes([body[pos + 2], body[pos + 3]]) as usize;
        pos += 4;
        let val = body.get(pos..pos.checked_add(attr_len)?)?;
        pos += (attr_len + 3) & !3;

        match attr_type {
            ATTR_XOR_MAPPED_ADDRESS => {
                if let Some(addr) = parse_addr(val, Some(&tx_id)) {
                    return Some((tx_id, addr));
                }
            }
            ATTR_MAPPED_ADDRESS if mapped.is_none() => {
                mapped = parse_addr(val, None);
            }
            _ => {}
        }
    }
    mapped.map(|addr| (tx_id, addr))
}

fn parse_addr(val: &[u8], xor_tx: Option<&TxId>) -> Option<SocketAddr> {
    if val.len() < 4 {
        return None;
    }
    let family = val[1];
    let mut port = u16::from_be_bytes([val[2], val[3]]);
    if xor_tx.is_some() {
        port ^= u16::from_be_bytes([MAGIC_COOKIE[0], MAGIC_COOKIE[1]]);
    }
    if port == 0 {
        return None;
    }
    let ip = match family {
        0x01 => {
            if val.len() < 8 {
                return None;
            }
            let mut b = [val[4], val[5], val[6], val[7]];
            if xor_tx.is_some() {
                for (x, m) in b.iter_mut().zip(MAGIC_COOKIE) {
                    *x ^= m;
                }
            }
            IpAddr::V4(Ipv4Addr::from(b))
        }
        0x02 => {
            if val.len() < 20 {
                return None;
            }
            let mut b = [0u8; 16];
            b.copy_from_slice(&val[4..20]);
            if let Some(tx) = xor_tx {
                for (i, x) in b.iter_mut().enumerate() {
                    let mask = if i < 4 { MAGIC_COOKIE[i] } else { tx[i - 4] };
                    *x ^= mask;
                }
            }
            IpAddr::V6(Ipv6Addr::from(b))
        }
        _ => return None,
    };
    usable_ip(ip).then(|| canonical(SocketAddr::new(ip, port)))
}

fn configured_servers() -> Vec<String> {
    match std::env::var("AIRHAND_STUN") {
        Ok(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("off")
                || trimmed.eq_ignore_ascii_case("none")
            {
                return Vec::new();
            }
            trimmed
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        }
        Err(_) => DEFAULT_SERVERS.iter().map(|s| (*s).to_string()).collect(),
    }
}

/// 并发解析 STUN 服务器地址（每台优先取第一个 IPv4 地址，确保拿到公网 IPv4 映射）。
async fn resolve_servers(hosts: &[String]) -> Vec<SocketAddr> {
    let mut set = tokio::task::JoinSet::new();
    for host in hosts {
        let host = host.clone();
        set.spawn(async move {
            let addrs = lookup_host(&host).await.ok()?;
            let mut fallback = None;
            for a in addrs {
                let a = canonical(a);
                if a.is_ipv4() {
                    return Some(a);
                }
                if fallback.is_none() {
                    fallback = Some(a);
                }
            }
            fallback
        });
    }
    let mut out = Vec::new();
    while let Some(res) = set.join_next().await {
        if let Ok(Some(addr)) = res
            && !out.contains(&addr)
        {
            out.push(addr);
        }
    }
    out
}

/// 通过 `punch` 背后的同一个 QUIC UDP socket 向公网 STUN 探测本端真实公网 `IP:Port`。
/// 只要任意一台 STUN 返回合法公网地址就立即返回；超时或离线返回 `None`。
pub(super) async fn discover(punch: &Punch) -> Option<SocketAddr> {
    let hosts = configured_servers();
    if hosts.is_empty() {
        return None;
    }
    let result = tokio::time::timeout(PROBE_TIMEOUT, async {
        let addrs = resolve_servers(&hosts).await;
        if addrs.is_empty() {
            return None;
        }
        let mut guards = Vec::with_capacity(addrs.len());
        let mut rxs = tokio::task::JoinSet::new();
        let mut requests = Vec::with_capacity(addrs.len());
        for addr in addrs {
            let (guard, rx): (_, oneshot::Receiver<SocketAddr>) = punch.register_stun();
            let req = build_request(guard.tx_id());
            punch.send_raw(addr, &req);
            requests.push((addr, req));
            guards.push(guard);
            rxs.spawn(async move { rx.await.ok() });
        }

        let retry = tokio::time::sleep(RETRY_AFTER);
        tokio::pin!(retry);
        let mut retried = false;
        loop {
            tokio::select! {
                Some(res) = rxs.join_next() => {
                    if let Ok(Some(mapped)) = res {
                        debug!(%mapped, "STUN discovered reflexive address");
                        return Some(mapped);
                    }
                    if rxs.is_empty() {
                        return None;
                    }
                }
                _ = &mut retry, if !retried => {
                    retried = true;
                    for &(addr, ref req) in &requests {
                        punch.send_raw(addr, req);
                    }
                }
            }
        }
    })
    .await;
    result.ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xor_mapped_v4_response(tx_id: TxId, ip: [u8; 4], port: u16) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&BINDING_SUCCESS);
        buf.extend_from_slice(&12u16.to_be_bytes());
        buf.extend_from_slice(&MAGIC_COOKIE);
        buf.extend_from_slice(&tx_id);
        // XOR-MAPPED-ADDRESS attribute: type(2) + len(2) + zero(1) + family(1) + xport(2) + xip(4)
        buf.extend_from_slice(&ATTR_XOR_MAPPED_ADDRESS.to_be_bytes());
        buf.extend_from_slice(&8u16.to_be_bytes());
        buf.push(0);
        buf.push(0x01);
        let xport = port ^ u16::from_be_bytes([MAGIC_COOKIE[0], MAGIC_COOKIE[1]]);
        buf.extend_from_slice(&xport.to_be_bytes());
        for i in 0..4 {
            buf.push(ip[i] ^ MAGIC_COOKIE[i]);
        }
        buf
    }

    fn xor_mapped_v6_response(tx_id: TxId, ip: Ipv6Addr, port: u16) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&BINDING_SUCCESS);
        buf.extend_from_slice(&24u16.to_be_bytes());
        buf.extend_from_slice(&MAGIC_COOKIE);
        buf.extend_from_slice(&tx_id);
        buf.extend_from_slice(&ATTR_XOR_MAPPED_ADDRESS.to_be_bytes());
        buf.extend_from_slice(&20u16.to_be_bytes());
        buf.push(0);
        buf.push(0x02);
        let xport = port ^ u16::from_be_bytes([MAGIC_COOKIE[0], MAGIC_COOKIE[1]]);
        buf.extend_from_slice(&xport.to_be_bytes());
        let octets = ip.octets();
        for i in 0..16 {
            let mask = if i < 4 { MAGIC_COOKIE[i] } else { tx_id[i - 4] };
            buf.push(octets[i] ^ mask);
        }
        buf
    }

    fn mapped_v4_response(tx_id: TxId, ip: [u8; 4], port: u16) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&BINDING_SUCCESS);
        buf.extend_from_slice(&12u16.to_be_bytes());
        buf.extend_from_slice(&MAGIC_COOKIE);
        buf.extend_from_slice(&tx_id);
        buf.extend_from_slice(&ATTR_MAPPED_ADDRESS.to_be_bytes());
        buf.extend_from_slice(&8u16.to_be_bytes());
        buf.push(0);
        buf.push(0x01);
        buf.extend_from_slice(&port.to_be_bytes());
        buf.extend_from_slice(&ip);
        buf
    }

    #[test]
    fn parses_xor_mapped_ipv4_and_ipv6() {
        let tx_id = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let pkt = xor_mapped_v4_response(tx_id, [182, 93, 40, 131], 54321);
        assert_eq!(
            parse_response(&pkt),
            Some((tx_id, "182.93.40.131:54321".parse().unwrap()))
        );

        let v6: Ipv6Addr = "2001:db8::42".parse().unwrap();
        let pkt6 = xor_mapped_v6_response(tx_id, v6, 4433);
        assert_eq!(
            parse_response(&pkt6),
            Some((tx_id, SocketAddr::new(IpAddr::V6(v6), 4433)))
        );
    }

    #[test]
    fn parses_mapped_address_fallback() {
        let tx_id = [9; 12];
        let pkt = mapped_v4_response(tx_id, [203, 0, 113, 8], 12345);
        assert_eq!(
            parse_response(&pkt),
            Some((tx_id, "203.0.113.8:12345".parse().unwrap()))
        );
    }

    #[test]
    fn rejects_invalid_or_non_stun_packets() {
        let req = build_request([7; 12]);
        assert_eq!(parse_response(&req), None);
        assert_eq!(parse_response(&[0x40; 32]), None);
        assert_eq!(parse_response(&[]), None);
    }
}
