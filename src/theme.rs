//! 系統佈景主題偵測：工作列（系統）是淺色還是深色。
//!
//! 匣圖示與彈出視窗都跟著「系統」模式走（Windows 設定 → 個人化 → 色彩 →
//! 「選擇您的預設 Windows 模式」），跟 Windows 內建的音量／網路彈出視窗一致；
//! 讀 `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`
//! 的 `SystemUsesLightTheme`（1＝淺色）。讀不到時當成深色（Windows 預設值）。

/// 系統（工作列）是否使用淺色模式。
pub fn system_uses_light_theme() -> bool {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
            .and_then(|key| key.get_value::<u32, _>("SystemUsesLightTheme"))
            .map(|value| value == 1)
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}
