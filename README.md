# WinRestSetting

純 Rust 的 Windows 設定工具：逐程式音量、逐螢幕亮度，加上系統最佳化／自訂開關。

- **音量**：逐程式音量與主音量，參考 [EarTrumpet](https://github.com/File-New-Project/EarTrumpet)，用 Windows Core Audio API（`IAudioSessionManager2` / `ISimpleAudioVolume` / `IAudioEndpointVolume`）整個以 Rust 重寫。
- **螢幕**：逐螢幕亮度，參考 [Twinkle Tray](https://github.com/xanderfrangos/twinkle-tray)，外接螢幕用 DDC/CI（VCP `0x10`），筆電內建螢幕用 WMI（`WmiMonitorBrightness` / `WmiSetBrightness`），整個以 Rust 重寫。
- **UI**：[GPUI 0.3](https://github.com/zed-industries/gpui)（Zed 的 UI 框架，2026-12-09 獨立發版，Windows 列為 first-class）。
- **系統匣**：關閉主視窗後程式常駐系統匣，點匣圖示或右鍵選單操作；支援開機啟動（HKCU Run 登錄機碼）與全域快捷鍵（Ctrl+Alt+↑/↓ 音量、Ctrl+Alt+M 靜音、Ctrl+Alt+Shift+↑/↓ 亮度）。
- **細部設定**：「設定」分頁可調逐程式預設音量／靜音／步進、逐螢幕亮度上下限／步進；支援音量正規化（依峰值自動微調）與亮度排程（依時間自動調暗，支援跨夜）。
- **裝置電量**：「裝置電量」分頁顯示無線滑鼠／鍵盤／耳機／手把電量（藍牙裝置屬性、XInput、HID 標準電量 usage 三條通用路徑），背景每 60 秒檢查，低電量跳氣球通知；可調門檻、可隱藏裝置。參考 [BatteryHub](https://github.com/krisgfx9/Wireless-Device-Battery-Monitor) 的功能構想，程式碼 clean-room 重寫（對方是 GPL-3.0，不翻譯其原始碼）。
- **工具**：「工具」分頁的一鍵動作：建立系統還原點、DNS 切換（Cloudflare／Google／Quad9／AdGuard 等預設＋自動取得）、Windows 選用功能開關（.NET 3.5、Hyper-V、沙箱、WSL 等，DISM）、修復工具（DISM／SFC／網路重設／Windows Update 重設）、OneDrive 移除。需管理員的工具走 UAC 提權在主控台視窗執行，破壞性工具要按兩次確認。
- **最佳化／自訂**：「最佳化」分頁收錄參考 [optimizerDuck](https://github.com/itsfatduck/optimizerDuck) 與 [winutil](https://github.com/ChrisTitusTech/winutil) 的系統設定，全部以 Rust 重寫：自訂 47 項（桌面、喜好設定、遊戲、系統功能）＋最佳化 81 項（AI、隱私、效能、電源、顯示卡、臃腫軟體等，Safe／Moderate／Risky 三級）；一次性套用，第一次套用前會備份舊值到 `revert.json`，可一鍵還原；需管理員權限的項目走 UAC 提權。完整對照清單與分批計畫見 [docs/optimizer-plan.md](docs/optimizer-plan.md)。

> 注意：GPUI 仍是 pre-1.0，API 可能在版本間 breaking change。本專案釘選 `gpui = 0.3.0`。

## 需求

- Windows 10 / 11（x64）
- Rust 最新 stable（本專案以 Rust 1.100 開發，`edition = "2024"`）

## 執行

```powershell
cargo run --release
```

第一次啟動會開一個 760×600 的視窗，四個分頁：

| 分頁 | 功能 |
| --- | --- |
| 音量 | 主音量、逐程式音量、靜音切換；拖曳滑桿調整，− / ＋ 以 5% 微調 |
| 螢幕亮度 | 逐螢幕亮度；拖曳滑桿調整，− / ＋ 以 5% 微調 |
| 設定 | 逐程式／逐螢幕細部設定、音量正規化、亮度排程 |
| 最佳化 | 自訂 47 項＋最佳化 81 項；開關點一下切換，下拉點一下換下一個選項 |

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
├── optimize.rs        # 最佳化／自訂引擎：狀態偵測、套用／還原（revert.json）、服務／排程／電源計畫／裝置列舉
├── opt_customize.rs   # 自訂設定表（47 項）
├── opt_table.rs       # 最佳化設定表（81 項）
├── usbpower.rs        # USB 省電（WMI MSPower_DeviceEnable，USB root hub）
├── battery.rs         # 裝置電量監控（藍牙屬性／XInput／HID 通用電量）
├── notify.rs          # 系統匣氣球通知（低電量提醒）
├── tools.rs           # 工具類：還原點／DNS／Windows 功能／修復／OneDrive 移除
├── elevate.rs         # 提權 helper：UAC 提權重啟自己執行管理員操作
└── tray.rs            # 系統匣＋全域快捷鍵＋背景引擎（正規化／排程 tick）
```

平台相關程式碼全部用 `#[cfg(windows)]` 隔離，非 Windows 平台用 stub 取代，
所以 `cargo check` 在 Linux 上也能跑，`cargo check --target x86_64-pc-windows-msvc`
會檢查真正的 Windows 實作。

## 已知限制（v0.9）

- **工具類是一鍵動作、沒有還原備份**：DNS 切換可改回自動取得；Windows 功能可再切換；網路重設與 Windows Update 重設不可逆（舊快取改名為 `.old` 保留）；OneDrive 移除後要用 winget 裝回。
- **Windows 功能狀態靠 DISM 查詢**（背景載入，約數秒）；啟用／停用部分功能需重新開機。
- **DNS 切換寫入所有有 IP 的網卡介面**（IPv4＋IPv6），不分有線無線。

## 已知限制（v0.8，仍適用）

- **裝置電量目前只有通用路徑**：藍牙裝置（Windows 裝置屬性）、Xbox 手把（XInput 粗略等級換算）、支援標準 HID 電量 usage 的裝置。Logitech／Razer 等走廠商專屬協定的滑鼠鍵盤還讀不到，之後版本再補；充電狀態通用路徑多半讀不到，不會顯示。
- **低電量通知走氣球通知**：同一台裝置只通知一次，充回門檻 +5% 以上後才會再通知。

## 已知限制（v0.7，仍適用）

- **提權項目很多**：第 2 批 16 項中有 11 項需管理員權限（HKLM／HKU），最佳化幾乎全部需提權；點下去會彈 UAC，確認後才套用；完成後請按「重新整理」看最新狀態。
- **高風險項目套用前要按兩次確認**：第一次點按鈕進入確認狀態（按鈕變紅顯示「確認套用？」），再按一次才真的套用；關閉是還原舊值，不需確認。
- **部分設定需重開機／重新登入／重開檔案總管才生效**：例如 HAGS、GPU 登錄、傳統右鍵選單、工作列對齊；每列有標示需重開機或重新登入的項目。
- **Windows 大更新可能把最佳化設定洗回預設值**：還原備份只還原套用前的舊值，不會在更新後自動重套。
- **USB 省電走未公開的 WMI 類別**（`root\WMI` 的 `MSPower_DeviceEnable`，只處理 USB root hub）：部分裝置可能拒絕寫入，套用結果會顯示改了幾台、哪幾台失敗。
- **GPU 項目只在偵測到該廠顯示卡時顯示**（依 MatchingDeviceId 的 VEN 代碼判斷）；高效能電源計畫是複製內建高效能計畫並改名啟用，不是 optimizerDuck 的 .pow 檔。
- **Teredo 停用還原後需重新開機才完全恢復**：套用時同時寫登錄值並執行 `netsh` 立即停用；還原只還原登錄值，Teredo 介面要重開機才會回來。
- **保留儲存空間狀態靠 DISM 查詢判斷**（輸出是本地化的，同時認英文與繁中關鍵字）；大版本更新前建議先把保留儲存空間開啟。
- **休眠「全關」狀態靠休眠檔案是否存在判斷**（系統磁碟根目錄的 hiberfil.sys）；排程工作狀態以一次 `schtasks /Query` 查詢全部工作後快取，套用後會同步更新快取。

## 已知限制（v0.4）

- **正規化只看峰值**：自動正規化依瞬時峰值微調，不是真正的響度（LUFS）量測；安靜段落多的程式可能被拉得比較大聲。
- **排程只在進入時段時套用**：時段內手動調整不會被覆寫，要等下一個時段切換；離開所有時段時亮度維持手動值，不會自動恢復。
- **新程式的預設設定在下次重新整理時才套用**：程式開始發聲後，要等一次重新整理（手動按「重新整理」，或背景正規化／排程有調整時自動觸發）才會套用預設音量／靜音。

## 已知限制（v0.3，仍適用）

- **系統匣圖示是程式內畫的簡易喇叭圖**，還沒有正式設計的 icon。
- **全域快捷鍵可能衝突**：部分 Intel 內顯驅動佔用 Ctrl+Alt+方向鍵做螢幕旋轉，註冊失敗時狀態列會提示；自訂快捷鍵排入後續版本。
- **視窗隱藏走 Win32 `ShowWindow`**，用視窗標題找 HWND；GPUI 0.3 尚未提供官方的視窗隱藏 API。
- 沒有開機啟動以外的常駐設定（例如開機時不顯示主視窗），排入後續版本。

## 已知限制（v0.2，仍適用）

- **工作階段以 process 名稱識別**（v0.4 起，v0.1 的 process id 已改掉）：同一 process 開多個音訊工作階段時，視為同一筆。
- **WMI 螢幕配對是啟發式**：WMI 沒有可靠的 HMONITOR 對應方式，第 N 台不支援 DDC 的螢幕對應第 N 個 WMI 亮度執行個體；極少數多內建螢幕或 InstanceName 不規則的機器可能對錯螢幕。
- **拖曳時指標移出視窗**：滑桿拖曳中如果指標移出視窗，放開後可能要再點一下才結束拖曳狀態。

## 路線圖

- v0.9（本版）：工具分頁（系統還原點、DNS 切換、Windows 選用功能、修復工具、OneDrive 移除）
- 之後：裝置電量廠商協定（Logitech／Razer／SteelSeries 等）、WinRT BLE 直讀
- 之後：自訂全域快捷鍵、開機時不顯示主視窗、托盤音量快速調整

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

Release workflow 已在 repo 裡（`.github/workflows/release.yml`，手動觸發、輸入 tag 就會在 `windows-latest` 上編 exe 並建立 GitHub Release）。CI 設定檔 `.github/workflows/ci.yml` 則只有本機有（GitHub App 沒有寫 workflow 檔案的權限，需自行從 GitHub 網頁上傳）；上傳後 CI 分兩個 job：Linux 跑 `cargo check`、fmt、Clippy；Windows（`windows-latest`）跑 Windows target 的 `cargo check` 與 Clippy。

## 授權

MIT，見 [LICENSE](LICENSE)。
