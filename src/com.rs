//! COM 初始化。
//!
//! COM 是「每條執行緒」各自初始化的：之前各模組用一個行程層級的 `Once`
//! 包住 `CoInitializeEx`，結果只有第一條呼叫到的執行緒有初始化，其他執行緒
//! （匣執行緒、背景載入、亮度寫入、正規化…）呼叫 Core Audio／WMI 時可能拿到
//! `CO_E_NOTINITIALIZED`。這裡改成每條執行緒第一次用到時初始化一次（MTA），
//! `CoInitializeSecurity`（WMI 需要）則整個行程只設定一次。
//!
//! 已經被初始化成 STA 的執行緒（例如 GPUI 主執行緒）呼叫 `CoInitializeEx`
//! 會回 `RPC_E_CHANGED_MODE`，執行緒維持原本的模式，照樣可以用 COM，所以忽略。

/// 確保目前執行緒已初始化 COM；可以重複呼叫，成本只有一次 thread-local 讀取。
#[cfg(windows)]
pub fn ensure() {
    use std::cell::Cell;
    use std::sync::Once;
    use windows::Win32::System::Com::{
        COINIT_MULTITHREADED, CoInitializeEx, CoInitializeSecurity, EOAC_NONE,
        RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE,
    };

    thread_local! {
        static INITIALIZED: Cell<bool> = const { Cell::new(false) };
    }
    static SECURITY: Once = Once::new();

    INITIALIZED.with(|done| {
        if done.get() {
            return;
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        done.set(true);
    });
    SECURITY.call_once(|| unsafe {
        // WMI 要求先設定 COM 安全層；整個行程只能設定一次，已被設定（RPC_E_TOO_LATE）
        // 就略過，個別連線還會用 CoSetProxyBlanket 設定。
        let _ = CoInitializeSecurity(
            None,
            -1,
            None,
            None,
            RPC_C_AUTHN_LEVEL_DEFAULT,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
            None,
        );
    });
}

/// 非 Windows 平台沒有 COM，什麼都不做。
#[cfg(not(windows))]
#[allow(dead_code)]
pub fn ensure() {}
