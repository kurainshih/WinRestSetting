//! 啟動外部命令（schtasks、powercfg、DISM、netsh…）。
//!
//! release 版是 GUI 子系統（沒有主控台），直接 `Command::new` 跑主控台程式時，
//! Windows 會替每個子程序開一個新的主控台視窗，畫面會一直閃黑框。這裡在
//! 「自己沒有主控台」時加上 `CREATE_NO_WINDOW`；`--tool` 提權模式有主控台
//! （`AllocConsole`），子程序照常沿用它，進度看得到。

use std::ffi::OsStr;
use std::process::Command;

/// 建立一個不會跳出黑色主控台視窗的 `Command`。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn command(program: impl AsRef<OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let has_console =
            !unsafe { windows::Win32::System::Console::GetConsoleWindow() }.is_invalid();
        if !has_console {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
    }
    cmd
}

/// 把主控台程式（schtasks、powercfg、DISM、netsh、sfc…）的輸出轉成字串。
///
/// 這些程式輸出到管線時用的是主控台的 OEM 字碼頁（繁中 Windows 是 CP950），
/// 不是 UTF-8；直接 `from_utf8_lossy` 會把中文變成一堆 `�`，靠中文關鍵字判斷的
/// 解析就全部失效。這裡先試 UTF-8（ASCII 或少數改成 UTF-8 的程式），不是合法
/// UTF-8 再照 OEM 字碼頁解碼；`sfc` 之類輸出 UTF-16 的也認得出來。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn decode_output(bytes: &[u8]) -> String {
    if let Some(text) = decode_utf16le(bytes) {
        return text;
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    #[cfg(windows)]
    {
        if let Some(text) = decode_oem(bytes) {
            return text;
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// UTF-16LE（有 BOM，或每隔一個位元組是 0 的 ASCII 文字）。
fn decode_utf16le(bytes: &[u8]) -> Option<String> {
    let body = if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        rest
    } else {
        // 沒有 BOM：至少要有幾個字，而且奇數位置幾乎都是 0 才當成 UTF-16。
        if bytes.len() < 4 || !bytes.len().is_multiple_of(2) {
            return None;
        }
        let pairs = bytes.len() / 2;
        let zero_high = bytes.chunks_exact(2).filter(|c| c[1] == 0).count();
        if zero_high * 10 < pairs * 9 {
            return None;
        }
        bytes
    };
    let units: Vec<u16> = body
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some(String::from_utf16_lossy(&units))
}

#[cfg(windows)]
fn decode_oem(bytes: &[u8]) -> Option<String> {
    use windows::Win32::Globalization::{
        CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar,
    };
    if bytes.is_empty() {
        return Some(String::new());
    }
    // 子程序沿用我們的主控台時，用主控台目前的字碼頁；沒有主控台就是系統 OEM 字碼頁。
    let console_cp = unsafe { windows::Win32::System::Console::GetConsoleOutputCP() };
    let code_page = if console_cp != 0 {
        console_cp
    } else {
        CP_OEMCP
    };
    unsafe {
        let len = MultiByteToWideChar(code_page, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, None);
        if len <= 0 {
            return None;
        }
        let mut wide = vec![0u16; len as usize];
        let written = MultiByteToWideChar(
            code_page,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            bytes,
            Some(&mut wide),
        );
        if written <= 0 {
            return None;
        }
        wide.truncate(written as usize);
        Some(String::from_utf16_lossy(&wide))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_output_handles_utf8_and_utf16() {
        assert_eq!(decode_output(b"Ready\r\n"), "Ready\r\n");
        assert_eq!(decode_output("已停用".as_bytes()), "已停用");
        let utf16: Vec<u8> = "Verification 100%"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(decode_output(&utf16), "Verification 100%");
        let mut with_bom = vec![0xFF, 0xFE];
        with_bom.extend("完成".encode_utf16().flat_map(|u| u.to_le_bytes()));
        assert_eq!(decode_output(&with_bom), "完成");
    }
}
