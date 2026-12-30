//! 用 WinHTTP 下載檔案（WinDivert 驅動、檢查與下載新版）。
//!
//! 走系統的 Proxy 設定與憑證檢查，只准 HTTPS；轉址由 WinHTTP 處理
//! （GitHub release 會轉到另一個網域），預設就不會從 HTTPS 轉到 HTTP。

#[cfg(windows)]
use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts,
};
#[cfg(windows)]
use windows::core::{HSTRING, PCWSTR, w};

/// 沒有拿到完整內容的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Error {
    /// 伺服器回了 200 以外的狀態碼。
    Status(u32),
    /// 內容超過 `limit`。
    TooLarge,
    /// `progress` 回傳 false。
    Cancelled,
    /// 連線問題，已經是可以給使用者看的句子。
    Network(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Status(code) => write!(f, "伺服器回應 {code}"),
            Self::TooLarge => f.write_str("檔案比預期的大"),
            Self::Cancelled => f.write_str("已取消"),
            Self::Network(reason) => f.write_str(reason),
        }
    }
}

#[cfg(windows)]
struct Handle(*mut core::ffi::c_void);

#[cfg(windows)]
impl Handle {
    fn new(raw: *mut core::ffi::c_void) -> Result<Self, Error> {
        if raw.is_null() {
            Err(describe(windows::core::Error::from_thread()))
        } else {
            Ok(Self(raw))
        }
    }
}

#[cfg(windows)]
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
fn describe(error: windows::core::Error) -> Error {
    Error::Network(match error.code().0 as u32 & 0xffff {
        12002 => "連線逾時".to_string(),
        12007 => "找不到主機，請確認網路連線".to_string(),
        12029 | 12030 => "連不上伺服器，請確認網路連線".to_string(),
        12175 => "安全連線失敗（憑證檢查沒有通過）".to_string(),
        code => format!("網路錯誤 {code}"),
    })
}

/// `GET https://{host}{path}`，最多讀 `limit` 個位元組。
/// 每收到一段就用目前收到的位元組數呼叫 `progress`，它回傳 false 就取消。
#[cfg(windows)]
pub fn get(
    host: &str,
    path: &str,
    limit: usize,
    mut progress: impl FnMut(usize) -> bool,
) -> Result<Vec<u8>, Error> {
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("WinRestSetting"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000).map_err(describe)?;
        let connection = Handle::new(WinHttpConnect(
            session.0,
            &HSTRING::from(host),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(describe)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(describe)?;
        let mut status = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(describe)?;
        if status != 200 {
            return Err(Error::Status(status));
        }
        let mut body = Vec::new();
        let mut buffer = [0u8; 16 * 1024];
        loop {
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut read,
            )
            .map_err(describe)?;
            if read == 0 {
                return Ok(body);
            }
            body.extend_from_slice(&buffer[..read as usize]);
            if body.len() > limit {
                return Err(Error::TooLarge);
            }
            if !progress(body.len()) {
                return Err(Error::Cancelled);
            }
        }
    }
}

/// 其他平台（開發預覽）不連網路。
#[cfg(not(windows))]
pub fn get(
    _host: &str,
    _path: &str,
    _limit: usize,
    _progress: impl FnMut(usize) -> bool,
) -> Result<Vec<u8>, Error> {
    Err(Error::Network("僅支援 Windows".to_string()))
}
