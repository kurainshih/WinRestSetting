# WinRestSetting

純 Rust 的 Windows 設定工具，一個程式同時處理音量與螢幕亮度。

- **音量**：逐程式音量與主音量，參考 [EarTrumpet](https://github.com/File-New-Project/EarTrumpet)，用 Windows Core Audio API（`IAudioSessionManager2` / `ISimpleAudioVolume` / `IAudioEndpointVolume`）整個以 Rust 重寫。
- **螢幕**：逐螢幕亮度，參考 [Twinkle Tray](https://github.com/xanderfrangos/twinkle-tray)，外接螢幕用 DDC/CI（VCP `0x10`），筆電內建螢幕用 WMI（`WmiMonitorBrightness` / `WmiSetBrightness`），整個以 Rust 重寫。
- **UI**：[GPUI 0.3](https://github.com/zed-industries/gpui)（Zed 的 UI 框架，2026-12-09 獨立發版，Windows 列為 first-class）。
- **系統匣**：關閉主視窗後程式常駐系統匣，點匣圖示或右鍵選單操作；支援開機啟動（HKCU Run 登錄機碼）與全域快捷鍵（Ctrl+Alt+↑/↓ 音量、Ctrl+Alt+M 靜音、Ctrl+Alt+Shift+↑/↓ 亮度）。
- **細部設定**：「設定」分頁可調逐程式預設音量／靜音／步進、逐螢幕亮度上下限／步進；支援音量正規化（依峰值自動微調）與亮度排程（依時間自動調暗，支援跨夜）。

> 注意：GPUI 仍是 pre-1.0，API 可能在版本間 breaking change。本專案釘選 `gpui = 0.3.0`。

## 需求

- Windows 10 / 11（x64）
- Rust 最新 stable（本專案以 Rust 1.100 開發，`edition = "2024"`）

## 執行

```powershell
cargo run --release
```

第一次啟動會開一個 760×600 的視窗，兩個分頁：

| 分頁 | 功能 |
| --- | --- |
| 音量 | 主音量、逐程式音量、靜音切換；拖曳滑桿調整，− / ＋ 以 5% 微調 |
| 螢幕亮度 | 逐螢幕亮度；拖曳滑桿調整，− / ＋ 以 5% 微調 |

設定會存在 `%APPDATA%\WinRestSetting\settings.json`，啟動時會自動套用上次的音量與亮度。

關閉主視窗不會結束程式，程式會常駐在系統匣；點一下匣圖示可再顯示主視窗，右鍵選單有音量／亮度／靜音／開機啟動／離開。要完全結束請用匣選單「離開」。

## 架構

```
src/
├── main.rs            # GPUI 進入點：開窗、掛 RootView
├── ui.rs              # GPUI 介面：分頁、音量列、亮度列、狀態列
├── audio.rs           # 音量 trait：AudioController（平台分派）
├── audio/
│   ├── windows.rs     # Core Audio 實作
│   └── stub.rs        # 非 Windows 範例資料（供 UI 開發、編譯檢查）
├── display.rs         # 亮度 trait：DisplayController（平台分派）
├── display/
│   ├── windows.rs     # DDC/CI ＋ WMI 分派
│   ├── wmi.rs         # WMI 內建螢幕亮度（WmiMonitorBrightness）
│   └── stub.rs        # 非 Windows 範例資料
├── settings.rs        # 設定持久化（JSON，原子寫入）
├── startup.rs         # 開機啟動（HKCU Run 登錄機碼）
├── normalize.rs       # 音量正規化（一鍵＋依峰值自動微調）
├── schedule.rs        # 亮度排程（依時間自動調暗，支援跨夜）
└── tray.rs            # 系統匣＋全域快捷鍵＋背景引擎（正規化／排程 tick）
```

平台相關程式碼全部用 `#[cfg(windows)]` 隔離，非 Windows 平台用 stub 取代，
所以 `cargo check` 在 Linux 上也能跑，`cargo check --target x86_64-pc-windows-msvc`
會檢查真正的 Windows 實作。

## 已知限制（v0.4）

- **正規化只看峰值**：自動正規化依瞬時峰值微調，不是真正的響度（LUFS）量測；安靜段落多的程式可能被拉得比較大聲。
- **排程只在進入時段時套用**：時段內手動調整不會被覆寫，要等下一個時段切換；離開所有時段時亮度維持手動值，不會自動恢復。
- **新程式的預設設定在下次重新整理時才套用**：程式開始發聲後，要等一次重新整理（手動按「重新整理」，或匣執行緒每秒的背景 tick 觸發）才會套用預設音量／靜音。

## 已知限制（v0.3，仍適用）

- **系統匣圖示是程式內畫的簡易喇叭圖**，還沒有正式設計的 icon。
- **全域快捷鍵可能衝突**：部分 Intel 內顯驅動佔用 Ctrl+Alt+方向鍵做螢幕旋轉，註冊失敗時狀態列會提示；自訂快捷鍵排入 v0.4。
- **視窗隱藏走 Win32 `ShowWindow`**，用視窗標題找 HWND；GPUI 0.3 尚未提供官方的視窗隱藏 API。
- 沒有開機啟動以外的常駐設定（例如開機時不顯示主視窗），排入 v0.4。

## 已知限制（v0.2，仍適用）

- **工作階段以 process id 識別**：同一 process 開多個音訊工作階段時，v0.2 會視為同一筆。
- **WMI 螢幕配對是啟發式**：WMI 沒有可靠的 HMONITOR 對應方式，第 N 台不支援 DDC 的螢幕對應第 N 個 WMI 亮度執行個體；極少數多內建螢幕或 InstanceName 不規則的機器可能對錯螢幕。
- **拖曳時指標移出視窗**：滑桿拖曳中如果指標移出視窗，放開後可能要再點一下才結束拖曳狀態。
- 沒有系統匣（tray）常駐、沒有開機啟動、沒有全域快捷鍵，這些都在路線圖。

## 路線圖

- v0.5：自訂全域快捷鍵、開機時不顯示主視窗、托盤音量快速調整

## 開發

```powershell
# Windows 實作型別檢查：需在 Windows 上跑（或裝好 llvm-rc 的機器），
# 因為 GPUI 的 windows-manifest build script 要編譯 Windows manifest，
# 在 Linux 交叉編譯環境會因找不到 llvm-rc 而失敗。
# 這是環境限制，不是程式錯誤；CI 的 windows job 跑在 windows-latest 上。
cargo check --target x86_64-pc-windows-msvc

# 本機檢查 + 格式化 + Clippy
cargo check
cargo fmt --check
cargo clippy --all-targets
```

CI（`.github/workflows/ci.yml`）分兩個 job：Linux 跑 `cargo check`、fmt、Clippy；
Windows（`windows-latest`）跑 Windows target 的 `cargo check` 與 Clippy。

## 授權

MIT，見 [LICENSE](LICENSE)。
