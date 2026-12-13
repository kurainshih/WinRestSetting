# Changelog

## v0.10.0 — 2026-12-13

- **工作列彈出面板改成 EarTrumpet 的做法**：原本只有一個匣圖示，左鍵同時跳出選單又開關 760×600 的大視窗。現在工作列有兩個圖示：
  - **喇叭**：左鍵跳出音量面板，貼著工作列出現在右下角（工作列在其他邊時貼那一邊），列出主音量與每個正在發聲的程式；拖曳滑桿或滾輪調整、點圖示靜音；圖示會隨音量（0～3 格聲波）與靜音變化，提示文字顯示目前音量。
  - **太陽**：左鍵跳出螢幕亮度面板，每台螢幕一條滑桿；不支援 DDC/CI 也不支援 WMI 的螢幕會標示不能調。
  - 面板是無標題列、圓角、壓克力背景的置頂小視窗，跟隨系統深淺色；點面板外面、按 Esc 或再點一次圖示就收起。
  - 右鍵選單各自有捷徑：音量混音程式、音效設定、顯示器設定、亮度 ±5%，以及「設定…」開完整設定視窗。
- **啟動行為**：Windows 上啟動不再開大視窗、release 版不再出現黑色主控台視窗（`--tool` 提權模式另外開主控台顯示進度）；上次的音量與亮度改在背景執行緒套用。第一次執行會跳一次氣球提示說明圖示位置。
- **修正**：匣執行緒、亮度寫入執行緒與啟動套用執行緒都各自初始化 COM（原本只有第一個呼叫的執行緒有初始化，匣選單的靜音等操作可能失敗）；匣圖示改成跟著工作列深淺色。
- 驗證：Linux check／clippy／fmt 全過，26 個單元測試全過（新增匣圖示繪製與面板滑桿換算測試）；`cargo check --target x86_64-pc-windows-msvc` 通過。Windows 實機 GUI 行為仍未驗證。

## v0.9.0 — 2026-12-12

- **工具分頁（參考 winutil 行為，Rust 重寫）**：一鍵動作，不是開關。需管理員的工具走 UAC 提權、以 `--tool <id>` 命令列模式在主控台視窗執行（看得到進度）；破壞性工具（網路重設、Windows Update 重設、OneDrive 移除）要按兩次確認。
  - **建立系統還原點**：WMI `SystemRestore.CreateRestorePoint`。
  - **DNS 切換**：6 組預設（Cloudflare／Google／Quad9／AdGuard／Cloudflare 擋惡意／OpenDNS，含 IPv6）＋自動取得（DHCP）；寫入所有有 IP 的網卡介面登錄值並清除 DNS 快取；分頁顯示目前 DNS。
  - **Windows 選用功能**：精選 10 項（.NET 3.5、Hyper-V、Windows 沙箱、WSL、Media Player、DirectPlay、Telnet、TFTP、NFS、列印成 PDF），DISM 啟用／停用；狀態背景查詢（DISM 輸出解析，同時認英文與繁中）。
  - **修復工具**：DISM 系統映像修復、SFC 系統檔案檢查、網路重設（Winsock／TCP-IP／IP 更新）、Windows Update 重設（停服務、快取改名備份、重啟服務）。
  - **OneDrive 移除**：結束 OneDrive 程序後跑官方 `OneDriveSetup.exe /uninstall`；檔案保留，winget 可裝回。
- 驗證：Linux check／clippy（0 警告）／fmt 全過；16 個單元測試全過（新增 DISM 輸出解析與工具表一致性測試）；Windows 程式碼在隔離 crate 型別檢查通過。完整 Windows GUI 與工具實機執行仍未驗證。

## v0.8.0 — 2026-12-12

- **裝置電量監控（第 1 階段，通用路徑）**：新增「裝置電量」分頁，顯示無線裝置電量。三條唯讀路徑：藍牙裝置讀 Windows 裝置屬性的電量值（SetupAPI＋DEVPROPKEY，就是「設定」App 顯示的那個）、Xbox 手把走 XInput（粗略等級換算約略百分比）、HID 裝置讀標準電量 usage（Battery Strength／Absolute State Of Charge，feature／input report）。參考 BatteryHub 的功能構想，程式碼 clean-room 重寫（對方 GPL-3.0，不翻譯原始碼，維持 MIT）。
- **低電量通知**：匣執行緒背景每 60 秒（可調）檢查，電量 ≤ 門檻（預設 20%，分頁可調 5~50%）跳氣球通知，同一台只通知一次、充回門檻 +5% 後才再通知；裝置可隱藏（不顯示、不通知），設定存 `settings.json`。
- 氣球通知走自建隱藏視窗＋`Shell_NotifyIconW`（tray-icon 沒有公開它註冊圖示的 uID）。
- 驗證：Linux check／clippy（0 警告）／fmt 全過；Windows 程式碼在隔離 crate 型別檢查通過。完整 Windows GUI 與實機裝置電量讀取仍未驗證（需在有藍牙裝置的 Windows 上實測）。

## v0.7.0 — 2026-12-12

- **第 6 批最佳化（11 項 Safe，參考 winutil）**：停用鎖定畫面、隱藏設定首頁、停用登入畫面模糊、捲軸永遠顯示、停用視窗貼齊、BSoD 詳細模式、隱藏檔案總管 Home／Gallery、停用 Storage Sense、停用 WPBT、停用通知中心、停用 Teredo。全是宣告式登錄（Teredo 另加 `netsh` 立即生效），進現有引擎，套用前一樣備份舊值、可一鍵還原。
- **第 7 批最佳化（3 項 Moderate，參考 winutil）**：Edge 去遙測／廣告政策包（17 筆 Edge 政策一次套用）、S3 睡眠（PlatformAoAcOverride，需重開機）、停用保留儲存空間（DISM 設定，狀態也靠 DISM 查詢判斷，引擎新增 `ReservedStorage` 類型與對應備份／還原）。
- 最佳化總數 67 → 81 項；「最佳化」分頁新增第 6、7 批分組。資料來源為 winutil（MIT）的 `config/tweaks.json`，只參考「改了什麼設定」的行為，Rust 全部重寫。
- 驗證：Linux check／clippy（0 警告）／fmt 全過；14 個單元測試全過（新增保留儲存空間 DISM 輸出解析測試）；Windows 程式碼在隔離 crate 以 `cargo check --target x86_64-pc-windows-msvc` 型別檢查通過。完整 Windows GUI 實機行為仍未驗證。

## v0.6.1 — 2026-12-12

- **高風險項目兩次確認**：開啟 Risky 項目時第一次點按鈕只進入確認狀態（按鈕變紅顯示「確認套用？」），再按一次才真的套用；關閉是還原舊值，不需確認。計畫文件原先寫「Risky 項目套用前多一次確認」但 v0.6.0 沒有實作，現在補上。
- **README 修正**：架構圖補上 v0.6 新增的 `opt_table.rs`／`opt_customize.rs`／`usbpower.rs`；最佳化分頁說明改為自訂 47 項＋最佳化 67 項；刪除與 v0.6 重複的 v0.5 已知限制；修正三處過時說法（v0.3 的自訂快捷鍵與開機不顯示主視窗是排入 v0.7 不是 v0.4；v0.2 的工作階段識別 v0.4 起已改 process 名稱；v0.4 的新程式預設設定是下次重新整理時套用，不是每秒 tick）；CI 段落註明 `ci.yml` 目前不在 repo 內（GitHub App 無 workflow 權限，需自行從 GitHub 網頁上傳）。
- **計畫文件修正**：D2 排程工作實際走 `schtasks` 命令列而非 Task Scheduler COM；D6 自訂與最佳化共用同一「最佳化」分頁。
- **Repo 修正**：之前推送的檔案在 GitHub 上存成了 base64 字串（推送工具重複編碼），已全部以正常文字重推，README 與原始碼現在都正常顯示。

## v0.6.0 — 2026-12-12

- **第 2 批自訂（16 項，「最佳化」分頁）**：Gaming（遊戲模式、Game Bar、背景錄製、滑鼠加速、全螢幕最佳化、HAGS、多平面重疊、DLSS 指示器）＋SystemFeatures（開機 Num Lock、詳細開機狀態、硬體時鐘用 UTC、停用智慧名稱解析、開發人員模式、允許側載、長路徑、電池百分比）。開機 Num Lock 用位元切換（只改 InitialKeyboardIndicators 的 bit 2，HKCU＋HKU\.DEFAULT 同步改）；滑鼠加速是三個字串值；第 2 批 11 項需提權。
- **第 3 批最佳化 Safe 級（32 項）**：AI（Click to Do、Copilot、Edge AI、Paint／Notepad AI、AI 服務手動）、隱私（廣告與建議、輸入法個人化、動態磚、活動歷程、內容傳遞管理員、傳遞最佳化）、體驗（檔案總管啟動延遲、選單延遲、開始推薦、設定廣告、視覺效果、開始網頁搜尋、檔案總管搜尋歷程、商店開啟方式）、效能（處理程序優先順序、鍵盤延遲、無障礙快捷鍵、WebDav 大小上限、檔案總管資料夾探索）、電源（現代待命網路、USB 省電）、臃腫軟體（預裝 App、舊版服務、Edge 背景模式）。
- **第 4 批最佳化 Moderate 級（27 項原項目，UI 32 項）**：遙測、錯誤報告、相容性小幫手、位置追蹤、硬體感測器、自動記錄器、診斷記錄器、尋找我的裝置、BitLocker 自動加密、背景 App、Service Host 合併、多媒體排程器、搜尋 WebView2、網卡省電、休眠／快速啟動（下拉兩模式）、高效能電源計畫、電源節流、更新暫停上限、AI Recall、選用服務、搜尋索引、GPU（AMD×3、NVIDIA×1、Intel×2）。可設定服務群組拆成 6 項（列印、藍牙、Xbox、區域網路分享、生物辨識、遠端桌面），所以 UI 共 32 項。
- **第 5 批最佳化 Risky 級（3 項）**：AMD 停用電源閘控、NVIDIA 停用動態 P-State、停用記憶體完整性 HVCI（附安全性警告）。
- **引擎擴充**：服務啟動類型查詢（QueryServiceConfigW）、排程工作狀態查詢（schtasks，一次查全部並快取）、電源計畫查詢（powercfg /getactivescheme）、GPU／網卡裝置列舉（裝置類別登錄機碼＋VEN 代碼）、筆電偵測（WMI PCSystemType）、USB 省電（新 `src/usbpower.rs`，WMI `root\WMI` 的 MSPower_DeviceEnable，只處理 USB root hub）、休眠模式（下拉：只關快速啟動／全關，狀態看 HiberbootEnabled＋hiberfil.sys）、高效能電源計畫安裝（複製內建高效能計畫並改名啟用）、備份擴充（服務／排程工作／電源計畫／USB 狀態）。Win10／Win11 登錄值分支的項目（遙測、新聞與興趣、位置追蹤、開始網頁搜尋、背景 App）會依系統版本用不同的操作清單。
- 新增 4 個單元測試（最佳化表 67 項、位元開關狀態、powercfg 輸出解析、PCI VEN 代碼解析），在獨立小專案跑過（13 個全過）；主專案 `cargo test` 在此 VM 仍因缺 `libxkbcommon-x11` 無法連結（同 v0.4）。

## v0.5.0 — 2026-12-12

- **最佳化／自訂引擎（開發列表）**：宣告式設定表（`src/optimize.rs`）＋操作類型（登錄／子機碼／服務／排程工作／電源計畫／內建命令）＋狀態偵測＋還原備份（第一次套用前把舊值存到 `revert.json`，可一鍵還原）＋提權 helper（`src/elevate.rs`，UAC 提權重啟自己執行，做完就結束）＋第一次套用前提醒建立系統還原點。引擎與 UI 參考 optimizerDuck v2.30.0 的設定內容，全部以 Rust 重寫，不複製對方程式碼；對照清單與分批計畫見 `docs/optimizer-plan.md`（109 項）。
- **第 1 批自訂（31 項，新「最佳化」分頁）**：Desktop（桌面圖示 ×6、捷徑箭頭）＋Preferences（工作列 ×10、外觀 ×2、檔案總管 ×12）。開關點一下切換，下拉點一下換下一個選項；需管理員權限的項目（捷徑箭頭、TaskbarWidgets 的政策值）會彈 UAC。BingSearch 在 Win10 另寫舊版登錄值，工作列搜尋框在 Win10／Win11 選項不同。
- 新增 6 個單元測試（設定表 31 項、開關／下拉狀態判斷、BingSearch 多值、提權標示與操作一致、還原備份序列化），在獨立小專案跑過；主專案 `cargo test` 在此 VM 仍因缺 `libxkbcommon-x11` 無法連結（同 v0.4）。

## v0.4.0 — 2026-12-11

- **細部設定（新「設定」分頁）**：逐程式預設音量（新出現的工作階段自動套用）、靜音狀態、音量步進（1/5/10/25%）；逐螢幕亮度下限／上限、亮度步進。設定立即儲存，舊設定檔可直接沿用。
- **音量正規化**：一鍵把全部程式音量設為主音量；自動正規化每秒讀各程式峰值（`IAudioMeterInformation`），把開啟正規化的程式音量往目標峰值微調（每 tick 最多 ±2%）。
- **亮度排程**：依時間自動調整亮度，支援跨夜時段（例如 22:00～07:00 → 30%）；進入時段時套用一次，時段內手動調整不會被覆寫；可指定全部螢幕或單一螢幕。
- 設定檔改為原子寫入（先寫暫存檔再改名），避免背景執行緒讀到寫一半的設定。

## v0.3.0 — 2026-12-11

- **系統匣常駐**：關閉主視窗不會結束程式，程式常駐系統匣；點匣圖示切換顯示／隱藏，右鍵選單可顯示／隱藏主視窗、調音量／亮度／靜音、開關機啟動、離開。
- **開機啟動**：寫入 HKCU Run 登錄機碼，主視窗按鈕與匣選單都可切換，兩邊狀態同步。
- **全域快捷鍵**：Ctrl+Alt+↑/↓ 音量 ±5%、Ctrl+Alt+M 靜音、Ctrl+Alt+Shift+↑/↓ 亮度 ±5%，在任何程式都能用（部分 Intel 內顯驅動會佔用 Ctrl+Alt+方向鍵，註冊失敗時狀態列會提示）。

## v0.2.0 — 2026-12-11

- **拖曳滑桿**：音量與亮度都可以用滑鼠拖曳調整（點擊軌道跳到該位置、拖曳即時調整、放開才寫入設定檔）；− / ＋ 按鈕保留為 5% 微調。
- **筆電內建螢幕 WMI 亮度**：DDC/CI 讀不到的螢幕改走 WMI `WmiMonitorBrightness` / `WmiSetBrightness`（`root\WMI`），筆電內建螢幕現在可以調亮度了。WMI 與 DDC 螢幕的配對以列舉順序對應。
- **啟動時套用上次設定**：主音量、程式音量（改以 process 名稱記錄，v0.1 的 process id key 會被濾掉）、螢幕亮度都會在啟動時寫回系統；程式沒在跑就跳過，狀態列會顯示套用了幾項。
- 設定檔格式不變（`%APPDATA%\WinRestSetting\settings.json`），v0.1 的設定檔可直接沿用。

## v0.1.0 — 2026-12-11

- 首版：逐程式音量（EarTrumpet 風格，Core Audio）、逐螢幕亮度（Twinkle Tray 風格，DDC/CI）、GPUI 0.3 介面。
- 以 − / ＋ 按鈕步進調整（音量 ±5%、亮度 ±5%），設定只存取、不自動套用。
