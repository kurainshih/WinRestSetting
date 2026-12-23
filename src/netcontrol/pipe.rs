//! 主程式（一般權限）與 helper（系統管理員）之間的具名管道。
//!
//! 主程式開管道、helper 連進來，兩邊都確認對方是誰：
//! - 管道名稱帶亂數、只准一個連線；主程式確認連進來的 PID 就是剛剛 UAC 啟動的那個。
//! - helper 確認管道的另一頭是同一個 exe，而且連線時不讓對方模擬自己的身分。
//!
//! 主程式結束（或當掉）時管道會斷，helper 就跟著結束，限制也就解除。

use std::fs::File;
use std::io::BufReader;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    ERROR_NO_DATA, ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING, GENERIC_READ, GENERIC_WRITE, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE,
    OPEN_EXISTING, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
    PIPE_NOWAIT, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    SetNamedPipeHandleState,
};
use windows::core::{Error, HSTRING};

use super::sockets::process_path;

const PREFIX: &str = r"\\.\pipe\WinRestSetting.net.";

/// 連上之後的讀寫兩端。協定是一問一答，兩端不會同時用（同步 handle 讀寫會互等）。
pub struct Connection {
    pub reader: BufReader<File>,
    pub writer: File,
}

impl Connection {
    fn new(handle: OwnedHandle) -> Result<Self, String> {
        let writer = File::from(handle);
        let reader = writer
            .try_clone()
            .map_err(|e| format!("建立連線失敗：{e}"))?;
        Ok(Self {
            reader: BufReader::new(reader),
            writer,
        })
    }
}

pub struct Server {
    pub name: String,
    handle: OwnedHandle,
}

impl Server {
    pub fn create() -> Result<Self, String> {
        let name = format!("{PREFIX}{}.{:016x}", std::process::id(), random());
        unsafe {
            // 先用 NOWAIT 等連線，才能同時注意 helper 是不是已經結束；連上後改回一般模式。
            let handle = CreateNamedPipeW(
                &HSTRING::from(name.as_str()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64 * 1024,
                64 * 1024,
                0,
                None,
            );
            if handle.is_invalid() {
                return Err(format!("建立連線管道失敗：{}", Error::from_thread()));
            }
            Ok(Self {
                name,
                handle: OwnedHandle::from_raw_handle(handle.0),
            })
        }
    }

    /// 等 helper（`pid`）連進來；`alive` 回傳 false（helper 已經結束）就放棄。
    pub fn accept(self, pid: u32, alive: impl Fn() -> bool) -> Result<Connection, String> {
        let handle = HANDLE(self.handle.as_raw_handle());
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let connected = match unsafe { ConnectNamedPipe(handle, None) } {
                Ok(()) => false,
                Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => true,
                // 連進來又馬上關掉了（helper 一啟動就失敗）：它留下的原因還讀得到。
                Err(e) if e.code() == ERROR_NO_DATA.to_hresult() => true,
                Err(e) if e.code() == ERROR_PIPE_LISTENING.to_hresult() => false,
                Err(e) => return Err(format!("等待控制程式連線失敗：{e}")),
            };
            if connected {
                break;
            }
            if !alive() {
                return Err("控制程式一啟動就結束了，可能被防毒軟體擋下。".to_string());
            }
            if Instant::now() > deadline {
                return Err("控制程式沒有回應。".to_string());
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        unsafe {
            let mut client = 0u32;
            GetNamedPipeClientProcessId(handle, &mut client)
                .map_err(|e| format!("確認控制程式失敗：{e}"))?;
            if client != pid {
                return Err("連進來的不是控制程式，已中斷。".to_string());
            }
            let mode = PIPE_READMODE_BYTE | PIPE_WAIT;
            SetNamedPipeHandleState(handle, Some(&mode), None, None)
                .map_err(|e| format!("設定連線管道失敗：{e}"))?;
        }
        Connection::new(self.handle)
    }
}

/// helper 端：連到主程式開的管道。
pub fn connect(name: &str) -> Result<Connection, String> {
    if !name.starts_with(PREFIX) {
        return Err("管道名稱不對。".to_string());
    }
    unsafe {
        let handle = CreateFileW(
            &HSTRING::from(name),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            // 只准對方查我們是誰，不准拿我們的管理員身分去做事。
            FILE_FLAGS_AND_ATTRIBUTES(SECURITY_SQOS_PRESENT.0 | SECURITY_IDENTIFICATION.0),
            None,
        )
        .map_err(|e| format!("連不上主程式：{e}"))?;
        let owned = OwnedHandle::from_raw_handle(handle.0);
        let mut server = 0u32;
        GetNamedPipeServerProcessId(handle, &mut server)
            .map_err(|e| format!("確認主程式失敗：{e}"))?;
        let own = process_path(std::process::id());
        if own.is_none() || !same_path(process_path(server), own) {
            return Err("管道另一頭不是 WinRestSetting。".to_string());
        }
        Connection::new(owned)
    }
}

fn same_path(a: Option<String>, b: Option<String>) -> bool {
    a.map(|p| p.to_lowercase()) == b.map(|p| p.to_lowercase())
}

/// 標準函式庫的雜湊種子來自系統亂數，夠讓別的程式猜不到名稱。
fn random() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, Write};

    #[test]
    fn both_ends_talk_over_the_pipe() {
        let server = Server::create().unwrap();
        let name = server.name.clone();
        let client = std::thread::spawn(move || {
            let mut connection = connect(&name).unwrap();
            let mut line = String::new();
            connection.reader.read_line(&mut line).unwrap();
            connection.writer.write_all(b"pong\n").unwrap();
            // 對方關掉之後，讀到結尾而不是卡住。
            let mut rest = String::new();
            let end = connection.reader.read_line(&mut rest);
            (line, end.unwrap_or(0))
        });
        let mut connection = server.accept(std::process::id(), || true).unwrap();
        connection.writer.write_all(b"ping\n").unwrap();
        let mut reply = String::new();
        connection.reader.read_line(&mut reply).unwrap();
        assert_eq!(reply, "pong\n");
        drop(connection);
        assert_eq!(client.join().unwrap(), ("ping\n".to_string(), 0));
    }

    #[test]
    fn a_helper_that_fails_at_once_can_still_say_why() {
        let server = Server::create().unwrap();
        let mut client = connect(&server.name).unwrap();
        client.writer.write_all(b"reason\n").unwrap();
        drop(client);
        let mut connection = server.accept(std::process::id(), || false).unwrap();
        let mut line = String::new();
        connection.reader.read_line(&mut line).unwrap();
        assert_eq!(line, "reason\n");
    }

    #[test]
    fn gives_up_when_the_helper_is_gone_and_rejects_strangers() {
        let server = Server::create().unwrap();
        assert!(server.accept(1, || false).is_err());
        let server = Server::create().unwrap();
        let client = connect(&server.name).unwrap();
        let wrong_pid = std::process::id() + 1;
        let error = server.accept(wrong_pid, || true).err().unwrap();
        assert!(error.contains("不是控制程式"), "{error}");
        drop(client);
        assert!(connect(r"\\.\pipe\something-else").is_err());
    }
}
