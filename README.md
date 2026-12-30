# WinRestSetting

純 Rust 的 Windows 設定工具：逐程式音量、逐螢幕亮度，加上系統最佳化／自訂開關。

- **音量**：逐程式音量與主音量，參考 [EarTrumpet](https://github.com/File-New-Project/EarTrumpet)，用 Windows Core Audio API（`IAudioSessionManager2` / `ISimpleAudioVolume` / `IAudioEndpointVolume`）整個以 Rust 重寫。
- **螢幕**：逐螢幕亮度，參考 [Twinkle Tray](https://github.com/xanderfrangos/twinkle-tray)，外接螢幕用 DDC/CI（VCP `0x10`），筆電內建螢幕用 WMI（`WmiMonitorBrightness` / `WmiSetBrightness`），整個以 Rust 重寫。
- **UI**：[GPUI 0.3](https://github.com/zed-industries/gpui)（Zed 的 UI 框架，2026-12-09 獨立發版，Windows 列為 first-class）。
- **工作列彈出面板（EarTrumpet 風格）**：工作列右下角的網速旁邊有兩個圖示。點一下喇叭跳出音量面板（目前輸出／輸入裝置與切換、主音量＋逐程式音量），點一下太陽跳出螢幕面板（每台螢幕的名稱與亮度、多螢幕時切換顯示方式、「更多顯示設定」）；面板貼著工作列出現，點外面或按 Esc 就收起，跟隨系統深淺色。
- **工作列網速**：工作列右下角（通知區域左邊）即時顯示上傳 ↑／下載 ↓ 速度，每秒更新，跟隨工作列深淺色；右鍵選單「工作列網速」或設定視窗的「網路」頁可以開關。放進工作列的做法參考 [Tramoing](https://github.com/kkltgood/tramoing) 與 [LiteMonitor](https://github.com/Diorser/LiteMonitor)（兩者皆 MIT），程式碼自己寫。
- **各軟體的網路流量與限速**：點工作列上的網速，跳出網路面板，列出每個軟體的上傳／下載速度與累計量；點進某個軟體可以設最大下載、最大上傳，或直接關掉它的網路；設定視窗的「網路」頁也能做一樣的事。參考 [Throttle](https://github.com/FrancescoCoding/Throttle)（MIT），用 [WinDivert](https://github.com/basil00/WinDivert) 驅動攔封包，需要系統管理員權限（見下方「各軟體的網路流量與限速」）。
- **看圖**：獨立的看圖視窗，支援常見格式與動圖；同資料夾切換、縮放、旋轉、全螢幕、縮圖列、EXIF 資訊。核心改自 [ViewRS](https://github.com/pandaJS404/ViewRS)（MIT），見下方「看圖」。
- **系統匣**：程式常駐在工作列，右鍵選單操作；支援開機啟動（HKCU Run 登錄機碼）與全域快捷鍵（Ctrl+Alt+↑/↓ 音量、Ctrl+Alt+M 靜音、Ctrl+Alt+Shift+↑/↓ 亮度）。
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

啟動後不會跳出大視窗，也不會有黑色主控台視窗；程式直接常駐在工作列右下角（通知區域左邊），由左到右三個可以點的地方：

![工作列上的網速、喇叭、太陽](docs/screenshots/taskbar-buttons.png)

| 按鈕 | 左鍵 | 右鍵選單 |
| --- | --- | --- |
| 網速（↑ 上傳、↓ 下載） | 跳出網路面板：每個軟體的流量，點進去可以限速或斷網 | 各軟體的網路流量…、看圖…、設定…、工作列網速、關於…、離開 |
| 喇叭（隨音量／靜音變化） | 跳出音量面板：目前的輸出與輸入裝置（點一下展開清單切換）、主音量＋每個正在發聲的程式 | 音量混音程式、音效設定、靜音、各軟體的網路流量…、看圖…、設定…、工作列網速、開機啟動、關於…、離開 |
| 太陽 | 跳出螢幕面板：每台螢幕一條亮度滑桿（顯示螢幕名稱）；接兩台以上時可切換顯示方式；最下面「更多顯示設定」 | 顯示器設定、亮度 +5%／−5%、各軟體的網路流量…、看圖…、設定…、工作列網速、開機啟動、關於…、離開 |

關掉「工作列網速」，或工作列放不下時，喇叭與太陽會自動回到通知區域變成兩個系統匣圖示，功能完全一樣；這時從右鍵選單的「各軟體的網路流量…」打開網路面板。

音量面板最上面兩行是目前的輸出（喇叭／耳機）與輸入（麥克風）裝置，點一下展開啟用中的裝置清單，點裝置就設成預設（一般、多媒體、通訊用途一起換），主音量滑桿跟著換到新裝置。拖曳滑桿或用滑鼠滾輪調整（每格 2%），點程式圖示切換靜音；點面板外面或按 Esc 收起。中鍵點喇叭直接切換靜音。

螢幕面板每台螢幕一列，名稱跟 Windows「顯示器」設定頁一樣（讀螢幕的 EDID，例如「DELL U2720Q」；筆電面板顯示「內建螢幕」；同型號的螢幕後面加（1）（2）），多台時標出主螢幕。接了兩台以上螢幕時，清單上面有四個顯示方式按鈕，跟 Win+P 一樣：僅電腦螢幕、同步顯示、延伸、僅第二螢幕，點一下就切換（螢幕會黑一下）。最下面的「更多顯示設定」會開 Windows 的「顯示器」設定頁（`ms-settings:display`），調排列、解析度、縮放等。

### 各軟體的網路流量與限速

| 清單 | 單一軟體 |
| --- | --- |
| ![網路面板](docs/screenshots/traffic-list-dark.png) | ![單一軟體的限制](docs/screenshots/traffic-limit-dark.png) |

點工作列上的網速打開。一開始只列出目前有連線的軟體；要看各軟體的速度、限速或斷網，按面板上的「開始」：

1. 第一次會從 [WinDivert 官方 release](https://github.com/basil00/WinDivert/releases/tag/v2.2.2) 下載驅動（約 0.4 MB，內容用寫死的 SHA-256 驗證）。電腦不能連 GitHub 時，可以自己下載 `WinDivert-2.2.2-A.zip` 放在 exe 旁邊。
2. 跳出 UAC，按「是」。每次重新開啟 WinRestSetting 後第一次按「開始」都會問一次；主程式本身仍然是一般權限。

之後點清單裡的軟體：

- **允許連上網路**：關掉就完全斷網，打開馬上恢復。
- **最大下載／最大上傳**：拖曳滑桿或滾輪調整，5 KB/s 到 100 MB/s，最右邊是不限；拖的時候就會生效。
- **移除這個軟體的限制**：一次清掉上面的設定。

設定視窗的「網路」頁是同一份清單與限制（點軟體卡片展開），面板右上角的齒輪會直接打開那一頁。

![設定視窗的「網路」頁](docs/screenshots/main-network-dark.png)

限制依執行檔路徑記在 `settings.json` 的 `net_rules`，但**只有監看運作中才有效**：按「停止監看並解除所有限制」、離開 WinRestSetting、或程式當掉，所有軟體的網路都會馬上恢復正常。下次按「開始」會再套用。

### 看圖

![看圖視窗](docs/screenshots/viewer-dark.png)

從右鍵選單「看圖…」、設定視窗的「看圖」頁打開，或把圖片、資料夾拖到 exe 上（命令列是 `WinRestSetting.exe --view <路徑>`）。打開一張圖，同資料夾的其他圖片也會排進來。

| 操作 | 按鍵 |
| --- | --- |
| 上一張／下一張、第一張／最後一張 | ←／→、Page Up／Page Down、Ctrl＋滾輪；Home／End |
| 縮放（以游標為中心）、平移 | 滾輪、＋／−；放大後拖曳 |
| 適應視窗、實際大小 | 1、2，或在圖片上點兩下切換 |
| 旋轉（不改檔案） | R 向右、Shift＋R 向左 |
| 全螢幕 | F11 或 F，Esc 離開 |
| 圖片資訊、縮圖列 | I、T |
| 暫停動圖、重新讀取 | 空白鍵、F5 |
| 開啟圖片、開啟資料夾 | Ctrl＋O、Ctrl＋Shift＋O |

「看圖」頁的「加到『開啟檔案』清單」打開後，可以在檔案總管對圖片按右鍵 →「開啟檔案」選 WinRestSetting。這只是多一個選項，不會改掉目前的預設看圖程式；要設成預設，得自己在 Windows 設定裡選。

![設定視窗的「看圖」頁](docs/screenshots/main-viewer-dark.png)

看圖視窗是同一個 exe 的另一個程序，關掉或當掉都不影響常駐功能，可以同時開好幾個。

右鍵選單的「設定…」會開 1000×700 的設定視窗，版面照 Windows 11「設定」App：左邊是導覽清單，右邊是頁面標題、群組標題和一張張圓角卡片（左邊圖示、標題、說明，右邊開關／按鈕／滑桿），亮色／暗色跟著 Windows「應用程式模式」。

![設定視窗（暗色）](docs/screenshots/main-volume-dark.png)

| 頁面 | 功能 |
| --- | --- |
| 音量 | 主音量、逐程式音量；拖曳滑桿或滑鼠滾輪調整，點喇叭圖示切換靜音 |
| 螢幕亮度 | 逐螢幕亮度；拖曳滑桿或滑鼠滾輪調整 |
| 網路 | 工作列網速開關、流量監看的開始與停止、各軟體的速度；點軟體展開可以設最大下載／上傳、斷網、移除限制 |
| 看圖 | 開啟看圖視窗、加到 Windows 的「開啟檔案」清單、按鍵說明 |
| 設定 | 開機啟動、音量正規化；逐程式／逐螢幕細部設定與亮度排程（點卡片展開） |
| 最佳化 | 自訂 47 項＋最佳化 81 項，分成 9 個子頁面（點卡片進入，標題列可點「最佳化」回上一層）；開關型項目點一下切換，選項型項目展開後直接選 |
| 裝置電量 | 無線裝置電量、低電量提醒門檻、隱藏裝置 |
| 工具 | 系統還原點、DNS 切換、Windows 選用功能、修復工具、OneDrive 移除 |
| 關於 | 目前版本、檢查新版與直接更新（見下方「更新」） |

左下角「隱藏到系統匣」收起視窗；右上角「重新整理」重讀目前頁面的狀態。

設定會存在 `%APPDATA%\WinRestSetting\settings.json`，啟動時會自動套用上次的音量與亮度。

關閉設定視窗不會結束程式；要完全結束請用匣選單「離開」。

### 更新

右鍵選單「關於…」（或設定視窗的「關於」頁）會到 GitHub 檢查有沒有新版；有的話按「立即更新」，程式會下載、換好檔案、自動重新開啟，舊的 exe 也會自動刪除。只有打開這一頁時才會連線檢查，平常不會。

![設定視窗的「關於」頁](docs/screenshots/main-about-dark.png)

- **檔名**：從 GitHub 下載的 `WinRestSetting-v0.18.0-windows-x64.exe` 更新後會變成 `WinRestSetting.exe`，之後就不再變；開機啟動會跟著改，指到舊檔名的捷徑要自己重做一次。自己改過檔名的會沿用原本的檔名。
- **安全**：只從這個專案的 GitHub release 下載，大小與 SHA-256 要跟 GitHub 登記的一樣，而且新版試跑得起來才會換檔。下載中斷、內容不對、換檔失敗時都留在原本的版本。
- **要自己更新的情況**：exe 放在不能寫入的資料夾（例如 `C:\Program Files`）時，頁面會提示並提供下載頁。
- 更新時流量監看會停止，要再按一次「開始」；看圖視窗不受影響，舊的 exe 會等它們關掉才刪除。
- v0.17.0 以前的版本沒有這個功能，要手動下載一次新版。

## 架構

```
src/
├── main.rs            # GPUI 進入點：匣指令橋接、開關設定視窗與彈出面板
├── flyout.rs          # 工作列彈出面板（音量／亮度，EarTrumpet 風格）
├── flyout/
│   └── traffic.rs     # 網路面板：各軟體流量清單、單一軟體的限速與斷網
├── icons.rs           # 工作列／匣圖示（喇叭隨音量變化、太陽），程式內繪製
├── theme.rs           # 讀取系統（工作列）與應用程式的深淺色
├── fluent.rs          # Windows 11 設定頁風格的元件：配色、圖示、卡片、開關、滑桿
├── ui.rs              # 設定視窗：左側導覽＋各頁面（音量、亮度、設定、最佳化、電量、工具）
├── ui/
│   ├── network.rs     # 「網路」頁：工作列網速、流量監看、各軟體的限速與斷網
│   ├── about.rs       # 「關於」頁：目前版本、檢查與直接更新
│   └── viewer.rs      # 「看圖」頁：開啟看圖視窗、「開啟檔案」清單
├── update.rs          # 檢查新版、下載核對、換檔、重新啟動與收尾
├── http.rs            # WinHTTP 下載（新版、WinDivert 驅動）
├── viewer.rs          # 看圖程序的進入點（`--view`）
├── viewer/
│   ├── window.rs      # 看圖視窗：畫面、操作、背景解碼的排程
│   ├── decoder.rs     # 解碼、縮小、旋轉、動圖、SVG（改自 ViewRS）
│   ├── viewport.rs    # 縮放與平移計算（改自 ViewRS，純計算）
│   ├── scanner.rs     # 找資料夾裡的圖片、自然順序（改自 ViewRS）
│   ├── metadata.rs    # 檔案大小、EXIF、GPS（改自 ViewRS）
│   ├── cache.rs       # 只留最近用過的圖片與縮圖
│   ├── dialog.rs      # 選圖片／資料夾的對話框（IFileOpenDialog）
│   └── associations.rs # 「開啟檔案」清單的登記與移除（HKCU）
├── traffic.rs         # 各軟體流量的清單、文字與限制（網路面板與「網路」頁共用）
├── audio.rs           # 音量 trait：AudioController（平台分派）
├── audio/
│   ├── windows.rs     # Core Audio 實作
│   └── stub.rs        # 非 Windows 範例資料（供 UI 開發、編譯檢查）
├── display.rs         # 亮度 trait：DisplayController（平台分派）
├── display/
│   ├── windows.rs     # DDC/CI ＋ WMI 分派
│   ├── topology.rs    # 螢幕 EDID 名稱、Win+P 顯示方式（QueryDisplayConfig／SetDisplayConfig）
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
├── netspeed.rs        # 網速量測（GetIfTable2 實體網卡計數、速度換算與格式化）
├── taskbar_speed.rs   # 工作列上的網速＋喇叭、太陽按鈕：layered 子視窗，專用執行緒更新、收滑鼠
├── taskbar_layout.rs  # 上面那一塊的排版、點擊判斷與上色（純計算，可在 Linux 測）
├── netcontrol.rs      # 各軟體流量與限制：狀態、設定、啟動提權 helper
├── netcontrol/
│   ├── core.rs        # 封包屬於哪個程式、放行／排隊／丟掉、流量統計（純邏輯）
│   ├── shaper.rs      # 限速：權杖桶＋佇列（純邏輯）
│   ├── packet.rs      # IPv4／IPv6 標頭解析（純邏輯）
│   ├── helper.rs      # `--netctl` 提權 helper 與主程式之間的協定
│   ├── pipe.rs        # 主程式與 helper 的具名管道（互相確認身分）
│   ├── engine.rs      # 攔截引擎：沒有限制時只複製封包，有限制才真的攔
│   ├── windivert.rs   # WinDivert.dll 介面（執行時載入）
│   ├── driver.rs      # 驅動檔下載、驗證、安裝與錯誤說明
│   ├── sockets.rs     # 系統連線表與程式路徑
├── tools.rs           # 工具類：還原點／DNS／Windows 功能／修復／OneDrive 移除
├── elevate.rs         # 提權 helper：UAC 提權重啟自己執行管理員操作
└── tray.rs            # 系統匣＋全域快捷鍵＋背景引擎（正規化／排程 tick）
```

平台相關程式碼全部用 `#[cfg(windows)]` 隔離，非 Windows 平台用 stub 取代，
所以 `cargo check` 在 Linux 上也能跑，`cargo check --target x86_64-pc-windows-msvc`
會檢查真正的 Windows 實作。

## 已知限制（看圖）

- **還不支援 HEIC、AVIF、JPEG XL 與相機 RAW**。
- **不處理色彩描述檔（ICC）**：廣色域照片的顏色會跟有色彩管理的看圖程式略有不同；16 位元圖片以 8 位元顯示。
- **只能看，不能改**：沒有編輯、轉檔、列印、刪除、改名；旋轉不會存檔。
- **資料夾內容改變時不會自動更新**，按 F5 重新讀取。

## 已知限制（工作列網速）

- **Win11 工作列靠左對齊、釘選很多程式時可能會蓋到工作列按鈕**：Win11 的按鈕由 XAML 繪製，沒辦法像 Win10 一樣讓出位置；預設置中對齊時右邊有空位，不受影響。
- **只顯示在主螢幕的工作列**：其他螢幕的工作列（`Shell_SecondaryTrayWnd`）還沒有。
- **網速是全部實體網卡的總和**：還不能選特定網卡。
- **工作列放不下時**，喇叭與太陽回到通知區域，網速改顯示在太陽圖示的游標提示裡（例如工作列太窄、使用改造工作列的第三方工具）。

## 已知限制（各軟體的網路流量與限速）

- **防毒軟體可能會警告或封鎖 WinDivert**：它是有數位簽章的開源驅動，但也常被其他工具拿來改封包，有些防毒軟體（例如 Malwarebytes）會把它列為風險軟體。所以我們不把它包進 exe，按「開始」才下載；被擋下時面板會顯示原因，其他功能不受影響。
- **有些線上遊戲的反作弊可能不接受這類驅動**：玩遊戲前建議先按「停止」；驅動載入後會留在記憶體直到重新開機（或用系統管理員執行 `sc stop WinDivert`）。
- **只支援 64 位元（x64）Windows**：WinDivert 沒有 ARM64 驅動。
- **斷網是丟掉封包**：連線會慢慢逾時，不是立刻顯示斷線；新連線的 TCP 交握封包偶爾會先通過，但之後的資料會被擋下。
- **`svchost` 與 Windows 系統只能限速、不能斷網**：DNS、DHCP 都在裡面，斷了其他軟體也不能上網。很多服務共用同一個 `svchost.exe`，限速會一起算。
- **用 VPN 或會過濾流量的防毒軟體時**，流量可能算在那個程式頭上。WSL2、Hyper-V、行動熱點分享出去的流量不會列出來。
- **同一個執行檔的所有程序一起算**，同名但路徑不同的分開算。軟體更新後路徑變了（例如 Discord 的版本資料夾），要重新設定。
- **測試範圍**：監看、限速、斷網與解除在 GitHub 的 Windows 主機上用真的 WinDivert 驅動測過（限 1 MB/s 實測約 1 MB/s）；三個彈出面板與設定視窗的「網路」頁也在同一種主機上截圖確認過；工作列按鈕與選單在 Wine 裡測過。UAC 提示那一步主機上不會出現，要在一般電腦上才看得到。

## 已知限制（v0.13）

- **面板位置依工作列所在邊**：工作列在下方時面板出現在右下角，在左／右／上方時貼著那一邊；多螢幕時出現在被點的圖示那台螢幕。
- **程式圖示是字母徽章**：音量面板裡每個程式用名稱首字母＋顏色區分，還沒有讀取程式本身的 icon。
- **音量面板一次只顯示一個播放裝置**：可以在面板裡切換預設輸出／輸入裝置，但不會同時列出多個播放裝置各自的音量；麥克風只能切換，還沒有音量滑桿。切換預設裝置用的是 Windows 未公開的 `IPolicyConfig` 介面（EarTrumpet、Windows 自己的音效設定也用它）。
- **切換顯示方式後面板可能會收起**：螢幕組合改變時 Windows 會重排視窗，面板失去焦點就會收起，再點一次太陽圖示即可。切換後螢幕編號會跟著變，逐螢幕亮度設定（依編號記）可能套到別台。
- **同步顯示時螢幕名稱是依順序配對**：同一個畫面送到好幾台螢幕時，DDC/CI 的實體螢幕與顯示路徑沒有直接對應，依列舉順序配對，極少數情況名稱可能對調。
- **兩個圖示在通知區域時的先後順序由 Windows 決定**，可以自己拖曳調整。
- **同時只能執行一個**：已經在執行時再開一次會跳出提示後結束。
- **提權動作在另一個視窗跑**：完成後主視窗會顯示結果並重新整理；按 UAC「否」會顯示已取消。

## 已知限制（v0.9，仍適用）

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

- **系統匣圖示是程式內畫的**（喇叭、太陽），還沒有正式設計的 icon。
- **全域快捷鍵可能衝突**：部分 Intel 內顯驅動佔用 Ctrl+Alt+方向鍵做螢幕旋轉，註冊失敗時狀態列會提示；自訂快捷鍵排入後續版本。
- **視窗隱藏走 Win32 `ShowWindow`**，用視窗標題找 HWND；GPUI 0.3 尚未提供官方的視窗隱藏 API。

## 已知限制（v0.2，仍適用）

- **工作階段以 process 名稱識別**（v0.4 起，v0.1 的 process id 已改掉）：同一 process 開多個音訊工作階段時，視為同一筆。
- **WMI 螢幕配對是啟發式**：WMI 沒有可靠的 HMONITOR 對應方式，第 N 台不支援 DDC 的螢幕對應第 N 個 WMI 亮度執行個體；極少數多內建螢幕或 InstanceName 不規則的機器可能對錯螢幕。
- **拖曳時指標移出視窗**：滑桿拖曳中如果指標移出視窗，放開後可能要再點一下才結束拖曳狀態。

## 路線圖

- v0.18.1（本版）：修正 Windows 自己的跳窗開著時，點按鈕面板閃一下就消失
- v0.18：「關於」頁，檢查新版並直接更新
- v0.17：看圖視窗（縮放、旋轉、全螢幕、動圖、縮圖列、拍攝資訊），核心改自 ViewRS
- v0.16：設定視窗新增「網路」頁（流量監看、各軟體限速與斷網）；修正網路面板只畫出上半部
- v0.15：喇叭與太陽按鈕移到工作列網速旁邊；點網速看各軟體流量，可設最大下載／上傳或斷網
- v0.14：設定視窗改成 Windows 11「設定」App 的版面（左側導覽、卡片清單、亮暗主題）
- v0.13.1：修正全面檢查找到的 Bug（最佳化套用／還原、系統匣、亮度排程、彈出面板等）
- v0.13：工作列右下角即時顯示上傳／下載網速（通知區域左邊兩行字，每秒更新，可在匣選單與設定頁開關）
- v0.12：螢幕面板顯示螢幕名稱、多螢幕顯示方式切換（Win+P 四種）、「更多顯示設定」
- v0.11：音量面板直接切換輸出／輸入裝置
- v0.10：EarTrumpet 風格工作列彈出面板（音量、亮度兩個圖示），開機不跳視窗、不顯示主控台
- v0.9：工具分頁（系統還原點、DNS 切換、Windows 選用功能、修復工具、OneDrive 移除）
- 之後：裝置電量廠商協定（Logitech／Razer／SteelSeries 等）、WinRT BLE 直讀
- 之後：自訂全域快捷鍵、面板顯示程式真正的 icon、多個播放裝置同時顯示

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

非 Windows 平台可以用範例資料預覽彈出面板：`WINREST_FLYOUT=traffic cargo run`（也可以是 `volume`、`display`）；看圖視窗用 `cargo run -- --view <圖片或資料夾>`。

Release workflow 已在 repo 裡（`.github/workflows/release.yml`，手動觸發、輸入 tag 就會在 `windows-latest` 上編 exe 並建立 GitHub Release）。CI 設定檔 `.github/workflows/ci.yml` 則只有本機有（GitHub App 沒有寫 workflow 檔案的權限，需自行從 GitHub 網頁上傳）；上傳後 CI 分兩個 job：Linux 跑 `cargo check`、fmt、Clippy；Windows（`windows-latest`）跑 Windows target 的 `cargo check` 與 Clippy。

## 授權

MIT，見 [LICENSE](LICENSE)。參考的專案與第三方授權見 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
