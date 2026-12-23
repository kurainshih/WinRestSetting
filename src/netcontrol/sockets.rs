//! 系統連線表：哪個程式開了哪些 TCP／UDP 連線（一般權限就能讀）。

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::PWSTR;

use super::SYSTEM;
use super::core::SocketRow;
use super::packet::{TCP, UDP};

const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;

/// PID → 執行檔完整路徑。0（閒置）與打不開的程序回傳 None，4 是系統核心。
pub fn process_path(pid: u32) -> Option<String> {
    match pid {
        0 => return None,
        4 => return Some(SYSTEM.to_string()),
        _ => {}
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = vec![0u16; 1024];
        let mut length = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
        (length > 0).then(|| String::from_utf16_lossy(&buffer[..length as usize]))
    }
}

/// 讀四張表（TCP／UDP × IPv4／IPv6）。任何一張讀不到就回傳 None，
/// 不完整的表不能拿來取代舊的。
pub fn read() -> Option<Vec<SocketRow>> {
    let tcp = |family| {
        fetch(|buffer, size| unsafe {
            GetExtendedTcpTable(buffer, size, false, family, TCP_TABLE_OWNER_PID_ALL, 0)
        })
    };
    let udp = |family| {
        fetch(|buffer, size| unsafe {
            GetExtendedUdpTable(buffer, size, false, family, UDP_TABLE_OWNER_PID, 0)
        })
    };
    let mut raw: Vec<(u8, SocketAddr, Option<SocketAddr>, u32)> = Vec::new();
    for row in rows::<MIB_TCPROW_OWNER_PID>(&tcp(AF_INET)?) {
        raw.push((
            TCP,
            v4(row.dwLocalAddr, row.dwLocalPort),
            Some(v4(row.dwRemoteAddr, row.dwRemotePort)),
            row.dwOwningPid,
        ));
    }
    for row in rows::<MIB_TCP6ROW_OWNER_PID>(&tcp(AF_INET6)?) {
        raw.push((
            TCP,
            v6(row.ucLocalAddr, row.dwLocalPort),
            Some(v6(row.ucRemoteAddr, row.dwRemotePort)),
            row.dwOwningPid,
        ));
    }
    for row in rows::<MIB_UDPROW_OWNER_PID>(&udp(AF_INET)?) {
        raw.push((
            UDP,
            v4(row.dwLocalAddr, row.dwLocalPort),
            None,
            row.dwOwningPid,
        ));
    }
    for row in rows::<MIB_UDP6ROW_OWNER_PID>(&udp(AF_INET6)?) {
        raw.push((
            UDP,
            v6(row.ucLocalAddr, row.dwLocalPort),
            None,
            row.dwOwningPid,
        ));
    }
    let mut paths: HashMap<u32, Option<String>> = HashMap::new();
    Some(
        raw.into_iter()
            .filter(|(_, local, _, _)| !local.ip().is_loopback())
            .filter_map(|(protocol, local, remote, pid)| {
                let path = paths
                    .entry(pid)
                    .or_insert_with(|| process_path(pid))
                    .clone()?;
                Some(SocketRow {
                    protocol,
                    local,
                    // 監聽中的 TCP 遠端是 0.0.0.0:0，不是連線。
                    remote: remote.filter(|r| r.port() != 0),
                    path,
                })
            })
            .collect(),
    )
}

/// 呼叫「先問大小、再拿資料」的 API；兩次呼叫之間表可能變大，重試幾次。
fn fetch(
    call: impl Fn(Option<*mut core::ffi::c_void>, *mut u32) -> u32,
) -> Option<(Vec<u64>, usize)> {
    let mut size = 0u32;
    call(None, &mut size);
    for _ in 0..5 {
        size += 4 * 1024;
        // 用 u64 配置，確保對齊。
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let status = call(Some(buffer.as_mut_ptr().cast()), &mut size);
        if status == NO_ERROR.0 {
            let bytes = buffer.len() * 8;
            return Some((buffer, bytes));
        }
        if status != ERROR_INSUFFICIENT_BUFFER.0 {
            return None;
        }
    }
    None
}

/// 表的格式都是：一個 u32 筆數，後面接著每一列（對齊 4）。
fn rows<T: Copy>((buffer, bytes): &(Vec<u64>, usize)) -> Vec<T> {
    let base = buffer.as_ptr().cast::<u8>();
    let capacity = (bytes - 4) / std::mem::size_of::<T>();
    // SAFETY: 緩衝區至少有 4 個位元組，由系統填好；筆數再夾一次，不會讀超過。
    unsafe {
        let count = (base.cast::<u32>().read() as usize).min(capacity);
        std::slice::from_raw_parts(base.add(4).cast::<T>(), count).to_vec()
    }
}

/// 埠是網路位元組順序，放在 u32 的低 16 位元。
fn port(raw: u32) -> u16 {
    u16::from_be(raw as u16)
}

fn v4(address: u32, raw_port: u32) -> SocketAddr {
    SocketAddr::new(
        IpAddr::V4(Ipv4Addr::from(address.to_ne_bytes())),
        port(raw_port),
    )
}

fn v6(address: [u8; 16], raw_port: u32) -> SocketAddr {
    SocketAddr::new(IpAddr::V6(Ipv6Addr::from(address)), port(raw_port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_network_order() {
        // 443 = 0x01BB，記憶體裡是 01 BB。
        assert_eq!(port(u32::from(443u16.to_be())), 443);
        assert_eq!(
            v4(u32::from_ne_bytes([1, 2, 3, 4]), u32::from(80u16.to_be())),
            "1.2.3.4:80".parse().unwrap()
        );
    }

    #[test]
    fn finds_our_own_udp_socket() {
        let socket = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        let table = read().expect("讀不到連線表");
        let row = table
            .iter()
            .find(|row| row.protocol == UDP && row.local.port() == port)
            .expect("找不到自己的 UDP 連線");
        let exe = std::env::current_exe().unwrap();
        assert!(row.path.eq_ignore_ascii_case(&exe.to_string_lossy()));
    }
}
