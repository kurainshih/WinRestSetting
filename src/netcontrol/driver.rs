//! WinDivert 驅動檔的取得與驗證。
//!
//! 限速與斷網靠 WinDivert（<https://github.com/basil00/WinDivert>，LGPLv3／GPLv2）。
//! 我們不把它包進 exe、也不放進 release：有些防毒軟體把 WinDivert 當成風險軟體，
//! 包進來的話整個 WinRestSetting.exe 可能一起被隔離，連音量、亮度都不能用。
//! 改成使用者第一次按「開始」時，才從 WinDivert 官方的 GitHub release 下載。
//!
//! - 下載由一般權限的主程式做，存在 `%LOCALAPPDATA%\WinRestSetting\`。
//!   不能連 GitHub 的電腦，可以自己把 zip 放到那裡，或放在 exe 旁邊。
//! - 提權的 helper 只收 SHA-256 跟下面寫死的值一樣的 zip，解出兩個檔案放到
//!   `%ProgramFiles%\WinRestSetting\WinDivert-2.2.2\`（只有管理員能改），再從那裡載入。
//!   所以就算暫存的 zip 被別的程式換掉，也不會用管理員權限載入不明的 DLL。

use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub const ZIP_NAME: &str = "WinDivert-2.2.2-A.zip";
const ZIP_HOST: &str = "github.com";
const ZIP_PATH: &str = "/basil00/WinDivert/releases/download/v2.2.2/WinDivert-2.2.2-A.zip";
const ZIP_SHA256: &str = "63cb41763bb4b20f600b6de04e991a9c2be73279e317d4d82f237b150c5f3f15";

/// 要用到的檔案：（zip 裡的路徑、檔名、SHA-256）。
const FILES: [(&str, &str, &str); 2] = [
    (
        "WinDivert-2.2.2-A/x64/WinDivert.dll",
        DLL_NAME,
        "c1e060ee19444a259b2162f8af0f3fe8c4428a1c6f694dce20de194ac8d7d9a2",
    ),
    (
        "WinDivert-2.2.2-A/x64/WinDivert64.sys",
        "WinDivert64.sys",
        "8da085332782708d8767bcace5327a6ec7283c17cfb85e40b03cd2323a90ddc2",
    ),
];
pub const DLL_NAME: &str = "WinDivert.dll";

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn file_matches(path: &Path, expected: &str) -> bool {
    std::fs::read(path).is_ok_and(|bytes| sha256_hex(&bytes) == expected)
}

/// `dir` 裡的兩個檔案都在、而且內容正確。
pub fn installed_in(dir: &Path) -> bool {
    FILES
        .iter()
        .all(|(_, name, hash)| file_matches(&dir.join(name), hash))
}

/// 驅動要安裝到哪裡（只有管理員能寫的資料夾）。
#[cfg(windows)]
pub fn install_dir() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // 不讀 %ProgramFiles% 環境變數：環境變數可以被一般權限的程式改掉。
    let base = unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.0 as *const _));
        text.ok()?
    };
    Some(
        PathBuf::from(base)
            .join("WinRestSetting")
            .join("WinDivert-2.2.2"),
    )
}

/// 下載回來的 zip 放哪裡。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn cache_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("WinRestSetting")
        .join(ZIP_NAME)
}

/// 找一份內容正確的 zip：先看 exe 旁邊，再看下載暫存。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn find_zip() -> Option<PathBuf> {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(ZIP_NAME)));
    beside
        .into_iter()
        .chain([cache_path()])
        .find(|path| file_matches(path, ZIP_SHA256))
}

/// 從官方 release 下載 zip，驗證後存進暫存資料夾。
#[cfg(windows)]
pub fn download() -> Result<PathBuf, String> {
    let bytes = crate::http::get(ZIP_HOST, ZIP_PATH, 4 * 1024 * 1024, |_| true)
        .map_err(|e| format!("下載 WinDivert 失敗：{e}"))?;
    if sha256_hex(&bytes) != ZIP_SHA256 {
        return Err("下載的 WinDivert 內容不對（檢查碼不符），沒有使用。".to_string());
    }
    let path = cache_path();
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, &bytes)
    };
    write().map_err(|e| format!("儲存 WinDivert 失敗：{e}"))?;
    Ok(path)
}

/// 從 zip 安裝到 `dir`（在提權的 helper 裡執行）。已經裝好就不動。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn install(zip: Option<&Path>, dir: &Path) -> Result<(), String> {
    if installed_in(dir) {
        return Ok(());
    }
    let zip = zip.ok_or("找不到 WinDivert 驅動檔。")?;
    let bytes = std::fs::read(zip).map_err(|e| format!("讀取 WinDivert 壓縮檔失敗：{e}"))?;
    // 驗證的跟解壓縮的是同一份記憶體，中途檔案被換掉也沒用。
    if sha256_hex(&bytes) != ZIP_SHA256 {
        return Err("WinDivert 壓縮檔的檢查碼不符，沒有使用。".to_string());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("建立驅動資料夾失敗：{e}"))?;
    for (entry, name, hash) in FILES {
        let path = dir.join(name);
        if file_matches(&path, hash) {
            continue;
        }
        let content = unzip(&bytes, entry).ok_or("WinDivert 壓縮檔的格式不對。")?;
        std::fs::write(&path, content).map_err(|e| format!("寫入 {name} 失敗：{e}"))?;
    }
    if installed_in(dir) {
        Ok(())
    } else {
        // 剛寫好就不見或被改：多半是防毒軟體隔離了。
        Err("WinDivert 驅動檔寫入後就被移除，可能被防毒軟體隔離了。".to_string())
    }
}

/// 從 zip 取出一個檔案。只支援「儲存」與 deflate，也不處理 zip64：
/// 我們只會拿它開一個內容固定、已經驗證過檢查碼的檔案。
fn unzip(zip: &[u8], wanted: &str) -> Option<Vec<u8>> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(zip.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(zip.get(at..at + 4)?.try_into().ok()?));
    // 檔尾的「中央目錄結尾」記錄（最後面可能有註解，往前找）。
    let end = (0..=zip.len().checked_sub(22)?)
        .rev()
        .find(|&at| zip[at..].starts_with(b"PK\x05\x06"))?;
    let count = u16_at(end + 10)?;
    let mut at = u32_at(end + 16)? as usize;
    for _ in 0..count {
        if !zip.get(at..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let method = u16_at(at + 10)?;
        let packed = u32_at(at + 20)? as usize;
        let size = u32_at(at + 24)? as usize;
        let name_len = u16_at(at + 28)? as usize;
        let skip = u16_at(at + 30)? as usize + u16_at(at + 32)? as usize;
        let local = u32_at(at + 42)? as usize;
        let name = zip.get(at + 46..at + 46 + name_len)?;
        if name == wanted.as_bytes() {
            // 檔案內容前面還有一份區域標頭，長度跟中央目錄的可能不同。
            let start = local + 30 + u16_at(local + 26)? as usize + u16_at(local + 28)? as usize;
            let data = zip.get(start..start.checked_add(packed)?)?;
            return match method {
                0 => Some(data.to_vec()),
                8 => {
                    let mut out = Vec::with_capacity(size);
                    flate2::read::DeflateDecoder::new(data)
                        .take(size as u64)
                        .read_to_end(&mut out)
                        .ok()?;
                    (out.len() == size).then_some(out)
                }
                _ => None,
            };
        }
        at += 46 + name_len + skip;
    }
    None
}

/// 把 `WinDivertOpen` 的錯誤碼換成使用者能照做的說明。
/// 對照表參考 WinDivert 文件與 Throttle（MIT）的 `backend/diagnose.rs`。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn explain_open_error(code: u32) -> String {
    let reason = match code {
        2 => "找不到驅動檔。可能被防毒軟體移除，或電腦上有其他程式留下的舊 WinDivert 登記",
        5 => "Windows 拒絕載入驅動。可能被防毒軟體或公司的安全政策擋下",
        577 => "驅動的數位簽章沒有通過 Windows 檢查",
        654 => "另一個程式正在使用不同版本的 WinDivert，請先關閉它或重新開機",
        1257 | 1275 => "驅動被防毒軟體或 Windows 的安全設定封鎖",
        1753 => "Windows 的「基礎篩選引擎」服務沒有啟動",
        _ => return format!("無法啟動 WinDivert 驅動（錯誤碼 {code}）。"),
    };
    format!("{reason}（錯誤碼 {code}）。")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// 組一個小 zip：一個「儲存」、一個 deflate，區域標頭帶額外欄位、檔尾帶註解。
    fn sample_zip() -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, method, content) in [
            ("a/plain.txt", 0u16, b"hello".to_vec()),
            ("a/packed.bin", 8u16, vec![7u8; 5000]),
        ] {
            let data = if method == 8 {
                let mut encoder =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(&content).unwrap();
                encoder.finish().unwrap()
            } else {
                content.clone()
            };
            let offset = out.len() as u32;
            out.extend(b"PK\x03\x04");
            out.extend([0u8; 22]);
            out.extend((name.len() as u16).to_le_bytes());
            out.extend(3u16.to_le_bytes());
            out.extend(name.as_bytes());
            out.extend([1, 2, 3]);
            out.extend(&data);
            central.extend(b"PK\x01\x02");
            central.extend([0u8; 6]);
            central.extend(method.to_le_bytes());
            central.extend([0u8; 8]);
            central.extend((data.len() as u32).to_le_bytes());
            central.extend((content.len() as u32).to_le_bytes());
            central.extend((name.len() as u16).to_le_bytes());
            central.extend([0u8; 12]);
            central.extend(offset.to_le_bytes());
            central.extend(name.as_bytes());
        }
        let start = out.len() as u32;
        out.extend(&central);
        out.extend(b"PK\x05\x06");
        out.extend([0u8; 4]);
        out.extend(2u16.to_le_bytes());
        out.extend(2u16.to_le_bytes());
        out.extend((central.len() as u32).to_le_bytes());
        out.extend(start.to_le_bytes());
        out.extend(4u16.to_le_bytes());
        out.extend(b"note");
        out
    }

    #[test]
    fn unzip_reads_stored_and_deflated_files() {
        let zip = sample_zip();
        assert_eq!(unzip(&zip, "a/plain.txt").unwrap(), b"hello");
        assert_eq!(unzip(&zip, "a/packed.bin").unwrap(), vec![7u8; 5000]);
        assert_eq!(unzip(&zip, "a/missing"), None);
    }

    #[test]
    fn unzip_survives_truncated_input() {
        let zip = sample_zip();
        for len in 0..zip.len() {
            let _ = unzip(&zip[..len], "a/packed.bin");
        }
    }

    #[test]
    fn install_refuses_a_zip_with_the_wrong_hash() {
        let dir = std::env::temp_dir().join(format!("winrest-driver-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip = dir.join(ZIP_NAME);
        std::fs::write(&zip, sample_zip()).unwrap();
        let target = dir.join("out");
        assert!(install(Some(&zip), &target).unwrap_err().contains("檢查碼"));
        assert!(!target.exists());
        assert!(install(None, &target).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 用真正的官方 zip 測整條安裝流程（要先自己下載，CI 與一般測試會跳過）：
    /// `WINDIVERT_ZIP=/path/WinDivert-2.2.2-A.zip cargo test -- --ignored official_zip`
    #[test]
    #[ignore]
    fn official_zip_installs() {
        let zip = PathBuf::from(std::env::var_os("WINDIVERT_ZIP").expect("要設 WINDIVERT_ZIP"));
        let dir = std::env::temp_dir().join(format!("winrest-official-{}", std::process::id()));
        install(Some(&zip), &dir).unwrap();
        assert!(installed_in(&dir));
        // 檔案被動過：重新安裝會蓋回正確的內容。
        std::fs::write(dir.join(DLL_NAME), b"tampered").unwrap();
        assert!(!installed_in(&dir));
        install(Some(&zip), &dir).unwrap();
        assert!(installed_in(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 真的從 GitHub 下載一次（要網路）：`cargo test -- --ignored downloads`
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn downloads_the_official_zip() {
        let path = download().unwrap();
        assert!(file_matches(&path, ZIP_SHA256));
    }

    #[test]
    fn open_errors_are_explained() {
        assert!(explain_open_error(1275).contains("封鎖"));
        assert!(explain_open_error(5).contains("安全政策"));
        assert!(explain_open_error(9999).contains("9999"));
    }
}
