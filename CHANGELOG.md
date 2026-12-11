# Changelog

## v0.2.0 — 2026-12-11

- **拖曳滑桿**：音量與亮度都可以用滑鼠拖曳調整（點擊軌道跳到該位置、拖曳即時調整、放開才寫入設定檔）；− / ＋ 按鈕保留為 5% 微調。
- **筆電內建螢幕 WMI 亮度**：DDC/CI 讀不到的螢幕改走 WMI `WmiMonitorBrightness` / `WmiSetBrightness`（`root\WMI`），筆電內建螢幕現在可以調亮度了。WMI 與 DDC 螢幕的配對以列舉順序對應。
- **啟動時套用上次設定**：主音量、程式音量（改以 process 名稱記錄，v0.1 的 process id key 會被濾掉）、螢幕亮度都會在啟動時寫回系統；程式沒在跑就跳過，狀態列會顯示套用了幾項。
- 設定檔格式不變（`%APPDATA%\WinRestSetting\settings.json`），v0.1 的設定檔可直接沿用。

## v0.1.0 — 2026-12-11

- 首版：逐程式音量（EarTrumpet 風格，Core Audio）、逐螢幕亮度（Twinkle Tray 風格，DDC/CI）、GPUI 0.3 介面。
- 以 − / ＋ 按鈕步進調整（音量 ±5%、亮度 ±5%），設定只存取、不自動套用。
