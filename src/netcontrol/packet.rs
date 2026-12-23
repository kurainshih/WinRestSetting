//! 從 IP 封包裡取出「協定、來源、目的」，用來對應到哪個程式。
//!
//! 只看標頭，不看也不留內容。

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

pub const TCP: u8 = 6;
pub const UDP: u8 = 17;

/// 封包的五元組（來源／目的，還沒換成本機／遠端）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Endpoints {
    pub protocol: u8,
    pub source: SocketAddr,
    pub destination: SocketAddr,
}

impl Endpoints {
    /// 換成（本機、遠端）：送出的封包來源是本機，收到的封包目的是本機。
    pub fn local_remote(&self, outbound: bool) -> (SocketAddr, SocketAddr) {
        if outbound {
            (self.source, self.destination)
        } else {
            (self.destination, self.source)
        }
    }
}

/// 解析 IPv4／IPv6 封包。不是 IP、長度不夠回傳 None；
/// 沒有連接埠的協定（ICMP…）與非第一個分段，連接埠是 0。
pub fn parse(data: &[u8]) -> Option<Endpoints> {
    match data.first()? >> 4 {
        4 => parse_v4(data),
        6 => parse_v6(data),
        _ => None,
    }
}

fn parse_v4(data: &[u8]) -> Option<Endpoints> {
    if data.len() < 20 {
        return None;
    }
    let header = (data[0] & 0x0f) as usize * 4;
    if header < 20 || data.len() < header {
        return None;
    }
    let protocol = data[9];
    // 分段位移不是 0：後面不是 TCP／UDP 標頭，那幾個位元組不能當成連接埠。
    let fragment = u16::from_be_bytes([data[6], data[7]]) & 0x1fff;
    let (source_port, destination_port) = if fragment == 0 {
        ports(protocol, &data[header..])
    } else {
        (0, 0)
    };
    let address = |at: usize| {
        IpAddr::V4(Ipv4Addr::new(
            data[at],
            data[at + 1],
            data[at + 2],
            data[at + 3],
        ))
    };
    Some(Endpoints {
        protocol,
        source: SocketAddr::new(address(12), source_port),
        destination: SocketAddr::new(address(16), destination_port),
    })
}

fn parse_v6(data: &[u8]) -> Option<Endpoints> {
    if data.len() < 40 {
        return None;
    }
    let address = |at: usize| {
        let bytes: [u8; 16] = data[at..at + 16].try_into().expect("長度固定 16");
        IpAddr::V6(Ipv6Addr::from(bytes))
    };
    let mut protocol = data[6];
    let mut offset = 40;
    let mut fragmented = false;
    // 跳過延伸標頭（逐跳 0、路由 43、分段 44、目的地選項 60）；最多跳 8 個，免得被壞封包繞圈。
    for _ in 0..8 {
        if !matches!(protocol, 0 | 43 | 44 | 60) {
            break;
        }
        let Some(head) = data.get(offset..offset + 4) else {
            break;
        };
        let length = if protocol == 44 {
            fragmented = u16::from_be_bytes([head[2], head[3]]) & 0xfff8 != 0;
            8
        } else {
            (head[1] as usize + 1) * 8
        };
        protocol = head[0];
        offset += length;
        if fragmented {
            break;
        }
    }
    let (source_port, destination_port) = if fragmented {
        (0, 0)
    } else {
        ports(protocol, data.get(offset..).unwrap_or_default())
    };
    Some(Endpoints {
        protocol,
        source: SocketAddr::new(address(8), source_port),
        destination: SocketAddr::new(address(24), destination_port),
    })
}

fn ports(protocol: u8, rest: &[u8]) -> (u16, u16) {
    match (protocol, rest) {
        (TCP | UDP, [a, b, c, d, ..]) => {
            (u16::from_be_bytes([*a, *b]), u16::from_be_bytes([*c, *d]))
        }
        _ => (0, 0),
    }
}

/// 測試與開發預覽用：組一個最小的 IPv4 封包。
#[cfg(test)]
pub fn build_v4(protocol: u8, source: SocketAddr, destination: SocketAddr, len: usize) -> Vec<u8> {
    let mut data = vec![0u8; len.max(24)];
    data[0] = 0x45;
    let total = data.len() as u16;
    data[2..4].copy_from_slice(&total.to_be_bytes());
    data[9] = protocol;
    if let (IpAddr::V4(s), IpAddr::V4(d)) = (source.ip(), destination.ip()) {
        data[12..16].copy_from_slice(&s.octets());
        data[16..20].copy_from_slice(&d.octets());
    }
    data[20..22].copy_from_slice(&source.port().to_be_bytes());
    data[22..24].copy_from_slice(&destination.port().to_be_bytes());
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ipv4_tcp() {
        let (a, b) = (
            "192.168.1.10:50000".parse().unwrap(),
            "1.1.1.1:443".parse().unwrap(),
        );
        let parsed = parse(&build_v4(TCP, a, b, 60)).unwrap();
        assert_eq!(parsed.protocol, TCP);
        assert_eq!(parsed.local_remote(true), (a, b));
        assert_eq!(parsed.local_remote(false), (b, a));
    }

    #[test]
    fn later_fragments_have_no_ports() {
        let mut data = build_v4(
            UDP,
            "10.0.0.1:1000".parse().unwrap(),
            "10.0.0.2:2000".parse().unwrap(),
            100,
        );
        data[7] = 0x10;
        let parsed = parse(&data).unwrap();
        assert_eq!(parsed.source.port(), 0);
        assert_eq!(parsed.destination.port(), 0);
    }

    #[test]
    fn walks_ipv6_extension_headers() {
        let mut data = vec![0u8; 40 + 8 + 8];
        data[0] = 0x60;
        data[6] = 60; // 目的地選項
        data[23] = 1; // ::1
        data[39] = 2; // ::2
        data[40] = UDP;
        data[41] = 0; // 8 個位元組
        data[48..50].copy_from_slice(&5000u16.to_be_bytes());
        data[50..52].copy_from_slice(&443u16.to_be_bytes());
        let parsed = parse(&data).unwrap();
        assert_eq!(parsed.protocol, UDP);
        assert_eq!(parsed.source, "[::1]:5000".parse().unwrap());
        assert_eq!(parsed.destination, "[::2]:443".parse().unwrap());
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[0x45, 0, 0]), None);
        assert_eq!(parse(&[0x60; 20]), None);
        assert_eq!(parse(&[0xff; 60]), None);
        // IHL 小於 5 或超過封包長度。
        let mut data = vec![0u8; 24];
        data[0] = 0x44;
        assert_eq!(parse(&data), None);
        data[0] = 0x4f;
        assert_eq!(parse(&data), None);
        // 標頭後面沒有內容：有位址、沒有連接埠。
        let mut short = vec![0u8; 20];
        short[0] = 0x45;
        short[9] = TCP;
        assert_eq!(parse(&short).unwrap().source.port(), 0);
    }
}
