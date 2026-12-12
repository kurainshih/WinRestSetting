# WinRestSetting 最佳化／自訂：optimizerDuck 對照清單與分批計畫

> 來源：[itsfatduck/optimizerDuck](https://github.com/itsfatduck/optimizerDuck) v2.30.0（main，commit `1482dd5`，GPL v3）。
> 本清單只參考每項設定「改了什麼系統設定」這個行為，Rust 實作全部重新撰寫，不複製對方程式碼；WinRestSetting 維持 MIT 授權。
> 數量核對：最佳化 62 項（Safe 32／Moderate 27／Risky 3）＋自訂 47 項＝**109 項**，與官方 README 一致。
> 進度（v0.6.0，2026-12-12）：開發列表＋第 1～5 批**全部完成並已實作**（自訂 47 項＋最佳化 UI 67 項；可設定服務群組拆成 6 項，所以 UI 項目比原清單多 5 項）。剩下只有第 5 批附帶的工具類（另議）。
> 進度（v0.7.0，2026-12-12）：參考 [winutil](https://github.com/ChrisTitusTech/winutil)（MIT）補上 optimizerDuck 沒有的項目：第 6 批 Safe 11 項（停用鎖定畫面、隱藏設定首頁、登入畫面模糊、捲軸永遠顯示、視窗貼齊、BSoD 詳細模式、Home／Gallery、Storage Sense、WPBT、通知中心、Teredo）＋第 7 批 Moderate 3 項（Edge 政策包、S3 睡眠、保留儲存空間），最佳化共 81 項。只參考行為、Rust 重寫。
> 注意：`Debug` 分類為開發用，不列入。內建工具（系統儀表板、開機管理、排程工作管理、磁碟清理、AppX 移除器）不在 109 項內，列在第 5 批附帶項目。

## 分批總覽

| 批次 | 內容 | 項數 | 說明 |
|---|---|---|---|
| 開發列表 | 引擎與基礎建設 | — | 全部批次共用，先做（v0.5 完成） |
| 第 1 批 | 自訂：Desktop＋Preferences | 31 | HKCU 登錄開關為主，2 項需提權（捷徑箭頭、TaskbarWidgets 的政策值）（v0.5 完成） |
| 第 2 批 | 自訂：Gaming＋System | 16 | 11 項需提權（HKLM／HKU 為主）（v0.6 完成） |
| 第 3 批 | 最佳化 Safe 級 | 32 | 低風險，各分類都有（v0.6 完成） |
| 第 4 批 | 最佳化 Moderate 級 | 27（UI 32） | 服務、排程、GPU 登錄、電源計畫；可設定服務群組拆成 6 項（v0.6 完成） |
| 第 5 批 | 最佳化 Risky 級＋工具類 | 3（＋工具另議） | 高風險，壓軸；工具類視情況收（Risky 3 項 v0.6 完成，工具類另議） |
| **合計** | | **109** | |

## 開發列表（第 0 批，基礎建設）

不算在 109 項內，全部批次共用，先搭好，後面每批只是加資料：

| # | 項目 | 說明 |
|---|---|---|
| D1 | optimize.rs 引擎 | tweak 資料結構（id、名稱、說明、風險、操作清單）＋套用／還原／狀態檢查 |
| D2 | 操作類型 | Registry（winreg）、Service（SCM）、ScheduledTask（`schtasks` 命令列）、PowerPlan（`powercfg`）、Shell（內建命令） |
| D3 | 設定表格式 | Rust struct 宣告式設定表，宣告式為主（對方 62 項裡 48 項是純資料） |
| D4 | 還原備份 | 套用前把舊值存成 JSON（revert.json，放設定檔旁邊），一鍵還原；重開機後仍可還原 |
| D5 | 提權執行 | 主程式不提權；需提權的操作另外起提權 helper 程序（runas）做完就結束；純 HKCU 項目不需提權可直接做 |
| D6 | 新分頁 UI | 「最佳化」分頁（開關＋風險標籤＋說明＋狀態）；自訂與最佳化共用同一分頁 |
| D7 | 系統還原點提醒 | 第一次套用前提示建立系統還原點 |
| D8 | 狀態偵測 | 每項顯示目前狀態（已套用／未套用／不適用，如 Win11 only、無該廠 GPU、功能未安裝） |
| D9 | 條件判斷 | Windows 版本、裝置類型（筆電／桌機）、GPU 廠商、功能是否已安裝 |

## 第 1 批：自訂 — Desktop＋Preferences（31 項）

| # | 原名 | 中文 | 作用 | 機制 | 需提權 |
|---|---|---|---|---|---|
| 1-1 | `ShowThisPc` | 顯示「本機」圖示 | 桌面顯示本機圖示 | 登錄(HKCU) | 否 |
| 1-2 | `ShowRecycleBin` | 顯示「資源回收筒」圖示 | 桌面顯示資源回收筒圖示 | 登錄(HKCU) | 否 |
| 1-3 | `ShowUserFiles` | 顯示「使用者檔案」圖示 | 桌面顯示使用者檔案圖示 | 登錄(HKCU) | 否 |
| 1-4 | `ShowNetwork` | 顯示「網路」圖示 | 桌面顯示網路圖示 | 登錄(HKCU) | 否 |
| 1-5 | `ShowControlPanel` | 顯示「控制台」圖示 | 桌面顯示控制台圖示 | 登錄(HKCU) | 否 |
| 1-6 | `ShowDesktopIcons` | 顯示全部桌面圖示 | 桌面圖示總開關 | 登錄(HKCU) | 否 |
| 1-7 | `ShortcutArrow` | 捷徑箭頭 | 捷徑圖示箭頭顯示方式 | 登錄(HKLM) | 是 |
| 1-8 | `TaskbarAlignment` | 工作列對齊 | 工作列置中／靠左 | 登錄(HKCU) | 否 |
| 1-9 | `CombineTaskbarButtons` | 工作列按鈕合併 | 工作列按鈕合併方式 | 登錄(HKCU) | 否 |
| 1-10 | `TaskbarWidgets` | 工作列小工具 | 工作列小工具按鈕開關 | 登錄(HKCU+HKLM) | 是 |
| 1-11 | `TaskbarTaskViewButton` | 工作列工作檢視按鈕 | 工作列工作檢視按鈕開關 | 登錄(HKCU) | 否 |
| 1-12 | `TaskbarEndTask` | 工作列「結束工作」 | 工作列右鍵選單加入結束工作 | 登錄(HKCU) | 否 |
| 1-13 | `DarkMode` | 深色模式 | 系統深色模式開關 | 登錄(HKCU) | 否 |
| 1-14 | `TransparencyEffects` | 透明效果 | 系統透明效果開關 | 登錄(HKCU) | 否 |
| 1-15 | `TaskbarAnimations` | 工作列動畫 | 工作列動畫開關 | 登錄(HKCU) | 否 |
| 1-16 | `ExplorerSyncNotifications` | 檔案總管同步通知 | 檔案總管同步狀態通知開關 | 登錄(HKCU) | 否 |
| 1-17 | `SystemSuggestions` | 系統建議 | 系統建議通知開關 | 登錄(HKCU) | 否 |
| 1-18 | `ToastNotifications` | Toast 通知 | Toast 通知開關 | 登錄(HKCU) | 否 |
| 1-19 | `ExplorerCompactMode` | 檔案總管精簡檢視 | 檔案總管精簡模式開關 | 登錄(HKCU) | 否 |
| 1-20 | `SnapAssistFlyout` | 貼齊輔助彈出視窗 | 視窗貼齊輔助彈出視窗開關 | 登錄(HKCU) | 否 |
| 1-21 | `ExplorerItemCheckboxes` | 檔案總管項目核取方塊 | 檔案總管項目核取方塊開關 | 登錄(HKCU) | 否 |
| 1-22 | `ShowFileExtensions` | 顯示副檔名 | 檔案總管顯示副檔名 | 登錄(HKCU) | 否 |
| 1-23 | `ShowHiddenFiles` | 顯示隱藏檔案 | 檔案總管顯示隱藏檔案 | 登錄(HKCU) | 否 |
| 1-24 | `ClipboardHistory` | 剪貼簿歷程記錄 | 剪貼簿歷程記錄開關 | 登錄(HKCU) | 否 |
| 1-25 | `WindowShake` | 視窗晃動最小化 | Aero Shake 開關 | 登錄(HKCU) | 否 |
| 1-26 | `ShowSecondsInSystemClock` | 時鐘顯示秒數 | 系統時鐘顯示秒數 | 登錄(HKCU) | 否 |
| 1-27 | `LaunchToThisPc` | 檔案總管開啟到「本機」 | 檔案總管預設開啟位置 | 登錄(HKCU) | 否 |
| 1-28 | `BingSearch` | 工作列 Bing 搜尋 | 工作列 Bing 搜尋開關 | 登錄(HKCU) | 否 |
| 1-29 | `ClassicContextMenu` | 傳統右鍵選單 | 改回 Win10 風格右鍵選單 | 登錄(HKCU) | 否 |
| 1-30 | `SearchBoxTaskbarMode` | 工作列搜尋框顯示 | 工作列搜尋框顯示方式 | 登錄(HKCU) | 否 |
| 1-31 | `TaskbarLastActiveClick` | 工作列點回最後視窗 | 點工作列圖示回到最後作用的視窗 | 登錄(HKCU) | 否 |

## 第 2 批：自訂 — Gaming＋System（16 項）

| # | 原名 | 中文 | 作用 | 機制 | 需提權 |
|---|---|---|---|---|---|
| 2-1 | `GameMode` | 遊戲模式 | 開啟 Windows 遊戲模式 | 登錄(HKCU) | 否 |
| 2-2 | `GameBar` | Game Bar | 開啟／關閉 Xbox Game Bar | 登錄(HKCU) | 否 |
| 2-3 | `BackgroundRecording` | 背景錄製 | 開啟／關閉遊戲背景錄製 | 登錄(HKCU) | 否 |
| 2-4 | `MouseAcceleration` | 滑鼠加速 | 增強指標精確度開關 | 登錄(HKCU) | 否 |
| 2-5 | `FullscreenOptimizations` | 全螢幕最佳化 | 開啟／關閉全螢幕最佳化 | 登錄(HKCU) | 否 |
| 2-6 | `HardwareAcceleratedGpuScheduling` | 硬體加速 GPU 排程 | 開啟／關閉 HAGS | 登錄(HKCU) | 否 |
| 2-7 | `MultiPlaneOverlay` | 多平面重疊 MPO | 開啟／關閉多平面重疊 | 登錄(HKCU) | 否 |
| 2-8 | `DlssIndicator` | DLSS 指示器 | NVIDIA DLSS 指示器顯示方式 | 登錄(HKCU) | 否 |
| 2-9 | `NumLockOnBoot` | 開機 Num Lock | 開機時 Num Lock 狀態 | 登錄(HKCU) | 否 |
| 2-10 | `VerboseStatus` | 詳細開機狀態訊息 | 開機／關機顯示詳細狀態訊息 | 登錄(HKCU) | 否 |
| 2-11 | `UtcHardwareClock` | 硬體時鐘用 UTC | 硬體時鐘以 UTC 計時（雙系統用） | 登錄(HKCU) | 否 |
| 2-12 | `DisableSmartNameResolution` | 停用智慧名稱解析 | 關閉智慧名稱解析（DNS） | 登錄(HKCU) | 否 |
| 2-13 | `DeveloperMode` | 開發人員模式 | 開啟開發人員模式 | 登錄(HKCU) | 否 |
| 2-14 | `AllowAllTrustedApps` | 允許側載信任的 App | 允許安裝信任的側載 App | 登錄(HKCU) | 否 |
| 2-15 | `LongPathsEnabled` | 啟用長路徑 | 解除 260 字元路徑長度限制 | 登錄(HKCU) | 否 |
| 2-16 | `ShowBatteryPercentage` | 顯示電池百分比 | 工作列顯示電池百分比 | 登錄(HKCU) | 否 |

## 第 3 批：最佳化 — Safe 級（32 項）

| # | 分類 | 原名 | 中文 | 作用 | 機制 | 需提權 |
|---|---|---|---|---|---|---|
| 3-1 | AI | `DisableClickToDo` | 停用 Click to Do | 關閉 Win11 的 Click to Do AI 功能 | 登錄(HKLM+HKCU) | 是 |
| 3-2 | AI | `DisableCopilot` | 停用 Copilot | 關閉 Copilot（含工作列入口與相關登錄） | 登錄(HKLM+HKCU) | 是 |
| 3-3 | AI | `DisableAiServiceAutoStart` | AI 服務不自動啟動 | WSAIFabricSvc 改為手動啟動 | 服務 | 是 |
| 3-4 | AI | `DisableEdgeAI` | 停用 Edge AI 功能 | 關閉 Edge 內建 AI 功能 | 登錄(HKLM) | 是 |
| 3-5 | AI | `DisablePaintAI` | 停用小畫家 AI 功能 | 關閉小畫家內建 AI 功能（Win11） | 登錄(HKLM) | 是 |
| 3-6 | AI | `DisableNotepadAI` | 停用記事本 AI 功能 | 關閉記事本內建 AI 功能（Win11） | 登錄(HKLM) | 是 |
| 3-7 | BloatwareAndServices | `DisablePreinstalledApps` | 停用預裝 App 自動安裝 | 關閉 ContentDeliveryManager 自動安裝預裝 App | 登錄(HKCU) | 否 |
| 3-8 | BloatwareAndServices | `DisableUnusedLegacyServices` | 停用不常用的舊服務 | 停用 Fax、RemoteRegistry、RetailDemo 等 11 個舊服務 | 服務 | 是 |
| 3-9 | BloatwareAndServices | `DisableEdgeBackground` | 停用 Edge 背景執行 | 關閉 Edge 關閉後仍在背景執行的行為 | 登錄(HKLM)＋服務 | 是 |
| 3-10 | PowerManagement | `DisableModernStandbyNetworking` | 現代待命時停用網路 | 現代待命期間不保持網路連線 | 登錄(HKLM) | 是 |
| 3-11 | PowerManagement | `DisableUSBPowerSaving` | 停用 USB 省電 | 逐裝置停用 USB 選擇性暫停 | 裝置電源 | 是 |
| 3-12 | SecurityAndPrivacy | `DisableAdvertisingAndSuggestions` | 停用廣告 ID 與建議 | 關閉廣告識別碼與系統建議內容 | 登錄(HKLM+HKCU) | 是 |
| 3-13 | SecurityAndPrivacy | `DisableTypingAndInkingPersonalization` | 停用輸入／手寫個人化 | 關閉打字與手寫筆個人化資料收集 | 登錄(HKCU) | 否 |
| 3-14 | SecurityAndPrivacy | `DisableNewsAndInterests` | 停用新聞與興趣 | 關閉工作列新聞與興趣 | 登錄(HKLM+HKCU) | 是 |
| 3-15 | SecurityAndPrivacy | `HideMeetNowButton` | 隱藏「立即開會」按鈕 | 隱藏工作列立即開會按鈕（Win10） | 登錄(HKCU) | 否 |
| 3-16 | SecurityAndPrivacy | `DisableActivityHistory` | 停用活動歷程記錄 | 關閉活動歷程記錄的上傳與發佈 | 登錄(HKLM) | 是 |
| 3-17 | SecurityAndPrivacy | `DisableCortana` | 停用 Cortana | 關閉 Cortana（含雲端搜尋同意值） | 登錄(HKLM+HKCU) | 是 |
| 3-18 | SecurityAndPrivacy | `DisableContentDeliveryManager` | 停用內容傳遞管理員 | 關閉建議 App、提示等訂閱內容 | 登錄(HKCU) | 否 |
| 3-19 | SecurityAndPrivacy | `DisableDeliveryOptimization` | 停用傳遞最佳化 | 關閉 P2P 更新分享（從其他電腦下載更新） | 登錄(HKLM) | 是 |
| 3-20 | UserExperience | `DisableExplorerStartupDelay` | 取消檔案總管啟動延遲 | 移除開機後檔案總管啟動延遲 | 登錄(HKCU) | 否 |
| 3-21 | UserExperience | `ReduceMenuShowDelay` | 縮短選單顯示延遲 | 選單彈出延遲改為更快 | 登錄(HKCU) | 否 |
| 3-22 | UserExperience | `DisableStartRecommended` | 隱藏開始「建議」區 | 隱藏開始功能表的建議項目（Win11） | 登錄(HKLM+HKCU) | 是 |
| 3-23 | UserExperience | `DisableSettings365Ads` | 停用設定內 Microsoft 365 廣告 | 關閉設定 App 內的 365 廣告 | 登錄(HKLM) | 是 |
| 3-24 | UserExperience | `DisableVisualEffects` | 停用視覺效果 | 關閉 Aero Peek 等視覺效果 | 登錄(HKCU) | 否 |
| 3-25 | UserExperience | `DisableStartMenuWebSearch` | 停用開始功能表網頁搜尋 | 開始搜尋只查本機，不連網頁 | 登錄(HKLM+HKCU) | 是 |
| 3-26 | UserExperience | `DisableExplorerSearchHistory` | 停用檔案總管搜尋紀錄 | 不保存檔案總管搜尋紀錄 | 登錄(HKCU) | 否 |
| 3-27 | UserExperience | `DisableStoreOpenWith` | 停用「開啟方式」商店推薦 | 開啟方式不推薦 Microsoft Store | 登錄(HKLM+HKCU) | 是 |
| 3-28 | Performance | `ProcessPriority` | 調整處理程序優先權 | 前台／遊戲處理程序優先權調整 | 登錄(HKLM) | 是 |
| 3-29 | Performance | `KeyboardLatencyOptimization` | 降低鍵盤延遲 | 加快鍵盤重複速度、縮短延遲 | 登錄(HKCU) | 否 |
| 3-30 | Performance | `DisableAccessibilityKeyboardHotkeys` | 停用輔助鍵盤快速鍵 | 停用黏滯鍵等輔助快速鍵 | 登錄(HKCU) | 否 |
| 3-31 | Performance | `LiftWebDavFileSizeLimit` | 解除 WebDAV 檔案大小限制 | 放寬 WebDAV 上傳／下載大小限制 | 登錄(HKLM) | 是 |
| 3-32 | Performance | `DisableExplorerFolderDiscovery` | 停用檔案總管資料夾探索 | 關閉資料夾自動探索，加快開啟速度 | 登錄(HKCU) | 否 |

## 第 4 批：最佳化 — Moderate 級（27 項）

| # | 分類 | 原名 | 中文 | 作用 | 機制 | 需提權 |
|---|---|---|---|---|---|---|
| 4-1 | AI | `DisableRecall` | 停用 Recall | 關閉 AI 資料分析、刪除快照、移除 Recall 功能（Win11 24H2+） | 登錄(HKLM+HKCU) | 是 |
| 4-2 | BloatwareAndServices | `DisableOptionalFeatureServices` | 依選用功能停用服務 | 可勾選停用列印／藍牙／Xbox 等相關服務 | 服務 | 是 |
| 4-3 | BloatwareAndServices | `DisableSearchIndexing` | 停用 Windows Search 索引 | 停用 WSearch 服務，搜尋變慢但省磁碟／CPU | 服務 | 是 |
| 4-4 | Gpu | `AmdDisableUlps` | AMD：停用 ULPS | 停用超低電源狀態，降低顯示延遲、耗電增加 | GPU 登錄 | 是 |
| 4-5 | Gpu | `AmdDisableVideoClockGating` | AMD：停用顯示時脈閘控 | 停用顯示時脈閘控，降低延遲 | GPU 登錄 | 是 |
| 4-6 | Gpu | `AmdDisableAspm` | AMD：停用 ASPM | 停用主動狀態電源管理，降低 PCIe 延遲 | GPU 登錄 | 是 |
| 4-7 | Gpu | `NvidiaDisableAsyncPstates` | NVIDIA：停用非同步 P-State | 停用非同步電源狀態切換 | GPU 登錄 | 是 |
| 4-8 | Gpu | `IntelDisableAsyncFlips` | Intel：停用非同步翻轉 | 停用非同步翻轉，降低顯示延遲 | GPU 登錄 | 是 |
| 4-9 | Gpu | `IntelDisableAdaptiveVsync` | Intel：停用適應性垂直同步 | 停用適應性 V-Sync | GPU 登錄 | 是 |
| 4-10 | PowerManagement | `DisableHibernateAndFastStartup` | 停用休眠與快速啟動 | 可選只關快速啟動或兩者全關（powercfg＋登錄） | 登錄(HKLM)＋電源計畫＋休眠 | 是 |
| 4-11 | PowerManagement | `InstallOptimizerDuckPowerPlan` | 安裝高效能電源計畫 | 匯入自訂高效能電源計畫（.pow）並啟用 | 電源計畫 | 是 |
| 4-12 | PowerManagement | `DisablePowerSaving` | 停用省電設定 | 停用各裝置／系統的省電設定 | 登錄(HKLM) | 是 |
| 4-13 | SecurityAndPrivacy | `DisableTelemetry` | 停用遙測 | 關閉遙測登錄值與相關排程工作 | 登錄(HKLM+HKCU)＋服務＋排程工作 | 是 |
| 4-14 | SecurityAndPrivacy | `DisableErrorReporting` | 停用錯誤回報 | 關閉 Windows 錯誤回報（含排程工作） | 登錄(HKLM)＋服務＋排程工作 | 是 |
| 4-15 | SecurityAndPrivacy | `DisableCompatibilityAssistant` | 停用相容性助理服務 | 停用 PcaSvc 服務 | 服務 | 是 |
| 4-16 | SecurityAndPrivacy | `DisableLocationTracking` | 停用位置追蹤 | 關閉位置追蹤（含相關排程工作） | 登錄(HKLM+HKCU)＋服務＋排程工作 | 是 |
| 4-17 | SecurityAndPrivacy | `DisableHardwareSensors` | 停用硬體感應器 | 停用硬體感應器（位置／動作感應） | 登錄(HKLM)＋服務 | 是 |
| 4-18 | SecurityAndPrivacy | `DisableAutoLogger` | 停用 AutoLogger | 停用 ETW AutoLogger 自動記錄 | 登錄(HKLM) | 是 |
| 4-19 | SecurityAndPrivacy | `DisableDiagnosticAutoLoggers` | 停用診斷 AutoLogger | 停用診斷相關 AutoLogger | 登錄(HKLM) | 是 |
| 4-20 | SecurityAndPrivacy | `DisableFindMyDevice` | 停用尋找我的裝置 | 關閉尋找我的裝置功能 | 登錄(HKLM) | 是 |
| 4-21 | SecurityAndPrivacy | `DisableBitLockerAutoEncryption` | 停用 BitLocker 自動加密 | 防止裝置自動啟用 BitLocker 加密 | 登錄(HKLM) | 是 |
| 4-22 | UserExperience | `MaximizeUpdatePauseLimit` | 延長更新暫停上限 | 把 Windows Update 可暫停的時間拉到最長 | 登錄(HKLM) | 是 |
| 4-23 | Performance | `DisableBackgroundApps` | 停用背景 App | 關閉 App 在背景執行 | 登錄(HKLM+HKCU) | 是 |
| 4-24 | Performance | `ConsolidateServiceHosts` | 合併 Service Host | 依記憶體大小設定 SvcHost 分割閾值，減少 svchost 進程數 | 登錄(HKLM) | 是 |
| 4-25 | Performance | `OptimizeMultimediaScheduler` | 最佳化多媒體排程器 | 調整 MMCSS 多媒體排程設定 | 登錄(HKLM) | 是 |
| 4-26 | Performance | `DisableSearchWebView2` | 停用搜尋 WebView2 | 關閉 Windows Search 的 WebView2 元件（Win11） | 登錄(HKLM) | 是 |
| 4-27 | Performance | `DisableNicPowerSaving` | 停用網卡省電 | 逐網卡停用省電模式，降低網路延遲 | 裝置電源 | 是 |

## 第 5 批：最佳化 — Risky 級（3 項）

| # | 分類 | 原名 | 中文 | 作用 | 機制 | 需提權 |
|---|---|---|---|---|---|---|
| 5-1 | Gpu | `AmdDisablePowerGating` | AMD：停用電源閘控 | 停用 GPU 電源閘控，效能優先但可能不穩 | GPU 登錄 | 是 |
| 5-2 | Gpu | `NvidiaDisableDynamicPstate` | NVIDIA：停用動態 P-State | 停用動態電源狀態，鎖高效能、耗電增加 | GPU 登錄 | 是 |
| 5-3 | Performance | `DisableMemoryIntegrityHvci` | 停用記憶體完整性 HVCI | 關閉核心隔離記憶體完整性，換取效能、降低安全性 | 登錄(HKLM) | 是 |

## 第 5 批附帶：工具類（不在 109 項內，另議）

| 工具 | 作用 | 備註 |
|---|---|---|
| 系統儀表板 | CPU／RAM／GPU／磁碟／OS 資訊一覽 | 純顯示，不用提權 |
| 開機管理 | 列出開機啟動項目，可開關 | 與現有開機啟動功能重疊度高，可整合 |
| 排程工作管理 | 瀏覽／啟用／停用／刪除排程工作 | 需提權 |
| 磁碟清理 | 清暫存、快取、Windows Update 殘留、Prefetch、資源回收筒等 | 需提權（部分） |
| AppX 移除器 | 列出 AppX 套件，標 Safe／Caution，可選移除 | 需提權，風險最高，建議最後再評估 |

## 實作備註

- **平常不啟動**：最佳化／自訂都是一次性套用，引擎只在打開分頁、按下套用時才跑；沒開就不執行、不常駐。
- **提權**：純 HKCU 項目不需提權；HKLM／服務／排程／電源計畫需提權，走提權 helper 程序。
- **風險分級**：沿用對方分級（Safe／Moderate／Risky），UI 上標示；Risky 項目套用前多一次確認。
- **還原**：每項套用前先備份舊值；Windows 大更新可能把設定洗回預設值，要在說明裡寫清楚。
- **驗證**：Linux 這邊只能做型別檢查；每批 Windows 實測要在實機上跑，確認套用／還原／狀態偵測正確。
- **授權**：本清單為對照參考，Rust 實作全部重寫，不複製 optimizerDuck 程式碼；WinRestSetting 維持 MIT。
