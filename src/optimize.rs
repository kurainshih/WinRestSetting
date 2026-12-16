//! 最佳化／自訂引擎（v0.5，開發列表）。
//!
//! 參考 optimizerDuck v2.30.0 的設定內容（每項改了哪個登錄值、服務、
//! 排程工作、電源計畫），全部以 Rust 重新撰寫，不複製對方程式碼；
//! WinRestSetting 維持 MIT 授權。對照清單見 `docs/optimizer-plan.md`。
//!
//! 設計重點：
//! - 宣告式設定表：每項設定是一筆資料（名稱、說明、風險、登錄對照），
//!   引擎照表執行；新增一項只要加一筆資料，不用改引擎。
//! - 一次性套用：最佳化／自訂都是寫入後就結束，沒開就不執行、不常駐。
//! - 還原：第一次套用前把舊值備份到 `revert.json`，可一鍵還原。
//! - 提權：純 HKCU 項目不需提權；HKLM／服務／排程／電源計畫走提權
//!   helper（`elevate.rs`，重啟自己加 UAC），主程式本身不提權。
//! - 狀態偵測：每項顯示目前狀態（開／關／未知／不適用）。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// 登錄值
// ---------------------------------------------------------------------------

/// 登錄 hive。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Hive {
    Hkcu,
    Hklm,
    Hku,
}

impl Hive {
    // 第 3 批起用於顯示與日誌。
    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            Hive::Hkcu => "HKCU",
            Hive::Hklm => "HKLM",
            Hive::Hku => "HKU",
        }
    }
}

/// 設定表裡的登錄值。`Absent` 代表「值不存在」（讀取時）或
/// 「刪除該值」（寫入時）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RegValue {
    Dword(u32),
    Str(&'static str),
    Absent,
}

/// 實際從登錄讀到的值（`None` 代表值不存在）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StoredValue {
    Dword(u32),
    Str(String),
    /// 其他型別（例如 REG_BINARY、REG_MULTI_SZ）：狀態判為未知。
    /// 舊版的備份只記得「是別的型別」，還原時不知道原本的內容，所以不動它。
    Other,
    /// 備份用：原封不動的型別與內容（REG_EXPAND_SZ、REG_BINARY、REG_QWORD…），
    /// 還原時照原樣寫回去，不會把 REG_EXPAND_SZ 寫成 REG_SZ、也不會把值刪掉。
    Raw {
        vtype: u32,
        bytes: Vec<u8>,
    },
}

/// `RegValue` 是否符合實際讀到的值。
pub fn value_matches(expected: RegValue, actual: &Option<StoredValue>) -> bool {
    match (expected, actual) {
        (RegValue::Absent, None) => true,
        (RegValue::Dword(v), Some(StoredValue::Dword(w))) => v == *w,
        (RegValue::Str(s), Some(StoredValue::Str(t))) => s == t.as_str(),
        _ => false,
    }
}

/// 一筆登錄寫入。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegWrite {
    pub hive: Hive,
    pub path: &'static str,
    pub name: &'static str,
    pub value: RegValue,
}

/// 還原備份的一筆：套用前該目標的舊狀態。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum BackupEntry {
    /// 登錄值：`old = None` 代表套用前該值不存在。
    Value {
        hive: Hive,
        path: String,
        name: String,
        old: Option<StoredValue>,
    },
    /// 子機碼：`existed` 代表套用前該機碼是否存在，
    /// `default_old` 是機碼預設值（`None` 代表不存在）。
    /// `create_path` 是開時要建立的機碼，`delete_path` 是關時要刪除的機碼樹。
    Key {
        hive: Hive,
        create_path: String,
        delete_path: String,
        existed: bool,
        default_old: Option<String>,
        /// `create_path` 本身套用前是否存在（v0.13.1 起才記；舊備份是 `None`）。
        /// `delete_path` 存在但 `create_path` 不存在時（例如 CLSID 機碼在、底下的
        /// InprocServer32 不在），還原只能刪掉 `create_path`，不能把它建回來。
        #[serde(default)]
        create_existed: Option<bool>,
    },
    /// 服務：`old_startup = None` 代表套用前服務不存在。
    Service {
        name: String,
        old_startup: Option<ServiceStartup>,
    },
    /// 排程工作：`old_enabled` 代表套用前工作是否啟用；`existed = false` 代表
    /// 套用前這台電腦沒有這個工作（不同版本的 Windows 工作清單不一樣），還原時跳過。
    Task {
        path: String,
        old_enabled: bool,
        #[serde(default = "default_true")]
        existed: bool,
    },
    /// 電源計畫：`old_guid` 代表套用前作用中的電源計畫。
    PowerPlan { old_guid: String },
    /// USB 省電：每台 root hub 套用前的 Enable。
    UsbPower {
        states: Vec<crate::usbpower::UsbPowerState>,
    },
    /// 保留儲存空間：套用前是否啟用（DISM 設定）。
    ReservedStorage { old_enabled: bool },
    /// 外部命令改的系統設定（`powercfg /hibernate off`、`netsh ... teredo ...`）：
    /// 還原時執行的反向命令。套用前就已經是關的，就不會記這一筆。
    Command { program: String, args: Vec<String> },
}

fn default_true() -> bool {
    true
}

/// `revert.json` 的內容：每項設定第一次套用前的舊值。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RevertStore {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub items: HashMap<String, Vec<BackupEntry>>,
}

pub fn revert_path() -> PathBuf {
    crate::settings::settings_path().with_file_name("revert.json")
}

/// 讀 revert.json（只用來顯示；讀不懂就當成沒有備份）。要寫回去的地方用 `load_revert_checked`。
pub fn load_revert() -> RevertStore {
    load_revert_checked().unwrap_or_default()
}

/// 讀 revert.json；檔案壞掉或暫時讀不到時回傳錯誤，而不是當成空的——
/// 否則下一次存檔會把所有項目的舊值備份整個蓋掉，再也還原不了。
pub fn load_revert_checked() -> Result<RevertStore, String> {
    let path = revert_path();
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(RevertStore {
                version: 1,
                items: HashMap::new(),
            });
        }
        Err(e) => return Err(format!("讀取還原備份 {} 失敗：{e}", path.display())),
    };
    serde_json::from_str(&text).map_err(|e| {
        let bad = path.with_extension("json.bad");
        let _ = std::fs::copy(&path, &bad);
        format!(
            "還原備份 {} 讀不懂（{e}），已另存一份到 {}；為了不蓋掉舊值，先不套用新的設定。",
            path.display(),
            bad.display()
        )
    })
}

/// 原子寫入 revert.json（先寫暫存檔再改名）。
pub fn save_revert(store: &RevertStore) -> std::io::Result<()> {
    let path = revert_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(store)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tmp_path = path.with_extension("json.tmp");
    std::fs::write(&tmp_path, text)?;
    std::fs::rename(&tmp_path, path)
}

// ---------------------------------------------------------------------------
// 操作
// ---------------------------------------------------------------------------

/// 服務啟動類型（第 3 批起的服務操作用）。
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceStartup {
    Automatic,
    Manual,
    Disabled,
}

/// 引擎支援的操作類型（第 3 批以後才會用到服務／排程／電源計畫）。
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq)]
pub enum OptimizeOp {
    /// 寫入一個登錄值；`value = Absent` 時刪除該值。
    Registry(RegWrite),
    /// 寫入執行期才決定的登錄值（例如位元切換：讀到舊值後算出新值）。
    RegistryOwned {
        hive: Hive,
        path: String,
        name: String,
        value: OwnedRegValue,
    },
    /// 建立子機碼並把預設值設為 `default_value`。
    RegistryKeyCreate {
        hive: Hive,
        path: &'static str,
        default_value: &'static str,
    },
    /// 刪除整個子機碼樹。
    RegistryKeyDelete { hive: Hive, path: &'static str },
    /// 設定服務啟動類型。
    Service {
        name: &'static str,
        startup: ServiceStartup,
    },
    /// 啟用／停用排程工作（走 `schtasks`）。
    ScheduledTask { path: &'static str, enable: bool },
    /// 啟用已存在的電源計畫（走 `powercfg /setactive`）。
    PowerPlan { guid: &'static str },
    /// 執行內建命令。
    Shell {
        program: &'static str,
        args: &'static [&'static str],
    },
    /// USB 省電：把全部 USB root hub 的 Enable 設為 `enable`
    ///（走 WMI MSPower_DeviceEnable，不是登錄）。
    UsbPower { enable: bool },
}

/// 執行期決定的登錄值（owned 字串，靜態表用 `RegValue`）。
/// Dword 目前只在 Windows 動態項目用（例如 SvcHostSplitThresholdInKB）。
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq)]
pub enum OwnedRegValue {
    Dword(u32),
    Str(String),
    /// 刪除該值。
    Absent,
}

impl OptimizeOp {
    /// 這項操作是否需要管理員權限。
    /// 目前只在測試裡用（比對設定表的提權標示）；第 3 批 UI 會用。
    #[allow(dead_code)]
    pub fn needs_elevation(&self) -> bool {
        match self {
            OptimizeOp::Registry(w) => matches!(w.hive, Hive::Hklm | Hive::Hku),
            OptimizeOp::RegistryOwned { hive, .. } => matches!(hive, Hive::Hklm | Hive::Hku),
            OptimizeOp::RegistryKeyCreate { hive, .. }
            | OptimizeOp::RegistryKeyDelete { hive, .. } => {
                matches!(hive, Hive::Hklm | Hive::Hku)
            }
            OptimizeOp::Service { .. }
            | OptimizeOp::ScheduledTask { .. }
            | OptimizeOp::PowerPlan { .. }
            | OptimizeOp::UsbPower { .. } => true,
            OptimizeOp::Shell { .. } => false,
        }
    }
}

// ---------------------------------------------------------------------------
// 設定表
// ---------------------------------------------------------------------------

/// 風險等級（沿用 optimizerDuck 的分級，第 3 批最佳化項目用）。
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Risk {
    Safe,
    Moderate,
    Risky,
}

impl Risk {
    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            Risk::Safe => "Safe",
            Risk::Moderate => "Moderate",
            Risk::Risky => "Risky",
        }
    }
}

/// 開關型設定的一筆登錄對照。
#[derive(Debug, Clone, Copy)]
pub struct RegToggle {
    pub hive: Hive,
    pub path: &'static str,
    pub name: &'static str,
    /// 視為「開」的值集合（寫入時用第一個）。
    pub on: &'static [RegValue],
    /// 視為「關」的值集合（寫入時用第一個）。
    pub off: &'static [RegValue],
    /// 值不存在時視為哪個值（Windows 預設行為）。
    pub default: RegValue,
    /// 只在 Win10 套用（例如 BingSearch 的舊版登錄值）。
    pub win10_only: bool,
}

/// 下拉選項的一筆：選中時寫入 `writes`。
#[derive(Debug, Clone, Copy)]
pub struct ChoiceOption {
    pub label: &'static str,
    pub writes: &'static [RegWrite],
    /// 值不存在時視為此選項（Windows 預設行為）。
    pub missing_default: bool,
}

/// 位元開關型設定的一筆登錄對照（例如開機 Num Lock：讀目前值，
/// 只改其中一個 bit 再寫回，寫回時用字串型別）。
#[derive(Debug, Clone, Copy)]
pub struct RegBitToggle {
    pub hive: Hive,
    pub path: &'static str,
    pub name: &'static str,
    /// bit mask（例如 2）。
    pub bit: u32,
    /// 值不存在時視為開或關。
    pub default_on: bool,
}

/// 開關型設定的實作方式：多半是登錄值，少數是整個子機碼
/// （例如傳統右鍵選單：開＝建立 InprocServer32 機碼，關＝刪除），
/// 或位元切換（例如開機 Num Lock）。
#[derive(Debug, Clone, Copy)]
pub enum ToggleDef {
    Values(&'static [RegToggle]),
    Key {
        hive: Hive,
        create_path: &'static str,
        delete_path: &'static str,
        default_value: &'static str,
    },
    Bits(&'static [RegBitToggle]),
}

/// 自訂設定的一項（第 1／2 批）。最佳化項目（第 3 批起）用
/// `OptimizeItem`，結構相同、多了風險與操作清單。
#[derive(Debug, Clone, Copy)]
pub struct CustomizeItem {
    pub id: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    pub category: &'static str,
    pub section: &'static str,
    /// true = 開關，false = 下拉選項。
    pub is_toggle: bool,
    pub toggle: ToggleDef,
    pub options: &'static [ChoiceOption],
    /// Win10 用的下拉選項（與 `options` 不同時才填，例如工作列搜尋框）。
    pub options_win10: &'static [ChoiceOption],
    /// 只在 Win11 顯示。
    pub win11_only: bool,
    /// 需管理員權限（有 HKLM／HKU 目標）。
    pub needs_elevation: bool,
}

impl CustomizeItem {
    /// 這個項目在目前系統上是否適用。
    pub fn applicable(&self) -> bool {
        !(self.win11_only && !is_windows_11_or_greater())
    }

    /// 目前系統上適用的下拉選項（Win10 用 `options_win10`）。
    pub fn active_options(&self) -> &'static [ChoiceOption] {
        if !is_windows_11_or_greater() && !self.options_win10.is_empty() {
            self.options_win10
        } else {
            self.options
        }
    }

    /// 目前系統上適用的登錄開關（濾掉 Win10-only／Win11-only 的對照）。
    pub fn active_toggles(&self) -> Vec<RegToggle> {
        let ToggleDef::Values(toggles) = self.toggle else {
            return Vec::new();
        };
        let win11 = is_windows_11_or_greater();
        toggles
            .iter()
            .copied()
            .filter(|t| !t.win10_only || !win11)
            .collect()
    }

    /// 目前系統上適用的位元開關。
    pub fn active_bit_toggles(&self) -> Vec<RegBitToggle> {
        let ToggleDef::Bits(bits) = self.toggle else {
            return Vec::new();
        };
        bits.to_vec()
    }
}

/// 目前狀態快照：key 是 (hive, path, name)，值是讀到的值
/// （`None` 代表值不存在；快照裡沒有的 key 視為不存在）。
pub type Snapshot = HashMap<(Hive, String, String), Option<StoredValue>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemState {
    On,
    Off,
    /// 值處於中間狀態（例如多值開關只有部分符合）。
    Unknown,
    /// 不適用（條件不符，例如 Win11-only 項目跑在 Win10）。
    NotApplicable,
}

/// 依快照判斷一個開關的狀態（純函式，可單元測試）。
pub fn toggle_state(toggles: &[RegToggle], snap: &Snapshot) -> ItemState {
    if toggles.is_empty() {
        return ItemState::Unknown;
    }
    let mut any_on = false;
    let mut any_off = false;
    for t in toggles {
        let key = (t.hive, t.path.to_string(), t.name.to_string());
        let current = snap.get(&key).cloned().flatten();
        let effective = current.or_else(|| match t.default {
            RegValue::Absent => None,
            RegValue::Dword(v) => Some(StoredValue::Dword(v)),
            RegValue::Str(s) => Some(StoredValue::Str(s.to_string())),
        });
        if t.on.iter().any(|v| value_matches(*v, &effective)) {
            any_on = true;
        } else if t.off.iter().any(|v| value_matches(*v, &effective)) {
            any_off = true;
        } else {
            return ItemState::Unknown;
        }
    }
    match (any_on, any_off) {
        (true, false) => ItemState::On,
        (false, true) => ItemState::Off,
        _ => ItemState::Unknown,
    }
}

/// 依快照判斷一個位元開關的狀態（純函式，可單元測試）。
/// 全部 bit 都有＝開，全部都沒有＝關，否則未知。
pub fn bit_toggle_state(bits: &[RegBitToggle], snap: &Snapshot) -> ItemState {
    if bits.is_empty() {
        return ItemState::Unknown;
    }
    let mut any_on = false;
    let mut any_off = false;
    for b in bits {
        let key = (b.hive, b.path.to_string(), b.name.to_string());
        let current = snap.get(&key).cloned().flatten();
        let number = match current {
            Some(StoredValue::Dword(v)) => Some(v),
            Some(StoredValue::Str(s)) => s.parse::<u32>().ok(),
            _ => None,
        };
        let is_on = match number {
            Some(v) => v & b.bit != 0,
            None => b.default_on,
        };
        if is_on {
            any_on = true;
        } else {
            any_off = true;
        }
    }
    match (any_on, any_off) {
        (true, false) => ItemState::On,
        (false, true) => ItemState::Off,
        _ => ItemState::Unknown,
    }
}

/// 依快照判斷下拉選項目前選中的是第幾項（純函式，可單元測試）。
/// 沒有選項符合時回 `None`（未知）。
pub fn choice_state(options: &[ChoiceOption], snap: &Snapshot) -> Option<usize> {
    for (i, opt) in options.iter().enumerate() {
        let matches = opt.writes.iter().all(|w| {
            let key = (w.hive, w.path.to_string(), w.name.to_string());
            let current = snap.get(&key).cloned().flatten();
            if current.is_none() && opt.missing_default {
                return true;
            }
            value_matches(w.value, &current)
        });
        if matches {
            return Some(i);
        }
    }
    None
}

/// 依快照判斷一個自訂項目的狀態（純函式，可單元測試）。
pub fn item_state(item: &CustomizeItem, snap: &Snapshot) -> ItemState {
    if !item.applicable() {
        return ItemState::NotApplicable;
    }
    if item.is_toggle {
        match item.toggle {
            ToggleDef::Values(_) => toggle_state(&item.active_toggles(), snap),
            ToggleDef::Bits(_) => bit_toggle_state(&item.active_bit_toggles(), snap),
            ToggleDef::Key {
                hive, create_path, ..
            } => {
                // 子機碼存在＝開。快照裡以 (hive, create_path, "") 記錄機碼
                // 是否存在（Windows 讀取層寫入，見 `read_snapshot`）。
                let key = (hive, create_path.to_string(), String::new());
                match snap.get(&key).cloned().flatten() {
                    Some(StoredValue::Dword(1)) => ItemState::On,
                    Some(StoredValue::Dword(0)) => ItemState::Off,
                    _ => ItemState::Unknown,
                }
            }
        }
    } else {
        match choice_state(item.active_options(), snap) {
            Some(_) => ItemState::On,
            None => ItemState::Unknown,
        }
    }
}

pub fn item_by_id(id: &str) -> Option<&'static CustomizeItem> {
    CUSTOMIZE_ITEMS.iter().find(|item| item.id == id)
}

// ---------------------------------------------------------------------------
// 第 1 批：自訂 — Desktop（7）＋ Preferences（24）＝ 31 項
// 登錄值取自 optimizerDuck v2.30.0 的設定定義（只參考「改了什麼」），
// 全部以 Rust 重新表述。
// ---------------------------------------------------------------------------

pub(crate) const ADV: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
pub(crate) const HIDE_ICONS: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\HideDesktopIcons\\NewStartPanel";
pub(crate) const PERSONALIZE: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
pub(crate) const CDM: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager";
pub(crate) const SEARCH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Search";
pub(crate) const EXPLORER_POLICIES: &str = "Software\\Policies\\Microsoft\\Windows\\Explorer";

pub(crate) const fn tog(
    hive: Hive,
    path: &'static str,
    name: &'static str,
    on: &'static [RegValue],
    off: &'static [RegValue],
    default: RegValue,
) -> RegToggle {
    RegToggle {
        hive,
        path,
        name,
        on,
        off,
        default,
        win10_only: false,
    }
}

pub(crate) const fn toggle_item(
    id: &'static str,
    name: &'static str,
    desc: &'static str,
    category: &'static str,
    section: &'static str,
    toggle: ToggleDef,
    needs_elevation: bool,
) -> CustomizeItem {
    CustomizeItem {
        id,
        name,
        desc,
        category,
        section,
        is_toggle: true,
        toggle,
        options: &[],
        options_win10: &[],
        win11_only: false,
        needs_elevation,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) const fn choice_item(
    id: &'static str,
    name: &'static str,
    desc: &'static str,
    category: &'static str,
    section: &'static str,
    options: &'static [ChoiceOption],
    options_win10: &'static [ChoiceOption],
    needs_elevation: bool,
) -> CustomizeItem {
    CustomizeItem {
        id,
        name,
        desc,
        category,
        section,
        is_toggle: false,
        toggle: ToggleDef::Values(&[]),
        options,
        options_win10,
        win11_only: false,
        needs_elevation,
    }
}

pub(crate) const fn opt(
    label: &'static str,
    writes: &'static [RegWrite],
    missing_default: bool,
) -> ChoiceOption {
    ChoiceOption {
        label,
        writes,
        missing_default,
    }
}

/// 最佳化靜態操作輔助：登錄寫入。
pub(crate) const fn oreg(
    hive: Hive,
    path: &'static str,
    name: &'static str,
    value: RegValue,
) -> OptimizeOp {
    OptimizeOp::Registry(RegWrite {
        hive,
        path,
        name,
        value,
    })
}

/// 最佳化靜態操作輔助：服務啟動類型。
pub(crate) const fn osvc(name: &'static str, startup: ServiceStartup) -> OptimizeOp {
    OptimizeOp::Service { name, startup }
}

/// 最佳化靜態操作輔助：停用排程工作。
pub(crate) const fn otask(path: &'static str) -> OptimizeOp {
    OptimizeOp::ScheduledTask {
        path,
        enable: false,
    }
}

pub(crate) const fn wr(
    hive: Hive,
    path: &'static str,
    name: &'static str,
    value: RegValue,
) -> RegWrite {
    RegWrite {
        hive,
        path,
        name,
        value,
    }
}

pub(crate) const fn bit(
    hive: Hive,
    path: &'static str,
    name: &'static str,
    bit: u32,
    default_on: bool,
) -> RegBitToggle {
    RegBitToggle {
        hive,
        path,
        name,
        bit,
        default_on,
    }
}

/// 自訂完整清單（47 項：第 1 批 31＋第 2 批 16）。
pub use crate::opt_customize::CUSTOMIZE_ITEMS;
/// 最佳化完整清單（第 3～7 批，81 項）。
pub use crate::opt_table::OPTIMIZE_ITEMS;

// ---------------------------------------------------------------------------
// 條件判斷
// ---------------------------------------------------------------------------

/// 是否為 Windows 11（含）以上：CurrentBuildNumber >= 22000。
/// 非 Windows 回 false。
pub fn is_windows_11_or_greater() -> bool {
    #[cfg(windows)]
    {
        match read_value(
            Hive::Hklm,
            "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion",
            "CurrentBuildNumber",
        ) {
            Some(StoredValue::Str(s)) => s.parse::<u32>().map(|v| v >= 22000).unwrap_or(false),
            _ => false,
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

// ---------------------------------------------------------------------------
// 登錄讀寫（Windows：winreg；非 Windows：stub）
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn hive_key(hive: Hive) -> winreg::RegKey {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS};
    match hive {
        Hive::Hkcu => winreg::RegKey::predef(HKEY_CURRENT_USER),
        Hive::Hklm => winreg::RegKey::predef(HKEY_LOCAL_MACHINE),
        Hive::Hku => winreg::RegKey::predef(HKEY_USERS),
    }
}

#[cfg(windows)]
fn decode_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
        .trim_end_matches('\0')
        .to_string()
}

/// 讀一個登錄值；`None` 代表值不存在。其他型別回 `StoredValue::Other`。
#[cfg(windows)]
pub fn read_value(hive: Hive, path: &str, name: &str) -> Option<StoredValue> {
    use winreg::enums::{REG_DWORD, REG_EXPAND_SZ, REG_SZ};
    let sub = hive_key(hive).open_subkey(path).ok()?;
    let raw = sub.get_raw_value(name).ok()?;
    if raw.vtype == REG_DWORD && raw.bytes.len() >= 4 {
        let bytes: [u8; 4] = raw.bytes[0..4].try_into().ok()?;
        Some(StoredValue::Dword(u32::from_le_bytes(bytes)))
    } else if raw.vtype == REG_SZ || raw.vtype == REG_EXPAND_SZ {
        Some(StoredValue::Str(decode_utf16(&raw.bytes)))
    } else {
        Some(StoredValue::Other)
    }
}

#[cfg(not(windows))]
pub fn read_value(_hive: Hive, _path: &str, _name: &str) -> Option<StoredValue> {
    None
}

/// 備份用的讀取：只有 REG_DWORD 與 REG_SZ 用一般型別記，其他型別（包括 REG_EXPAND_SZ）
/// 連同原始位元組一起記下來，還原時才能一模一樣地寫回去。
#[cfg(windows)]
fn read_backup_value(hive: Hive, path: &str, name: &str) -> Option<StoredValue> {
    use winreg::enums::{REG_DWORD, REG_SZ};
    let sub = hive_key(hive).open_subkey(path).ok()?;
    let raw = sub.get_raw_value(name).ok()?;
    if raw.vtype == REG_DWORD && raw.bytes.len() == 4 {
        let bytes: [u8; 4] = raw.bytes[0..4].try_into().ok()?;
        Some(StoredValue::Dword(u32::from_le_bytes(bytes)))
    } else if raw.vtype == REG_SZ {
        Some(StoredValue::Str(decode_utf16(&raw.bytes)))
    } else {
        Some(StoredValue::Raw {
            vtype: raw.vtype as u32,
            bytes: raw.bytes.to_vec(),
        })
    }
}

#[cfg(not(windows))]
fn read_backup_value(_hive: Hive, _path: &str, _name: &str) -> Option<StoredValue> {
    None
}

#[cfg(windows)]
fn key_exists(hive: Hive, path: &str) -> bool {
    hive_key(hive).open_subkey(path).is_ok()
}

/// 檢查子機碼是否存在（非 Windows 永遠回 false）。
fn key_exists_checked(hive: Hive, path: &str) -> bool {
    #[cfg(windows)]
    {
        key_exists(hive, path)
    }
    #[cfg(not(windows))]
    {
        let _ = (hive, path);
        false
    }
}

#[cfg(windows)]
fn split_parent(path: &str) -> (&str, &str) {
    match path.rfind('\\') {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => ("", path),
    }
}

#[cfg(windows)]
fn write_reg_value_owned(
    hive: Hive,
    path: &str,
    name: &str,
    value: &OwnedRegValue,
) -> Result<(), String> {
    let (sub, _) = hive_key(hive)
        .create_subkey(path)
        .map_err(|e| e.to_string())?;
    match value {
        OwnedRegValue::Dword(v) => sub.set_value(name, v).map_err(|e| e.to_string()),
        OwnedRegValue::Str(s) => sub.set_value(name, s).map_err(|e| e.to_string()),
        OwnedRegValue::Absent => match sub.delete_value(name) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        },
    }
}

#[cfg(not(windows))]
#[allow(dead_code)]
fn write_reg_value_owned(
    _hive: Hive,
    _path: &str,
    _name: &str,
    _value: &OwnedRegValue,
) -> Result<(), String> {
    Err("最佳化／自訂僅支援 Windows".to_string())
}

#[cfg(windows)]
fn write_reg_value(w: &RegWrite) -> Result<(), String> {
    let (sub, _) = hive_key(w.hive)
        .create_subkey(w.path)
        .map_err(|e| e.to_string())?;
    match w.value {
        RegValue::Dword(v) => sub.set_value(w.name, &v).map_err(|e| e.to_string()),
        RegValue::Str(s) => sub.set_value(w.name, &s).map_err(|e| e.to_string()),
        RegValue::Absent => {
            // 值本來就不存在也算成功。
            match sub.delete_value(w.name) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        }
    }
}

#[cfg(windows)]
fn create_key_with_default(hive: Hive, path: &str, default_value: &str) -> Result<(), String> {
    let (sub, _) = hive_key(hive)
        .create_subkey(path)
        .map_err(|e| e.to_string())?;
    // 空字串名稱＝機碼的預設值。
    sub.set_value("", &default_value).map_err(|e| e.to_string())
}

/// 執行一個操作。
#[cfg(windows)]
pub fn run_op(op: &OptimizeOp) -> Result<(), String> {
    match op {
        OptimizeOp::Registry(w) => write_reg_value(w),
        OptimizeOp::RegistryOwned {
            hive,
            path,
            name,
            value,
        } => write_reg_value_owned(*hive, path, name, value),
        OptimizeOp::RegistryKeyCreate {
            hive,
            path,
            default_value,
        } => create_key_with_default(*hive, path, default_value),
        OptimizeOp::RegistryKeyDelete { hive, path } => {
            // 以父機碼為準刪除子機碼樹。
            let (parent, leaf) = split_parent(path);
            if parent.is_empty() {
                return Err("無法刪除 hive 根機碼".to_string());
            }
            match hive_key(*hive)
                .open_subkey(parent)
                .map_err(|e| e.to_string())?
                .delete_subkey_all(leaf)
            {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        }
        OptimizeOp::Service { name, startup } => set_service_startup(name, *startup),
        OptimizeOp::ScheduledTask { path, enable } => set_task_enabled(path, *enable),
        OptimizeOp::PowerPlan { guid } => activate_power_plan(guid),
        OptimizeOp::UsbPower { enable } => {
            let (changed, failed) = if *enable {
                crate::usbpower::enable_all()
            } else {
                crate::usbpower::disable_all()
            };
            if failed.is_empty() {
                let _ = changed;
                Ok(())
            } else {
                Err(format!(
                    "USB 省電：改了 {changed} 台，{} 台寫入被拒：{}",
                    failed.len(),
                    failed.join("、")
                ))
            }
        }
        OptimizeOp::Shell { program, args } => {
            let output = crate::process::command(program)
                .args(*args)
                .output()
                .map_err(|e| e.to_string())?;
            if output.status.success() {
                Ok(())
            } else {
                Err(format!("{program} 執行失敗（exit {}）", output.status))
            }
        }
    }
}

#[cfg(not(windows))]
pub fn run_op(_op: &OptimizeOp) -> Result<(), String> {
    Err("最佳化／自訂僅支援 Windows".to_string())
}

/// 依序執行操作，遇到第一個錯誤就停。
pub fn run_ops(ops: &[OptimizeOp]) -> Result<(), String> {
    for op in ops {
        run_op(op)?;
    }
    Ok(())
}

/// 啟用／停用排程工作（Task Scheduler COM 介面）。工作不存在（這版 Windows 沒有）就跳過。
///
/// 以前走 `schtasks /Change`，錯誤訊息是主控台字碼頁、而且工作不存在時整項失敗。
#[cfg(windows)]
pub fn set_task_enabled(path: &str, enable: bool) -> Result<(), String> {
    use windows::Win32::Foundation::{VARIANT_FALSE, VARIANT_TRUE};
    let task = match scheduled_task(path) {
        Ok(Some(task)) => task,
        Ok(None) => return Ok(()),
        Err(e) => return Err(format!("排程工作 {path}：{e}")),
    };
    unsafe { task.SetEnabled(if enable { VARIANT_TRUE } else { VARIANT_FALSE }) }.map_err(|e| {
        format!(
            "排程工作 {path} 無法{}：{e}",
            if enable { "啟用" } else { "停用" }
        )
    })
}

/// 用 Task Scheduler COM 介面打開一個排程工作；工作（或它的資料夾）不存在回 `Ok(None)`。
#[cfg(windows)]
fn scheduled_task(
    path: &str,
) -> Result<Option<windows::Win32::System::TaskScheduler::IRegisteredTask>, String> {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::System::TaskScheduler::{ITaskService, TaskScheduler};
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::BSTR;

    crate::com::ensure();
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| e.to_string())?;
        let empty = VARIANT::default();
        service
            .Connect(&empty, &empty, &empty, &empty)
            .map_err(|e| e.to_string())?;
        let root = service
            .GetFolder(&BSTR::from("\\"))
            .map_err(|e| e.to_string())?;
        match root.GetTask(&BSTR::from(path)) {
            Ok(task) => Ok(Some(task)),
            Err(e)
                if e.code() == ERROR_FILE_NOT_FOUND.to_hresult()
                    || e.code() == ERROR_PATH_NOT_FOUND.to_hresult() =>
            {
                Ok(None)
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(not(windows))]
pub fn set_task_enabled(_path: &str, _enable: bool) -> Result<(), String> {
    Err("最佳化／自訂僅支援 Windows".to_string())
}

/// 啟用電源計畫（電源管理 API，owned 字串 GUID）。
#[cfg(windows)]
pub fn activate_power_plan(guid: &str) -> Result<(), String> {
    use windows::Win32::System::Power::PowerSetActiveScheme;
    let parsed = parse_guid(guid).ok_or_else(|| format!("無效的電源計畫 GUID：{guid}"))?;
    let code = unsafe { PowerSetActiveScheme(None, Some(&parsed)) };
    if code.is_ok() {
        Ok(())
    } else {
        Err(format!("切換電源計畫失敗（錯誤碼 {}）", code.0))
    }
}

/// `8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c`（可有大括號）→ GUID。
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_guid(text: &str) -> Option<windows_core_guid::Guid> {
    let hex: String = text
        .trim()
        .trim_matches(|c| c == '{' || c == '}')
        .chars()
        .filter(|c| *c != '-')
        .collect();
    if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u128::from_str_radix(&hex, 16)
        .ok()
        .map(windows_core_guid::Guid::from_u128)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn format_guid(guid: &windows_core_guid::Guid) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        guid.data1,
        guid.data2,
        guid.data3,
        guid.data4[0],
        guid.data4[1],
        guid.data4[2],
        guid.data4[3],
        guid.data4[4],
        guid.data4[5],
        guid.data4[6],
        guid.data4[7]
    )
}

/// GUID 型別：Windows 用 windows-core 的，其他平台（只有單元測試會用到）自己定義一個同樣欄位的。
#[cfg(windows)]
mod windows_core_guid {
    pub type Guid = windows::core::GUID;
}
#[cfg(not(windows))]
#[allow(dead_code)]
mod windows_core_guid {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Guid {
        pub data1: u32,
        pub data2: u16,
        pub data3: u16,
        pub data4: [u8; 8],
    }
    impl Guid {
        pub const fn from_u128(uuid: u128) -> Self {
            Self {
                data1: (uuid >> 96) as u32,
                data2: (uuid >> 80 & 0xffff) as u16,
                data3: (uuid >> 64 & 0xffff) as u16,
                data4: (uuid as u64).to_be_bytes(),
            }
        }
    }
}

#[cfg(not(windows))]
pub fn activate_power_plan(_guid: &str) -> Result<(), String> {
    Err("最佳化／自訂僅支援 Windows".to_string())
}

/// 查詢服務目前的啟動類型；`Ok(None)` 代表服務不存在。
#[cfg(windows)]
pub fn query_service_startup(name: &str) -> Result<Option<ServiceStartup>, String> {
    use windows::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QUERY_SERVICE_CONFIGW,
        SC_MANAGER_CONNECT, SERVICE_AUTO_START, SERVICE_DEMAND_START, SERVICE_DISABLED,
        SERVICE_QUERY_CONFIG,
    };
    use windows::core::{HSTRING, PCWSTR};

    unsafe {
        let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)
            .map_err(|e| e.to_string())?;
        let result = (|| {
            let svc = match OpenServiceW(scm, &HSTRING::from(name), SERVICE_QUERY_CONFIG) {
                Ok(svc) => svc,
                Err(e) => {
                    // 服務不存在（ERROR_SERVICE_DOES_NOT_EXIST）。windows-rs 的錯誤碼是
                    // HRESULT（0x8007041C），不能直接跟 1060 比。
                    if is_service_missing(&e) {
                        return Ok(None);
                    }
                    return Err(e.to_string());
                }
            };
            let r = (|| {
                let mut buf = vec![0u8; 8192];
                let mut needed: u32 = 0;
                let ok = windows::Win32::System::Services::QueryServiceConfigW(
                    svc,
                    Some(buf.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW),
                    buf.len() as u32,
                    &mut needed,
                );
                if ok.is_err() {
                    return Err("QueryServiceConfigW 失敗".to_string());
                }
                let cfg = &*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW);
                let startup = if cfg.dwStartType == SERVICE_AUTO_START {
                    ServiceStartup::Automatic
                } else if cfg.dwStartType == SERVICE_DEMAND_START {
                    ServiceStartup::Manual
                } else if cfg.dwStartType == SERVICE_DISABLED {
                    ServiceStartup::Disabled
                } else {
                    return Err(format!("未知的服務啟動類型：{}", cfg.dwStartType.0));
                };
                Ok(Some(startup))
            })();
            let _ = CloseServiceHandle(svc);
            r
        })();
        let _ = CloseServiceHandle(scm);
        result
    }
}

#[cfg(not(windows))]
pub fn query_service_startup(_name: &str) -> Result<Option<ServiceStartup>, String> {
    Ok(None)
}

/// 查詢排程工作是否啟用；`Ok(None)` 代表工作不存在或沒有權限讀。
///
/// 以前解析 `schtasks /Query` 的文字，只認英文欄位名稱（`TaskName:`、`Status:`），
/// 輸出又是主控台字碼頁：中文 Windows 上一律查不到，每個排程類項目都顯示「未知」，
/// 提權執行時備份也一律記成「原本啟用」。改用 COM 介面直接讀 `Enabled`，跟語系無關。
#[cfg(windows)]
pub fn query_task_enabled(path: &str) -> Result<Option<bool>, String> {
    match scheduled_task(path) {
        Ok(Some(task)) => Ok(unsafe { task.Enabled() }.ok().map(|v| v.as_bool())),
        Ok(None) => Ok(None),
        // 一般權限讀不到部分系統工作（拒絕存取）：當成查不到。
        Err(_) => Ok(None),
    }
}

/// 以前用來一次查全部排程工作；COM 介面每個工作只要幾毫秒，不需要快取了。
pub fn warm_task_cache() {}

#[cfg(not(windows))]
pub fn query_task_enabled(_path: &str) -> Result<Option<bool>, String> {
    Ok(None)
}

/// 查詢作用中的電源計畫，回傳 (GUID, 名稱)；查不到回 `None`。
///
/// 用電源管理 API，不解析 `powercfg` 的文字：`powercfg` 的輸出是主控台字碼頁，
/// 英文 Windows 上中文的計畫名稱會變成問號，「WinRestSetting 高效能」永遠比對不到。
#[cfg(windows)]
pub fn query_active_power_plan() -> Result<Option<(String, String)>, String> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::System::Power::PowerGetActiveScheme;
    let mut active: *mut windows::core::GUID = std::ptr::null_mut();
    let code = unsafe { PowerGetActiveScheme(None, &mut active) };
    if code.is_err() || active.is_null() {
        return Ok(None);
    }
    let guid = unsafe { *active };
    unsafe {
        let _ = LocalFree(Some(HLOCAL(active as *mut _)));
    }
    Ok(Some((format_guid(&guid), power_plan_name(&guid))))
}

/// 電源計畫的顯示名稱（讀不到回空字串）。
#[cfg(windows)]
fn power_plan_name(guid: &windows::core::GUID) -> String {
    use windows::Win32::System::Power::PowerReadFriendlyName;
    let mut size: u32 = 0;
    unsafe {
        let _ = PowerReadFriendlyName(None, Some(guid), None, None, None, &mut size);
    }
    if size == 0 {
        return String::new();
    }
    let mut buffer = vec![0u8; size as usize];
    let code = unsafe {
        PowerReadFriendlyName(
            None,
            Some(guid),
            None,
            None,
            Some(buffer.as_mut_ptr()),
            &mut size,
        )
    };
    if code.is_err() {
        return String::new();
    }
    let units: Vec<u16> = buffer
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// 列出所有電源計畫的 GUID。
#[cfg(windows)]
fn power_plans() -> Vec<windows::core::GUID> {
    use windows::Win32::System::Power::{ACCESS_SCHEME, PowerEnumerate};
    let mut plans = Vec::new();
    for index in 0..64u32 {
        let mut guid = windows::core::GUID::zeroed();
        let mut size = std::mem::size_of::<windows::core::GUID>() as u32;
        let code = unsafe {
            PowerEnumerate(
                None,
                None,
                None,
                ACCESS_SCHEME,
                index,
                Some(&mut guid as *mut windows::core::GUID as *mut u8),
                &mut size,
            )
        };
        if code.is_err() {
            break;
        }
        plans.push(guid);
    }
    plans
}

/// 我們建立過的「WinRestSetting 高效能」計畫（不在使用中的才刪）。
#[cfg(windows)]
fn remove_installed_power_plans() {
    use windows::Win32::System::Power::PowerDeleteScheme;
    let active = query_active_power_plan().ok().flatten().map(|(g, _)| g);
    for guid in power_plans() {
        if power_plan_name(&guid) == POWER_PLAN_NAME
            && active.as_deref() != Some(format_guid(&guid).as_str())
        {
            unsafe {
                let _ = PowerDeleteScheme(None, &guid);
            }
        }
    }
}

#[cfg(not(windows))]
fn remove_installed_power_plans() {}

#[cfg(not(windows))]
pub fn query_active_power_plan() -> Result<Option<(String, String)>, String> {
    Ok(None)
}

/// 解析 `powercfg /getactivescheme` 的輸出：
/// `Power Scheme GUID: 8c5e7fda-... (High performance)`。
/// 純函式，可單元測試。只在 Windows 用（Linux 的查詢是 stub）。
#[allow(dead_code)]
pub fn parse_power_scheme(text: &str) -> Option<(String, String)> {
    let guid_marker = "GUID:";
    let start = text.find(guid_marker)? + guid_marker.len();
    let rest = text[start..].trim_start();
    let guid: String = rest.chars().take(36).collect();
    if guid.len() != 36 {
        return None;
    }
    let name = rest
        .find('(')
        .and_then(|i| {
            rest[i + 1..]
                .find(')')
                .map(|j| rest[i + 1..i + 1 + j].to_string())
        })
        .unwrap_or_default();
    Some((guid, name))
}

#[cfg(windows)]
fn set_service_startup(name: &str, startup: ServiceStartup) -> Result<(), String> {
    use windows::Win32::System::Services::{
        ChangeServiceConfigW, CloseServiceHandle, ENUM_SERVICE_TYPE, OpenSCManagerW, OpenServiceW,
        SC_MANAGER_CONNECT, SERVICE_AUTO_START, SERVICE_CHANGE_CONFIG, SERVICE_DEMAND_START,
        SERVICE_DISABLED, SERVICE_ERROR, SERVICE_NO_CHANGE,
    };
    use windows::core::{HSTRING, PCWSTR};

    unsafe {
        let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)
            .map_err(|e| e.to_string())?;
        let result = (|| {
            let svc = match OpenServiceW(scm, &HSTRING::from(name), SERVICE_CHANGE_CONFIG) {
                Ok(svc) => svc,
                // 這版 Windows 沒有這個服務（例如家用版沒有 AppVClient、新版拿掉了 DcpSvc）：
                // 沒東西可改，跳過，不要讓整個項目在中途停下來。
                Err(e) if is_service_missing(&e) => return Ok(()),
                Err(e) => return Err(e.to_string()),
            };
            let start_type = match startup {
                ServiceStartup::Automatic => SERVICE_AUTO_START,
                ServiceStartup::Manual => SERVICE_DEMAND_START,
                ServiceStartup::Disabled => SERVICE_DISABLED,
            };
            let r = ChangeServiceConfigW(
                svc,
                ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
                start_type,
                SERVICE_ERROR(SERVICE_NO_CHANGE),
                PCWSTR::null(),
                PCWSTR::null(),
                None,
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
            );
            let _ = CloseServiceHandle(svc);
            r.map_err(|e| e.to_string())
        })();
        let _ = CloseServiceHandle(scm);
        result
    }
}

#[cfg(windows)]
fn is_service_missing(error: &windows::core::Error) -> bool {
    use windows::Win32::Foundation::ERROR_SERVICE_DOES_NOT_EXIST;
    error.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult()
}

#[cfg(not(windows))]
fn set_service_startup(_name: &str, _startup: ServiceStartup) -> Result<(), String> {
    Err("最佳化／自訂僅支援 Windows".to_string())
}

/// 通知 Explorer／系統設定已變更（盡力而為，失敗忽略）。
#[cfg(windows)]
pub fn broadcast_setting_change() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    unsafe {
        let mut _result: usize = 0;
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            5000,
            Some(&mut _result),
        );
    }
}

#[cfg(not(windows))]
pub fn broadcast_setting_change() {}

// ---------------------------------------------------------------------------
// 快照、備份、套用、還原
// ---------------------------------------------------------------------------

/// 讀一個自訂項目的全部目標目前狀態。
pub fn snapshot_for(item: &CustomizeItem) -> Snapshot {
    let mut snap = Snapshot::new();
    if item.is_toggle {
        match item.toggle {
            ToggleDef::Values(_) => {
                for t in item.active_toggles() {
                    let key = (t.hive, t.path.to_string(), t.name.to_string());
                    snap.insert(key, read_value(t.hive, t.path, t.name));
                }
            }
            ToggleDef::Bits(_) => {
                for b in item.active_bit_toggles() {
                    let key = (b.hive, b.path.to_string(), b.name.to_string());
                    snap.insert(key, read_value(b.hive, b.path, b.name));
                }
            }
            ToggleDef::Key {
                hive, create_path, ..
            } => {
                #[cfg(windows)]
                let exists = key_exists(hive, create_path);
                #[cfg(not(windows))]
                let exists = false;
                snap.insert(
                    (hive, create_path.to_string(), String::new()),
                    Some(StoredValue::Dword(u32::from(exists))),
                );
            }
        }
    } else {
        for opt in item.active_options() {
            for w in opt.writes {
                let key = (w.hive, w.path.to_string(), w.name.to_string());
                snap.insert(key, read_value(w.hive, w.path, w.name));
            }
        }
    }
    snap
}

/// 一個項目的全部操作目標（備份用）。
fn backup_entries(item: &CustomizeItem) -> Vec<BackupEntry> {
    let mut entries = Vec::new();
    if item.is_toggle {
        match item.toggle {
            ToggleDef::Values(_) => {
                for t in item.active_toggles() {
                    entries.push(BackupEntry::Value {
                        hive: t.hive,
                        path: t.path.to_string(),
                        name: t.name.to_string(),
                        old: read_backup_value(t.hive, t.path, t.name),
                    });
                }
            }
            ToggleDef::Bits(_) => {
                for b in item.active_bit_toggles() {
                    entries.push(BackupEntry::Value {
                        hive: b.hive,
                        path: b.path.to_string(),
                        name: b.name.to_string(),
                        old: read_backup_value(b.hive, b.path, b.name),
                    });
                }
            }
            ToggleDef::Key {
                hive,
                create_path,
                delete_path,
                ..
            } => {
                #[cfg(windows)]
                let existed = key_exists(hive, delete_path);
                #[cfg(not(windows))]
                let existed = false;
                #[cfg(windows)]
                let default_old = match read_value(hive, create_path, "") {
                    Some(StoredValue::Str(s)) => Some(s),
                    _ => None,
                };
                #[cfg(not(windows))]
                let default_old = None;
                entries.push(BackupEntry::Key {
                    hive,
                    create_path: create_path.to_string(),
                    delete_path: delete_path.to_string(),
                    existed,
                    default_old,
                    create_existed: Some(key_exists_checked(hive, create_path)),
                });
            }
        }
    } else {
        for opt in item.active_options() {
            for w in opt.writes {
                entries.push(BackupEntry::Value {
                    hive: w.hive,
                    path: w.path.to_string(),
                    name: w.name.to_string(),
                    old: read_backup_value(w.hive, w.path, w.name),
                });
            }
        }
    }
    entries
}

/// 第一次套用前備份舊值（已有備份就不覆蓋）。
fn ensure_backup(item: &CustomizeItem) -> Result<(), String> {
    let mut store = load_revert_checked()?;
    if store.items.contains_key(item.id) {
        return Ok(());
    }
    store
        .items
        .insert(item.id.to_string(), backup_entries(item));
    save_revert(&store).map_err(|e| e.to_string())
}

fn ops_for_toggle(item: &CustomizeItem, on: bool) -> Vec<OptimizeOp> {
    let mut ops = Vec::new();
    match item.toggle {
        ToggleDef::Values(_) => {
            for t in item.active_toggles() {
                let values = if on { t.on } else { t.off };
                if let Some(&value) = values.first() {
                    ops.push(OptimizeOp::Registry(RegWrite {
                        hive: t.hive,
                        path: t.path,
                        name: t.name,
                        value,
                    }));
                }
            }
        }
        ToggleDef::Bits(_) => {
            for b in item.active_bit_toggles() {
                let current = match read_value(b.hive, b.path, b.name) {
                    Some(StoredValue::Dword(v)) => v,
                    Some(StoredValue::Str(s)) => s.parse::<u32>().unwrap_or(0),
                    _ => 0,
                };
                let next = if on {
                    current | b.bit
                } else {
                    current & !b.bit
                };
                // 跟 optimizerDuck 一致：位元值以字串型別寫回。
                ops.push(OptimizeOp::RegistryOwned {
                    hive: b.hive,
                    path: b.path.to_string(),
                    name: b.name.to_string(),
                    value: OwnedRegValue::Str(next.to_string()),
                });
            }
        }
        ToggleDef::Key {
            hive,
            create_path,
            delete_path,
            default_value,
        } => {
            if on {
                ops.push(OptimizeOp::RegistryKeyCreate {
                    hive,
                    path: create_path,
                    default_value,
                });
            } else {
                ops.push(OptimizeOp::RegistryKeyDelete {
                    hive,
                    path: delete_path,
                });
            }
        }
    }
    ops
}

fn ops_for_choice(item: &CustomizeItem, index: usize) -> Vec<OptimizeOp> {
    let Some(opt) = item.active_options().get(index) else {
        return Vec::new();
    };
    opt.writes
        .iter()
        .map(|w| OptimizeOp::Registry(*w))
        .collect()
}

/// 套用一個開關型自訂項目。
pub fn apply_customize(id: &str, on: bool) -> Result<String, String> {
    let item = item_by_id(id).ok_or_else(|| format!("找不到設定：{id}"))?;
    if !item.applicable() {
        return Err("此設定不適用於目前系統".to_string());
    }
    ensure_backup(item)?;
    let ops = ops_for_toggle(item, on);
    run_ops(&ops)?;
    broadcast_setting_change();
    Ok(if on {
        format!("已開啟「{}」", item.name)
    } else {
        format!("已關閉「{}」", item.name)
    })
}

/// 套用一個下拉型自訂項目（選第 `index` 個選項）。
pub fn apply_choice(id: &str, index: usize) -> Result<String, String> {
    let item = item_by_id(id).ok_or_else(|| format!("找不到設定：{id}"))?;
    if !item.applicable() {
        return Err("此設定不適用於目前系統".to_string());
    }
    let Some(opt) = item.active_options().get(index) else {
        return Err("選項不存在".to_string());
    };
    ensure_backup(item)?;
    run_ops(&ops_for_choice(item, index))?;
    broadcast_setting_change();
    Ok(format!("「{}」已設為「{}」", item.name, opt.label))
}

/// 還原一個項目的備份（回到第一次套用前的舊值）。
pub fn revert_customize(id: &str) -> Result<String, String> {
    let item = item_by_id(id).ok_or_else(|| format!("找不到設定：{id}"))?;
    revert_item(id, item.name)
}

/// 還原一個項目：每一筆都試，失敗的那幾筆留在 revert.json 裡，下次還能再還原。
fn revert_item(id: &str, name: &str) -> Result<String, String> {
    let mut store = load_revert_checked()?;
    let Some(entries) = store.items.remove(id) else {
        return Err(format!("「{name}」沒有備份可還原"));
    };
    let (failed, errors) = restore_entries(&entries);
    if !failed.is_empty() {
        store.items.insert(id.to_string(), failed);
    }
    save_revert(&store).map_err(|e| e.to_string())?;
    broadcast_setting_change();
    if errors.is_empty() {
        Ok(format!("已還原「{name}」"))
    } else {
        Err(format!(
            "「{name}」有 {} 筆沒有還原成功（下次還可以再試）：{}",
            errors.len(),
            errors.join("；")
        ))
    }
}

/// 還原全部有備份的項目（自訂＋最佳化共用同一個 revert.json），回傳成功還原的項數。
/// 某一項失敗不會中斷其他項；失敗的部分留在 revert.json 裡。
pub fn revert_all_items() -> Result<usize, String> {
    let mut store = load_revert_checked()?;
    let mut ids: Vec<String> = store.items.keys().cloned().collect();
    // 固定順序：同一個登錄值被兩個項目改過時，每次還原的結果一樣。
    ids.sort();
    let mut count = 0;
    let mut errors = Vec::new();
    for id in ids {
        let Some(entries) = store.items.remove(&id) else {
            continue;
        };
        let (failed, item_errors) = restore_entries(&entries);
        if failed.is_empty() {
            count += 1;
        } else {
            store.items.insert(id.clone(), failed);
            errors.push(format!("{id}：{}", item_errors.join("；")));
        }
    }
    save_revert(&store).map_err(|e| e.to_string())?;
    broadcast_setting_change();
    if errors.is_empty() {
        Ok(count)
    } else {
        Err(format!(
            "已還原 {count} 項，{} 項沒有完全還原（下次還可以再試）：{}",
            errors.len(),
            errors.join("｜")
        ))
    }
}

/// 有沒有備份要用管理員權限才能還原（HKLM、服務、排程、電源計畫…）。
pub fn revert_all_needs_elevation() -> bool {
    let Ok(store) = load_revert_checked() else {
        return false;
    };
    store.items.values().flatten().any(|entry| match entry {
        BackupEntry::Value { hive, .. } | BackupEntry::Key { hive, .. } => *hive != Hive::Hkcu,
        _ => true,
    })
}

/// 這個項目有沒有還原備份（狀態判斷不出來時，用來決定按一下是「套用」還是「還原」）。
pub fn has_backup(id: &str) -> bool {
    load_revert().items.contains_key(id)
}

/// 逐筆還原；回傳（還原失敗的那幾筆, 錯誤訊息）。
fn restore_entries(entries: &[BackupEntry]) -> (Vec<BackupEntry>, Vec<String>) {
    let mut failed = Vec::new();
    let mut errors = Vec::new();
    // 反過來還原：同一個目標在一個項目裡出現兩次時，最後留下的是最早的舊值。
    for entry in entries.iter().rev() {
        if let Err(e) = restore_entry(entry) {
            failed.push(entry.clone());
            errors.push(e);
        }
    }
    failed.reverse();
    errors.reverse();
    (failed, errors)
}

fn restore_entry(entry: &BackupEntry) -> Result<(), String> {
    match entry {
        BackupEntry::Value {
            hive,
            path,
            name,
            old,
        } => restore_value(*hive, path, name, old),
        BackupEntry::Key {
            hive,
            create_path,
            delete_path,
            existed,
            default_old,
            create_existed,
        } => match create_existed {
            // 新版備份：分得出 create_path 與 delete_path 各自原本在不在。
            Some(true) => restore_key_with_default(*hive, create_path, default_old.as_deref()),
            Some(false) if *existed => delete_key_tree_owned(*hive, create_path),
            Some(false) => delete_key_tree_owned(*hive, delete_path),
            // 舊版備份：照原本的做法。
            None if *existed => restore_key_with_default(
                *hive,
                create_path,
                Some(default_old.as_deref().unwrap_or("")),
            ),
            None => delete_key_tree_owned(*hive, delete_path),
        },
        BackupEntry::Service { name, old_startup } => match old_startup {
            Some(startup) => set_service_startup(name, *startup),
            None => Ok(()),
        },
        BackupEntry::Task {
            path,
            old_enabled,
            existed,
        } => {
            if *existed {
                set_task_enabled(path, *old_enabled)
            } else {
                Ok(())
            }
        }
        BackupEntry::PowerPlan { old_guid } => {
            activate_power_plan(old_guid)?;
            // 我們建立的「WinRestSetting 高效能」已經沒在用了，順手刪掉，免得每套用一次
            // 電源選項裡就多一個。
            remove_installed_power_plans();
            Ok(())
        }
        BackupEntry::UsbPower { states } => {
            let (_changed, failed) = crate::usbpower::restore(states);
            if failed.is_empty() {
                Ok(())
            } else {
                Err(format!("USB 省電還原失敗：{}", failed.join("、")))
            }
        }
        BackupEntry::ReservedStorage { old_enabled } => set_reserved_storage(*old_enabled),
        BackupEntry::Command { program, args } => run_restore_command(program, args),
    }
}

/// 還原時允許執行的指令：只有 `shell_backup` 會產生的這幾個。
/// revert.json 放在使用者資料夾、一般權限就改得到，而「還原全部」可能以系統管理員執行，
/// 所以不照檔案內容執行任意指令。
fn is_allowed_restore_command(program: &str, args: &[String]) -> bool {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    matches!(
        (program, args.as_slice()),
        ("powercfg", ["/hibernate", "on"])
            | ("netsh", ["interface", "teredo", "set", "state", "default"])
    )
}

#[cfg(windows)]
fn run_restore_command(program: &str, args: &[String]) -> Result<(), String> {
    if !is_allowed_restore_command(program, args) {
        return Err(format!("備份裡有不認得的還原指令：{program}"));
    }
    let output = crate::process::command(program)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{program} {} 失敗：{}",
            args.join(" "),
            crate::process::decode_output(&output.stdout).trim()
        ))
    }
}

#[cfg(not(windows))]
fn run_restore_command(program: &str, args: &[String]) -> Result<(), String> {
    let _ = is_allowed_restore_command(program, args);
    Err("最佳化／自訂僅支援 Windows".to_string())
}

/// 還原一筆登錄值（owned 字串路徑，`old = None` 代表刪掉該值）。
#[cfg(windows)]
fn restore_value(
    hive: Hive,
    path: &str,
    name: &str,
    old: &Option<StoredValue>,
) -> Result<(), String> {
    match old {
        Some(StoredValue::Dword(v)) => {
            let (sub, _) = hive_key(hive)
                .create_subkey(path)
                .map_err(|e| e.to_string())?;
            sub.set_value(name, v).map_err(|e| e.to_string())
        }
        Some(StoredValue::Str(s)) => restore_string_value(hive, path, name, s),
        Some(StoredValue::Raw { vtype, bytes }) => {
            let vtype = reg_type_from_u32(*vtype)
                .ok_or_else(|| format!("無法還原 {path}\\{name}：不認得的登錄型別 {vtype}"))?;
            let (sub, _) = hive_key(hive)
                .create_subkey(path)
                .map_err(|e| e.to_string())?;
            sub.set_raw_value(
                name,
                &winreg::RegValue {
                    bytes: std::borrow::Cow::Borrowed(bytes.as_slice()),
                    vtype,
                },
            )
            .map_err(|e| e.to_string())
        }
        // 舊版備份只記得「原本是別的型別」，不知道內容：保持現狀，不要把值刪掉。
        Some(StoredValue::Other) => Ok(()),
        None => {
            if let Ok(sub) = hive_key(hive).open_subkey(path) {
                match sub.delete_value(name) {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(e.to_string()),
                }
            } else {
                Ok(())
            }
        }
    }
}

/// `REG_*` 數值換回 winreg 的型別列舉。
#[cfg(windows)]
fn reg_type_from_u32(value: u32) -> Option<winreg::enums::RegType> {
    use winreg::enums::*;
    [
        REG_NONE,
        REG_SZ,
        REG_EXPAND_SZ,
        REG_BINARY,
        REG_DWORD,
        REG_DWORD_BIG_ENDIAN,
        REG_LINK,
        REG_MULTI_SZ,
        REG_RESOURCE_LIST,
        REG_FULL_RESOURCE_DESCRIPTOR,
        REG_RESOURCE_REQUIREMENTS_LIST,
        REG_QWORD,
    ]
    .into_iter()
    .find(|t| t.clone() as u32 == value)
}

#[cfg(not(windows))]
fn restore_value(
    _hive: Hive,
    _path: &str,
    _name: &str,
    _old: &Option<StoredValue>,
) -> Result<(), String> {
    Err("最佳化／自訂僅支援 Windows".to_string())
}

/// 刪除整個子機碼樹（owned 字串路徑）。
#[cfg(windows)]
fn delete_key_tree_owned(hive: Hive, path: &str) -> Result<(), String> {
    let (parent, leaf) = split_parent(path);
    if parent.is_empty() {
        return Err("無法刪除 hive 根機碼".to_string());
    }
    match hive_key(hive)
        .open_subkey(parent)
        .map_err(|e| e.to_string())?
        .delete_subkey_all(leaf)
    {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(not(windows))]
fn delete_key_tree_owned(_hive: Hive, _path: &str) -> Result<(), String> {
    Err("最佳化／自訂僅支援 Windows".to_string())
}

/// 把機碼建回來；`default_value = None` 代表原本沒有預設值（建好後把預設值刪掉）。
#[cfg(windows)]
fn restore_key_with_default(
    hive: Hive,
    path: &str,
    default_value: Option<&str>,
) -> Result<(), String> {
    match default_value {
        Some(value) => create_key_with_default(hive, path, value),
        None => {
            let (sub, _) = hive_key(hive)
                .create_subkey(path)
                .map_err(|e| e.to_string())?;
            match sub.delete_value("") {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        }
    }
}

#[cfg(not(windows))]
fn restore_key_with_default(
    _hive: Hive,
    _path: &str,
    _default_value: Option<&str>,
) -> Result<(), String> {
    Err("最佳化／自訂僅支援 Windows".to_string())
}

#[cfg(windows)]
fn restore_string_value(hive: Hive, path: &str, name: &str, value: &str) -> Result<(), String> {
    let (sub, _) = hive_key(hive)
        .create_subkey(path)
        .map_err(|e| e.to_string())?;
    sub.set_value(name, &value).map_err(|e| e.to_string())
}

#[cfg(not(windows))]
#[allow(dead_code)]
fn restore_string_value(_hive: Hive, _path: &str, _name: &str, _value: &str) -> Result<(), String> {
    Err("最佳化／自訂僅支援 Windows".to_string())
}

// ---------------------------------------------------------------------------
// 最佳化項目（第 3～5 批）
// ---------------------------------------------------------------------------

/// 套用後是否需要重開機／重新登入。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartRequirement {
    None,
    Reboot,
    SignOut,
    ExplorerRestart,
}

impl RestartRequirement {
    pub fn as_str(self) -> &'static str {
        match self {
            RestartRequirement::None => "",
            RestartRequirement::Reboot => "需重開機",
            RestartRequirement::SignOut => "需重新登入",
            RestartRequirement::ExplorerRestart => "需重開檔案總管",
        }
    }
}

/// GPU 廠商（PCI Vendor ID：AMD 1002、NVIDIA 10DE、Intel 8086）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuVendor {
    Amd,
    Nvidia,
    Intel,
}

impl GpuVendor {
    pub fn ven_code(self) -> &'static str {
        match self {
            GpuVendor::Amd => "1002",
            GpuVendor::Nvidia => "10DE",
            GpuVendor::Intel => "8086",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            GpuVendor::Amd => "AMD",
            GpuVendor::Nvidia => "NVIDIA",
            GpuVendor::Intel => "Intel",
        }
    }
}

/// 最佳化項目的適用條件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptimizeCondition {
    Any,
    Win11Only,
    Win10Only,
    /// 只有該廠 GPU 時適用。
    Gpu(GpuVendor),
    /// 只有總記憶體不超過 `n` GB 時適用。
    MaxRamGb(u64),
    /// 只有筆電時適用。
    LaptopOnly,
}

/// 最佳化項目的實作方式。宣告式項目用固定操作清單；
/// 動態項目要到執行期才知道操作目標（例如列舉裝置）。
#[derive(Debug, Clone, Copy)]
pub enum OptimizeKind {
    /// 宣告式：固定操作清單。
    Static(&'static [OptimizeOp]),
    /// GPU 登錄：把多筆 (name, value) 寫入該廠全部顯示裝置機碼。
    GpuRegistry {
        vendor: GpuVendor,
        items: &'static [(&'static str, RegValue)],
    },
    /// 逐網卡省電：全部網卡的 PnPCapabilities 設為 24。
    NicPowerSaving,
    /// 逐 USB 裝置省電：全部 USB 裝置停用選擇性暫停。
    UsbPowerSaving,
    /// 合併 Service Host：SvcHostSplitThresholdInKB 設為總記憶體 KB。
    ConsolidateServiceHosts,
    /// 安裝高效能電源計畫：複製內建高效能計畫並啟用。
    PowerPlanInstall,
    /// 保留儲存空間：用 DISM 停用／啟用（狀態也靠 DISM 查詢）。
    ReservedStorage,
}

/// 最佳化項目的一筆（第 3～5 批）。
#[derive(Debug, Clone, Copy)]
pub struct OptimizeItem {
    pub id: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    pub category: &'static str,
    pub risk: Risk,
    pub batch: u8,
    pub kind: OptimizeKind,
    /// Win10 用的靜態操作（空＝與 kind 相同；只有登錄值依版本分支的項目用）。
    pub static_ops_win10: &'static [OptimizeOp],
    /// 下拉型（例如休眠模式）：用 `choice_options` 選模式。
    pub is_choice: bool,
    pub choice_options: &'static [OptimizeChoiceOption],
    pub condition: OptimizeCondition,
    pub requires_restart: RestartRequirement,
}

/// 最佳化下拉選項的一筆（目前只有休眠模式用）。
#[derive(Debug, Clone, Copy)]
pub struct OptimizeChoiceOption {
    pub label: &'static str,
    pub ops: &'static [OptimizeOp],
}

impl OptimizeItem {
    /// 目前系統上適用的靜態操作（Win10 分支優先）。
    pub fn active_static_ops(&self) -> &'static [OptimizeOp] {
        match self.kind {
            OptimizeKind::Static(ops) => {
                if !is_windows_11_or_greater() && !self.static_ops_win10.is_empty() {
                    self.static_ops_win10
                } else {
                    ops
                }
            }
            _ => &[],
        }
    }

    /// 這個項目在目前系統上是否適用。
    pub fn applicable(&self) -> bool {
        let cond_ok = match self.condition {
            OptimizeCondition::Any => true,
            OptimizeCondition::Win11Only => is_windows_11_or_greater(),
            OptimizeCondition::Win10Only => !is_windows_11_or_greater(),
            OptimizeCondition::Gpu(vendor) => !gpu_device_keys(vendor).is_empty(),
            OptimizeCondition::MaxRamGb(gb) => total_memory_kb()
                .map(|kb| kb <= gb * 1024 * 1024)
                .unwrap_or(false),
            OptimizeCondition::LaptopOnly => is_laptop(),
        };
        if !cond_ok {
            return false;
        }
        match self.kind {
            OptimizeKind::NicPowerSaving => !nic_device_keys().is_empty(),
            OptimizeKind::UsbPowerSaving => !crate::usbpower::capture().is_empty(),
            _ => true,
        }
    }

    /// 這個項目是否需要管理員權限（靜態：任一操作需提權；動態：全部寫 HKLM）。
    /// 下拉型看選項的操作。
    pub fn needs_elevation(&self) -> bool {
        if self.is_choice {
            return self
                .choice_options
                .iter()
                .flat_map(|o| o.ops.iter())
                .any(OptimizeOp::needs_elevation);
        }
        match self.kind {
            OptimizeKind::Static(ops) => ops.iter().any(OptimizeOp::needs_elevation),
            OptimizeKind::GpuRegistry { .. }
            | OptimizeKind::NicPowerSaving
            | OptimizeKind::UsbPowerSaving
            | OptimizeKind::ConsolidateServiceHosts
            | OptimizeKind::PowerPlanInstall
            | OptimizeKind::ReservedStorage => true,
        }
    }
}

pub fn optimize_item_by_id(id: &str) -> Option<&'static OptimizeItem> {
    OPTIMIZE_ITEMS.iter().find(|item| item.id == id)
}

// ---------------------------------------------------------------------------
// 裝置列舉（Windows）
// ---------------------------------------------------------------------------

/// 顯示裝置類別的登錄路徑。
const GPU_CLASS_PATH: &str =
    "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}";
/// 網路卡類別的登錄路徑。
const NIC_CLASS_PATH: &str =
    "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e972-e325-11ce-bfc1-08002be10318}";

/// 從 MatchingDeviceId（`PCI\VEN_1002&DEV_...`）取出 VEN 代碼。
/// 純函式，可單元測試。
pub fn parse_ven_code(matching_device_id: &str) -> Option<String> {
    let upper = matching_device_id.to_uppercase();
    let start = upper.find("VEN_")? + 4;
    let code: String = upper[start..].chars().take(4).collect();
    if code.len() == 4 && code.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(code)
    } else {
        None
    }
}

/// 讀一個字串型登錄值（REG_SZ／REG_EXPAND_SZ／REG_MULTI_SZ 取第一個字串）。
#[cfg(windows)]
fn read_first_string(hive: Hive, path: &str, name: &str) -> Option<String> {
    use winreg::enums::{REG_EXPAND_SZ, REG_MULTI_SZ, REG_SZ};
    let sub = hive_key(hive).open_subkey(path).ok()?;
    let raw = sub.get_raw_value(name).ok()?;
    if raw.vtype == REG_SZ || raw.vtype == REG_EXPAND_SZ {
        Some(decode_utf16(&raw.bytes))
    } else if raw.vtype == REG_MULTI_SZ {
        let text = decode_utf16(&raw.bytes);
        Some(text.split('\0').next().unwrap_or("").to_string())
    } else {
        None
    }
}

#[cfg(not(windows))]
fn read_first_string(_hive: Hive, _path: &str, _name: &str) -> Option<String> {
    None
}

/// 列舉某裝置類別下編號子機碼（0000、0001…）的完整路徑。
#[cfg(windows)]
fn enum_class_devices(class_path: &str) -> Vec<String> {
    let Ok(key) = hive_key(Hive::Hklm).open_subkey(class_path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for name in key.enum_keys().flatten() {
        if name.chars().all(|c| c.is_ascii_digit()) {
            out.push(format!("{class_path}\\{name}"));
        }
    }
    out
}

#[cfg(not(windows))]
fn enum_class_devices(_class_path: &str) -> Vec<String> {
    Vec::new()
}

/// 該廠 GPU 全部裝置機碼路徑（依 MatchingDeviceId 的 VEN 代碼判斷）。
pub fn gpu_device_keys(vendor: GpuVendor) -> Vec<String> {
    enum_class_devices(GPU_CLASS_PATH)
        .into_iter()
        .filter(|path| {
            read_first_string(Hive::Hklm, path, "MatchingDeviceId")
                .and_then(|id| parse_ven_code(&id))
                .map(|code| code.eq_ignore_ascii_case(vendor.ven_code()))
                .unwrap_or(false)
        })
        .collect()
}

/// 全部網卡裝置機碼路徑（有 DriverDesc 的才算）。
pub fn nic_device_keys() -> Vec<String> {
    enum_class_devices(NIC_CLASS_PATH)
        .into_iter()
        .filter(|path| {
            read_first_string(Hive::Hklm, path, "DriverDesc")
                .map(|s| !s.is_empty())
                .unwrap_or(false)
        })
        .collect()
}

/// 判斷是否為筆電（WMI Win32_ComputerSystem 的 PCSystemType＝2 Mobile）。
/// 查不到時視為桌機（不適用筆電限定項目）。
#[cfg(windows)]
pub fn is_laptop() -> bool {
    use windows::Win32::System::Com::{
        CLSCTX_ALL, CoCreateInstance, CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_DEFAULT,
        RPC_C_IMP_LEVEL_IMPERSONATE,
    };
    use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
    use windows::Win32::System::Variant::{VARIANT, VT_I4, VariantClear};
    use windows::Win32::System::Wmi::{
        IEnumWbemClassObject, IWbemContext, IWbemLocator, WBEM_FLAG_FORWARD_ONLY,
        WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE, WbemLocator,
    };
    use windows::core::{BSTR, PCWSTR};

    crate::com::ensure();
    unsafe {
        let locator: IWbemLocator = match CoCreateInstance(&WbemLocator, None, CLSCTX_ALL) {
            Ok(locator) => locator,
            Err(_) => return false,
        };
        let Ok(services) = locator.ConnectServer(
            &BSTR::from("ROOT\\CIMV2"),
            &BSTR::from(""),
            &BSTR::from(""),
            &BSTR::from(""),
            0,
            &BSTR::from(""),
            None::<&IWbemContext>,
        ) else {
            return false;
        };
        let _ = CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_DEFAULT,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        );
        let Ok(enumerator): Result<IEnumWbemClassObject, _> = services.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from("SELECT PCSystemType FROM Win32_ComputerSystem"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None::<&IWbemContext>,
        ) else {
            return false;
        };
        let mut slot: [Option<windows::Win32::System::Wmi::IWbemClassObject>; 1] = [None];
        let mut returned: u32 = 0;
        if enumerator.Next(WBEM_INFINITE, &mut slot, &mut returned).0 != 0 || returned == 0 {
            return false;
        }
        let Some(obj) = slot[0].take() else {
            return false;
        };
        let wide: Vec<u16> = "PCSystemType"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut var = std::mem::zeroed::<VARIANT>();
        if obj
            .Get(PCWSTR(wide.as_ptr()), 0, &mut var, None, None)
            .is_err()
        {
            return false;
        }
        let inner = &var.Anonymous.Anonymous;
        let is_mobile = inner.vt == VT_I4 && inner.Anonymous.lVal == 2;
        let _ = VariantClear(&mut var);
        is_mobile
    }
}

#[cfg(not(windows))]
pub fn is_laptop() -> bool {
    false
}

/// 讀總實體記憶體（KB），給 ConsolidateServiceHosts 用。
#[cfg(windows)]
fn total_memory_kb() -> Option<u64> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        GlobalMemoryStatusEx(&mut status).ok()?;
        Some(status.ullTotalPhys / 1024)
    }
}

#[cfg(not(windows))]
fn total_memory_kb() -> Option<u64> {
    None
}

// ---------------------------------------------------------------------------
// 最佳化項目的狀態偵測與套用
// ---------------------------------------------------------------------------

/// 檢查一個操作是否已套用（On 的條件）。回 `None` 代表無法判斷。
fn op_check(op: &OptimizeOp) -> Option<bool> {
    match op {
        OptimizeOp::Registry(w) => {
            let current = read_value(w.hive, w.path, w.name);
            Some(value_matches(w.value, &current))
        }
        OptimizeOp::RegistryOwned {
            hive,
            path,
            name,
            value,
        } => {
            let current = read_value(*hive, path, name);
            Some(match value {
                OwnedRegValue::Dword(v) => {
                    matches!(current, Some(StoredValue::Dword(w)) if w == *v)
                }
                OwnedRegValue::Str(s) => {
                    matches!(&current, Some(StoredValue::Str(t)) if t == s)
                }
                OwnedRegValue::Absent => current.is_none(),
            })
        }
        OptimizeOp::RegistryKeyCreate { hive, path, .. } => Some(key_exists_checked(*hive, path)),
        OptimizeOp::RegistryKeyDelete { hive, path } => Some(!key_exists_checked(*hive, path)),
        OptimizeOp::Service { name, startup } => match query_service_startup(name) {
            Ok(Some(current)) => Some(current == *startup),
            _ => None,
        },
        OptimizeOp::ScheduledTask { path, enable } => match query_task_enabled(path) {
            Ok(Some(enabled)) => Some(enabled == *enable),
            _ => None,
        },
        OptimizeOp::PowerPlan { guid } => match query_active_power_plan() {
            Ok(Some((active, _))) => Some(active.eq_ignore_ascii_case(guid)),
            _ => None,
        },
        OptimizeOp::UsbPower { enable } => {
            let states = crate::usbpower::capture();
            if states.is_empty() {
                return None;
            }
            Some(states.iter().all(|s| s.enable == *enable))
        }
        OptimizeOp::Shell { .. } => None,
    }
}

/// 依一組操作的檢查結果判斷狀態：全部通過＝On，全部不通過＝Off，
/// 部分通過＝Unknown，無法判斷＝Unknown。
fn ops_state(ops: &[OptimizeOp]) -> ItemState {
    let mut any_pass = false;
    let mut any_fail = false;
    let mut any_checkable = false;
    for op in ops {
        match op_check(op) {
            Some(true) => {
                any_pass = true;
                any_checkable = true;
            }
            Some(false) => {
                any_fail = true;
                any_checkable = true;
            }
            None => {}
        }
    }
    if !any_checkable {
        return ItemState::Unknown;
    }
    match (any_pass, any_fail) {
        (true, false) => ItemState::On,
        (false, true) => ItemState::Off,
        _ => ItemState::Unknown,
    }
}

/// 動態項目在執行期算出的操作（套用用）與檢查（狀態用）。
/// 回傳 (ops, checks)：兩者通常相同；PowerPlanInstall 不走這裡。
fn dynamic_ops(item: &OptimizeItem) -> Result<(Vec<OptimizeOp>, Vec<OptimizeOp>), String> {
    match item.kind {
        OptimizeKind::GpuRegistry { vendor, items } => {
            let keys = gpu_device_keys(vendor);
            if keys.is_empty() {
                return Err(format!("找不到 {} 顯示卡", vendor.as_str()));
            }
            let mut ops = Vec::new();
            for (name, value) in items {
                let owned = owned_from_reg_value(*value);
                for path in &keys {
                    ops.push(OptimizeOp::RegistryOwned {
                        hive: Hive::Hklm,
                        path: path.clone(),
                        name: name.to_string(),
                        value: owned.clone(),
                    });
                }
            }
            let checks = ops.clone();
            Ok((ops, checks))
        }
        OptimizeKind::NicPowerSaving => {
            let keys = nic_device_keys();
            if keys.is_empty() {
                return Err("找不到網卡".to_string());
            }
            let ops: Vec<OptimizeOp> = keys
                .into_iter()
                .map(|path| OptimizeOp::RegistryOwned {
                    hive: Hive::Hklm,
                    path,
                    name: "PnPCapabilities".to_string(),
                    value: OwnedRegValue::Dword(24),
                })
                .collect();
            let checks = ops.clone();
            Ok((ops, checks))
        }
        OptimizeKind::UsbPowerSaving => {
            // USB 省電走 WMI（MSPower_DeviceEnable），不是登錄；見專用流程。
            Err("USB 省電走專用流程，不用 dynamic_ops".to_string())
        }
        OptimizeKind::ConsolidateServiceHosts => {
            let mem_kb = total_memory_kb().ok_or("讀不到記憶體大小")?;
            let op = OptimizeOp::RegistryOwned {
                hive: Hive::Hklm,
                path: "SYSTEM\\CurrentControlSet\\Control".to_string(),
                name: "SvcHostSplitThresholdInKB".to_string(),
                value: OwnedRegValue::Dword(mem_kb as u32),
            };
            Ok((vec![op.clone()], vec![op]))
        }
        OptimizeKind::PowerPlanInstall
        | OptimizeKind::Static(_)
        | OptimizeKind::ReservedStorage => Err("此項目不走 dynamic_ops".to_string()),
    }
}

fn owned_from_reg_value(value: RegValue) -> OwnedRegValue {
    match value {
        RegValue::Dword(v) => OwnedRegValue::Dword(v),
        RegValue::Str(s) => OwnedRegValue::Str(s.to_string()),
        RegValue::Absent => OwnedRegValue::Absent,
    }
}

/// 判斷一個最佳化項目的目前狀態。
pub fn optimize_item_state(item: &OptimizeItem) -> ItemState {
    if !item.applicable() {
        return ItemState::NotApplicable;
    }
    if item.is_choice {
        return match hibernate_choice_state() {
            Some(_) => ItemState::On,
            None => ItemState::Unknown,
        };
    }
    match item.kind {
        OptimizeKind::Static(_) => ops_state(item.active_static_ops()),
        OptimizeKind::PowerPlanInstall => match query_active_power_plan() {
            Ok(Some((_, name))) if name == POWER_PLAN_NAME => ItemState::On,
            Ok(Some(_)) => ItemState::Off,
            _ => ItemState::Unknown,
        },
        OptimizeKind::UsbPowerSaving => match op_check(&OptimizeOp::UsbPower { enable: false }) {
            Some(true) => ItemState::On,
            Some(false) => ItemState::Off,
            None => ItemState::Unknown,
        },
        OptimizeKind::ReservedStorage => match query_reserved_storage_enabled() {
            // 保留儲存空間已停用＝此最佳化已套用。
            Some(false) => ItemState::On,
            Some(true) => ItemState::Off,
            None => ItemState::Unknown,
        },
        _ => match dynamic_ops(item) {
            Ok((_, checks)) => ops_state(&checks),
            Err(_) => ItemState::Unknown,
        },
    }
}

/// 我們安裝的高效能電源計畫名稱。
pub const POWER_PLAN_NAME: &str = "WinRestSetting 高效能";
/// 內建高效能電源計畫 GUID。只在 Windows 用（Linux 的安裝是 stub）。
#[allow(dead_code)]
const HIGH_PERFORMANCE_GUID: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";

/// 休眠模式目前選中的是第幾項（0＝只關快速啟動，1＝全關）。
/// 判斷：休眠檔案不存在＝全關；休眠檔案存在且 HiberbootEnabled＝0＝只關快速啟動；
/// 其他＝未知。
pub fn hibernate_choice_state() -> Option<usize> {
    let hiberboot = read_value(
        Hive::Hklm,
        "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Power",
        "HiberbootEnabled",
    );
    let fast_startup_off = matches!(hiberboot, Some(StoredValue::Dword(0)));
    let hiberfile_exists = hiberfile_exists();
    match (fast_startup_off, hiberfile_exists) {
        (true, false) => Some(1),
        (true, true) => Some(0),
        _ => None,
    }
}

/// 休眠檔案（hiberfil.sys）是否存在於系統磁碟根目錄。
#[cfg(windows)]
fn hiberfile_exists() -> bool {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    std::path::Path::new(&format!("{drive}\\hiberfil.sys")).exists()
}

#[cfg(not(windows))]
fn hiberfile_exists() -> bool {
    false
}

/// 套用一個最佳化項目（開＝套用最佳化）。
pub fn apply_optimize(id: &str) -> Result<String, String> {
    let item = optimize_item_by_id(id).ok_or_else(|| format!("找不到最佳化項目：{id}"))?;
    if !item.applicable() {
        return Err("此最佳化項目不適用於目前系統".to_string());
    }
    if item.is_choice {
        return Err("休眠模式請用 apply_optimize_choice 選擇模式".to_string());
    }
    ensure_backup_optimize(item)?;
    match item.kind {
        OptimizeKind::Static(_) => run_ops(item.active_static_ops())?,
        OptimizeKind::PowerPlanInstall => install_power_plan()?,
        OptimizeKind::UsbPowerSaving => {
            run_op(&OptimizeOp::UsbPower { enable: false })?;
        }
        OptimizeKind::ReservedStorage => set_reserved_storage(false)?,
        _ => {
            let (ops, _) = dynamic_ops(item)?;
            run_ops(&ops)?;
        }
    }
    broadcast_setting_change();
    Ok(format!("已套用「{}」", item.name))
}

/// 套用一個下拉型最佳化項目（休眠模式選第 `index` 個選項）。
pub fn apply_optimize_choice(id: &str, index: usize) -> Result<String, String> {
    let item = optimize_item_by_id(id).ok_or_else(|| format!("找不到最佳化項目：{id}"))?;
    if !item.applicable() {
        return Err("此最佳化項目不適用於目前系統".to_string());
    }
    let Some(opt) = item.choice_options.get(index) else {
        return Err("選項不存在".to_string());
    };
    ensure_backup_optimize(item)?;
    run_ops(opt.ops)?;
    broadcast_setting_change();
    Ok(format!("「{}」已設為「{}」", item.name, opt.label))
}

/// 關閉一個最佳化項目＝還原到第一次套用前的舊值。
pub fn apply_optimize_off(id: &str) -> Result<String, String> {
    revert_optimize(id)
}

/// 還原一個最佳化項目的備份。
pub fn revert_optimize(id: &str) -> Result<String, String> {
    let item = optimize_item_by_id(id).ok_or_else(|| format!("找不到最佳化項目：{id}"))?;
    revert_item(id, item.name)
}

/// 安裝高效能電源計畫：複製內建高效能計畫、改名、啟用。
/// 已經有一份（之前裝過）就直接啟用那一份，不要每按一次就多複製一份。
#[cfg(windows)]
fn install_power_plan() -> Result<(), String> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::System::Power::{PowerDuplicateScheme, PowerWriteFriendlyName};
    if let Some(existing) = power_plans()
        .into_iter()
        .find(|guid| power_plan_name(guid) == POWER_PLAN_NAME)
    {
        return activate_power_plan(&format_guid(&existing));
    }
    let source = parse_guid(HIGH_PERFORMANCE_GUID).ok_or("內建高效能計畫 GUID 無效")?;
    let mut created: *mut windows::core::GUID = std::ptr::null_mut();
    let code = unsafe { PowerDuplicateScheme(None, &source, &mut created) };
    if code.is_err() || created.is_null() {
        return Err(format!("複製電源計畫失敗（錯誤碼 {}）", code.0));
    }
    let guid = unsafe { *created };
    unsafe {
        let _ = LocalFree(Some(HLOCAL(created as *mut _)));
    }
    let name: Vec<u8> = POWER_PLAN_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let code = unsafe { PowerWriteFriendlyName(None, &guid, None, None, &name) };
    if code.is_err() {
        return Err(format!("命名電源計畫失敗（錯誤碼 {}）", code.0));
    }
    activate_power_plan(&format_guid(&guid))
}

#[cfg(not(windows))]
fn install_power_plan() -> Result<(), String> {
    Err("最佳化／自訂僅支援 Windows".to_string())
}

/// 解析 `DISM /Online /Get-ReservedStorageState` 的輸出，判斷保留儲存空間
/// 目前是否啟用。輸出是本地化的，所以同時認英文與繁中關鍵字；
/// 英文 "disabled" 包含 "enabled" 子字串，必須先檢查 disabled。
/// 純函式，可單元測試。只在 Windows 用（Linux 的查詢是 stub）。
#[allow(dead_code)]
pub fn parse_reserved_storage_state(text: &str) -> Option<bool> {
    let lower = text.to_lowercase();
    if lower.contains("disabled") || text.contains("停用") {
        Some(false)
    } else if lower.contains("enabled") || text.contains("啟用") {
        Some(true)
    } else {
        None
    }
}

/// 查詢保留儲存空間目前是否啟用（走 DISM）。查不到回 `None`。
#[cfg(windows)]
fn query_reserved_storage_enabled() -> Option<bool> {
    // `DISM /Online` 一定要管理員權限，沒有就會失敗（還要先花一兩秒啟動 DISM）：
    // 一般權限直接回 None，不在每次重新整理時白跑一次。
    if !crate::elevate::is_admin() {
        return None;
    }
    let output = crate::process::command("DISM")
        .args(["/Online", "/Get-ReservedStorageState"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_reserved_storage_state(&crate::process::decode_output(&output.stdout))
}

#[cfg(not(windows))]
fn query_reserved_storage_enabled() -> Option<bool> {
    None
}

/// 啟用／停用保留儲存空間（走 DISM，需管理員權限）。
#[cfg(windows)]
fn set_reserved_storage(enabled: bool) -> Result<(), String> {
    let state = if enabled {
        "/State:Enabled"
    } else {
        "/State:Disabled"
    };
    let output = crate::process::command("DISM")
        .args(["/Online", "/Set-ReservedStorageState", state])
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "DISM 設定保留儲存空間失敗：{}",
            crate::process::decode_output(&output.stdout).trim()
        ))
    }
}

#[cfg(not(windows))]
fn set_reserved_storage(_enabled: bool) -> Result<(), String> {
    Err("最佳化／自訂僅支援 Windows".to_string())
}

/// 收集一個最佳化項目第一次套用前的備份。
fn ensure_backup_optimize(item: &OptimizeItem) -> Result<(), String> {
    let mut store = load_revert_checked()?;
    if store.items.contains_key(item.id) {
        return Ok(());
    }
    let mut entries = Vec::new();
    if item.is_choice {
        for opt in item.choice_options {
            collect_ops_backup(opt.ops, &mut entries);
        }
        // 休眠檔案狀態無法用登錄備份；HiberbootEnabled 已在上面收集。
    } else {
        match item.kind {
            OptimizeKind::Static(_) => collect_ops_backup(item.active_static_ops(), &mut entries),
            OptimizeKind::PowerPlanInstall => {
                if let Ok(Some((guid, _))) = query_active_power_plan() {
                    entries.push(BackupEntry::PowerPlan { old_guid: guid });
                }
            }
            OptimizeKind::UsbPowerSaving => {
                entries.push(BackupEntry::UsbPower {
                    states: crate::usbpower::capture(),
                });
            }
            OptimizeKind::ReservedStorage => {
                if let Some(old_enabled) = query_reserved_storage_enabled() {
                    entries.push(BackupEntry::ReservedStorage { old_enabled });
                }
            }
            _ => {
                if let Ok((ops, _)) = dynamic_ops(item) {
                    for op in &ops {
                        if let OptimizeOp::RegistryOwned {
                            hive, path, name, ..
                        } = op
                        {
                            entries.push(BackupEntry::Value {
                                hive: *hive,
                                path: path.clone(),
                                name: name.clone(),
                                old: read_backup_value(*hive, path, name),
                            });
                        }
                    }
                }
            }
        }
    }
    store.items.insert(item.id.to_string(), entries);
    save_revert(&store).map_err(|e| e.to_string())
}

/// 收集一組靜態操作的備份（登錄舊值／服務舊狀態／工作舊狀態／電源計畫舊 GUID）。
fn collect_ops_backup(ops: &[OptimizeOp], entries: &mut Vec<BackupEntry>) {
    for op in ops {
        match op {
            OptimizeOp::Registry(w) => entries.push(BackupEntry::Value {
                hive: w.hive,
                path: w.path.to_string(),
                name: w.name.to_string(),
                old: read_backup_value(w.hive, w.path, w.name),
            }),
            OptimizeOp::RegistryOwned {
                hive, path, name, ..
            } => entries.push(BackupEntry::Value {
                hive: *hive,
                path: path.clone(),
                name: name.clone(),
                old: read_backup_value(*hive, path, name),
            }),
            OptimizeOp::RegistryKeyCreate { hive, path, .. } => {
                entries.push(BackupEntry::Key {
                    hive: *hive,
                    create_path: path.to_string(),
                    delete_path: path.to_string(),
                    existed: {
                        #[cfg(windows)]
                        let existed = key_exists(*hive, path);
                        #[cfg(not(windows))]
                        let existed = false;
                        existed
                    },
                    default_old: None,
                    create_existed: None,
                });
            }
            OptimizeOp::RegistryKeyDelete { hive, path } => {
                entries.push(BackupEntry::Key {
                    hive: *hive,
                    create_path: path.to_string(),
                    delete_path: path.to_string(),
                    existed: {
                        #[cfg(windows)]
                        let existed = key_exists(*hive, path);
                        #[cfg(not(windows))]
                        let existed = false;
                        existed
                    },
                    default_old: None,
                    create_existed: None,
                });
            }
            OptimizeOp::Service { name, .. } => {
                let old_startup = query_service_startup(name).ok().flatten();
                entries.push(BackupEntry::Service {
                    name: name.to_string(),
                    old_startup,
                });
            }
            OptimizeOp::ScheduledTask { path, .. } => {
                // 查不到（這版 Windows 沒有這個工作）就記成不存在，還原時跳過；
                // 以前一律當成「原本啟用」，還原時去改一個不存在的工作就整項還原失敗。
                let current = query_task_enabled(path).ok().flatten();
                entries.push(BackupEntry::Task {
                    path: path.to_string(),
                    old_enabled: current.unwrap_or(true),
                    existed: current.is_some(),
                });
            }
            OptimizeOp::PowerPlan { .. } => {
                if let Ok(Some((guid, _))) = query_active_power_plan() {
                    entries.push(BackupEntry::PowerPlan { old_guid: guid });
                }
            }
            OptimizeOp::Shell { program, args } => {
                if let Some(entry) = shell_backup(program, args) {
                    entries.push(entry);
                }
            }
            OptimizeOp::UsbPower { .. } => {}
        }
    }
}

/// 外部命令改的設定：記下套用前的狀態對應的反向命令。
fn shell_backup(program: &str, args: &[&str]) -> Option<BackupEntry> {
    let command = |args: &[&str]| BackupEntry::Command {
        program: program.to_string(),
        args: args.iter().map(|a| a.to_string()).collect(),
    };
    match (program, args) {
        // 套用前休眠是開的（有 hiberfil.sys）才需要還原時打開。
        ("powercfg", ["/hibernate", "off"]) => {
            hiberfile_exists().then(|| command(&["/hibernate", "on"]))
        }
        // Teredo 的狀態輸出是本地化的，不好判斷原本的值：還原成 Windows 預設值。
        ("netsh", ["interface", "teredo", "set", "state", "disabled"]) => {
            Some(command(&["interface", "teredo", "set", "state", "default"]))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// 單元測試（純邏輯，可在 Linux 上跑；Windows 登錄讀寫不在此測）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_commands_are_whitelisted() {
        for (program, args) in [
            ("powercfg", &["/hibernate", "off"][..]),
            (
                "netsh",
                &["interface", "teredo", "set", "state", "disabled"][..],
            ),
        ] {
            let args: Vec<&str> = args.to_vec();
            if let Some(BackupEntry::Command { program, args }) = shell_backup(program, &args) {
                assert!(is_allowed_restore_command(&program, &args));
            }
        }
        assert!(!is_allowed_restore_command("cmd", &["/c".to_string()]));
    }

    #[test]
    fn guid_round_trip() {
        let text = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
        let guid = parse_guid(&format!("{{{}}}", text.to_uppercase())).unwrap();
        assert_eq!(format_guid(&guid), text);
        assert!(parse_guid("not-a-guid").is_none());
    }

    #[test]
    fn old_revert_store_still_loads() {
        // v0.13.0 寫的 revert.json：Task 沒有 existed、Key 沒有 create_existed。
        let json = r#"{"version":1,"items":{
            "a":[{"kind":"Task","path":"\\Microsoft\\X","old_enabled":true}],
            "b":[{"kind":"Key","hive":"Hkcu","create_path":"A\\B","delete_path":"A",
                  "existed":false,"default_old":null}]
        }}"#;
        let store: RevertStore = serde_json::from_str(json).unwrap();
        assert_eq!(
            store.items["a"],
            vec![BackupEntry::Task {
                path: "\\Microsoft\\X".to_string(),
                old_enabled: true,
                existed: true,
            }]
        );
        assert!(matches!(
            &store.items["b"][0],
            BackupEntry::Key {
                create_existed: None,
                ..
            }
        ));
    }

    /// 測試用快照的一筆：((hive, path, name), 讀到的值)。
    type SnapEntry<'a> = ((Hive, &'a str, &'a str), Option<StoredValue>);

    fn snap(entries: &[SnapEntry<'_>]) -> Snapshot {
        entries
            .iter()
            .map(|((h, p, n), v)| ((*h, p.to_string(), n.to_string()), v.clone()))
            .collect()
    }

    #[test]
    fn customize_table_has_47_items() {
        assert_eq!(CUSTOMIZE_ITEMS.len(), 47);
        let mut ids = std::collections::HashSet::new();
        for item in CUSTOMIZE_ITEMS {
            assert!(ids.insert(item.id), "重複的 id：{}", item.id);
            assert!(!item.name.is_empty());
            assert!(!item.desc.is_empty());
            assert!(matches!(
                item.category,
                "Desktop" | "Preferences" | "Gaming" | "SystemFeatures"
            ));
            if item.is_toggle {
                assert!(item.options.is_empty());
                match item.toggle {
                    ToggleDef::Values(toggles) => {
                        assert!(!toggles.is_empty(), "{} 沒有登錄對照", item.id);
                        for t in toggles {
                            assert!(!t.on.is_empty(), "{} on 不可為空", item.id);
                            assert!(!t.off.is_empty(), "{} off 不可為空", item.id);
                        }
                    }
                    ToggleDef::Bits(bits) => {
                        assert!(!bits.is_empty(), "{} 沒有位元對照", item.id);
                    }
                    ToggleDef::Key { .. } => {}
                }
            } else {
                assert!(item.active_options().len() >= 2, "{} 選項太少", item.id);
                assert!(
                    item.active_options()
                        .iter()
                        .filter(|o| o.missing_default)
                        .count()
                        <= 1,
                    "{} 最多一個 missing_default",
                    item.id
                );
            }
        }
        let desktop = CUSTOMIZE_ITEMS
            .iter()
            .filter(|i| i.category == "Desktop")
            .count();
        let prefs = CUSTOMIZE_ITEMS
            .iter()
            .filter(|i| i.category == "Preferences")
            .count();
        let gaming = CUSTOMIZE_ITEMS
            .iter()
            .filter(|i| i.category == "Gaming")
            .count();
        let system = CUSTOMIZE_ITEMS
            .iter()
            .filter(|i| i.category == "SystemFeatures")
            .count();
        assert_eq!(desktop, 7);
        assert_eq!(prefs, 24);
        assert_eq!(gaming, 8);
        assert_eq!(system, 8);
    }

    #[test]
    fn bit_toggle_state_checks_mask() {
        let bits = [
            RegBitToggle {
                hive: Hive::Hkcu,
                path: "Control Panel\\Keyboard",
                name: "InitialKeyboardIndicators",
                bit: 2,
                default_on: false,
            },
            RegBitToggle {
                hive: Hive::Hku,
                path: ".DEFAULT\\Control Panel\\Keyboard",
                name: "InitialKeyboardIndicators",
                bit: 2,
                default_on: false,
            },
        ];
        let key1 = (
            Hive::Hkcu,
            "Control Panel\\Keyboard",
            "InitialKeyboardIndicators",
        );
        let key2 = (
            Hive::Hku,
            ".DEFAULT\\Control Panel\\Keyboard",
            "InitialKeyboardIndicators",
        );
        // 兩邊都是字串 "2"＝開（bit 2 有設）。
        let s = snap(&[
            (key1, Some(StoredValue::Str("2".to_string()))),
            (key2, Some(StoredValue::Str("2".to_string()))),
        ]);
        assert_eq!(bit_toggle_state(&bits, &s), ItemState::On);
        // "0"＝關。
        let s = snap(&[
            (key1, Some(StoredValue::Str("0".to_string()))),
            (key2, Some(StoredValue::Str("0".to_string()))),
        ]);
        assert_eq!(bit_toggle_state(&bits, &s), ItemState::Off);
        // 值不存在 → default_on=false → 關。
        let s = snap(&[(key1, None), (key2, None)]);
        assert_eq!(bit_toggle_state(&bits, &s), ItemState::Off);
        // 兩邊不一致 → 未知。
        let s = snap(&[
            (key1, Some(StoredValue::Str("2".to_string()))),
            (key2, Some(StoredValue::Str("0".to_string()))),
        ]);
        assert_eq!(bit_toggle_state(&bits, &s), ItemState::Unknown);
    }

    #[test]
    fn toggle_state_matches_on_off_default() {
        let item = item_by_id("show-this-pc").unwrap();
        let ToggleDef::Values(toggles) = item.toggle else {
            panic!("show-this-pc 應為 Values 開關");
        };
        let toggles: Vec<RegToggle> = toggles.to_vec();
        let key = (
            Hive::Hkcu,
            HIDE_ICONS,
            "{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
        );
        // 值 0＝開。
        let s = snap(&[(key, Some(StoredValue::Dword(0)))]);
        assert_eq!(toggle_state(&toggles, &s), ItemState::On);
        // 值 1＝關。
        let s = snap(&[(key, Some(StoredValue::Dword(1)))]);
        assert_eq!(toggle_state(&toggles, &s), ItemState::Off);
        // 值不存在 → default=1 → 關。
        let s = snap(&[(key, None)]);
        assert_eq!(toggle_state(&toggles, &s), ItemState::Off);
        // 其他值 → 未知。
        let s = snap(&[(key, Some(StoredValue::Dword(7)))]);
        assert_eq!(toggle_state(&toggles, &s), ItemState::Unknown);
    }

    #[test]
    fn choice_state_finds_option_and_missing_default() {
        let item = item_by_id("taskbar-alignment").unwrap();
        let options = item.active_options();
        let key = (Hive::Hkcu, ADV, "TaskbarAl");
        // 值 0＝靠左（第 2 個選項）。
        let s = snap(&[(key, Some(StoredValue::Dword(0)))]);
        assert_eq!(choice_state(options, &s), Some(1));
        // 值 1＝置中。
        let s = snap(&[(key, Some(StoredValue::Dword(1)))]);
        assert_eq!(choice_state(options, &s), Some(0));
        // 值不存在 → 置中是 missing_default。
        let s = snap(&[(key, None)]);
        assert_eq!(choice_state(options, &s), Some(0));
        // 其他值 → 未知。
        let s = snap(&[(key, Some(StoredValue::Dword(9)))]);
        assert_eq!(choice_state(options, &s), None);
    }

    #[test]
    fn bing_search_on_matches_zero_or_absent() {
        let item = item_by_id("bing-search").unwrap();
        let toggles = item.active_toggles();
        let policy = (Hive::Hkcu, EXPLORER_POLICIES, "DisableSearchBoxSuggestions");
        // 非 Win11 時舊版登錄值也參與判斷（Linux 測試環境視為非 Win11），
        // 兩個值都要設齊，否則多值開關會判為 Unknown。
        let legacy = (Hive::Hkcu, SEARCH, "BingSearchEnabled");
        // 政策值 0＝開（Bing 搜尋開啟），舊版值 1＝開。
        let s = snap(&[
            (policy, Some(StoredValue::Dword(0))),
            (legacy, Some(StoredValue::Dword(1))),
        ]);
        assert_eq!(toggle_state(&toggles, &s), ItemState::On);
        // 值不存在也算開（Windows 預設）。
        let s = snap(&[(policy, None), (legacy, None)]);
        assert_eq!(toggle_state(&toggles, &s), ItemState::On);
        // 政策值 1＝關，舊版值 0＝關。
        let s = snap(&[
            (policy, Some(StoredValue::Dword(1))),
            (legacy, Some(StoredValue::Dword(0))),
        ]);
        assert_eq!(toggle_state(&toggles, &s), ItemState::Off);
    }

    #[test]
    fn needs_elevation_flags_match_ops() {
        for item in CUSTOMIZE_ITEMS {
            let mut computed = false;
            for on in [true, false] {
                if ops_for_toggle(item, on)
                    .iter()
                    .any(OptimizeOp::needs_elevation)
                {
                    computed = true;
                }
            }
            for i in 0..item.active_options().len() {
                if ops_for_choice(item, i)
                    .iter()
                    .any(OptimizeOp::needs_elevation)
                {
                    computed = true;
                }
            }
            assert_eq!(
                item.needs_elevation, computed,
                "{} 的 needs_elevation 標示與操作不符",
                item.id
            );
        }
    }

    #[test]
    fn revert_store_roundtrip() {
        let mut store = RevertStore {
            version: 1,
            items: HashMap::new(),
        };
        store.items.insert(
            "show-this-pc".to_string(),
            vec![BackupEntry::Value {
                hive: Hive::Hkcu,
                path: HIDE_ICONS.to_string(),
                name: "{20D04FE0-3AEA-1069-A2D8-08002B30309D}".to_string(),
                old: Some(StoredValue::Dword(1)),
            }],
        );
        store.items.insert(
            "classic-context-menu".to_string(),
            vec![BackupEntry::Key {
                hive: Hive::Hkcu,
                create_path: "SOFTWARE\\Classes\\CLSID\\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\\InprocServer32".to_string(),
                delete_path: "SOFTWARE\\Classes\\CLSID\\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}".to_string(),
                existed: false,
                default_old: None,
                create_existed: Some(false),
            }],
        );
        let text = serde_json::to_string(&store).unwrap();
        let back: RevertStore = serde_json::from_str(&text).unwrap();
        assert_eq!(back.items.len(), 2);
        assert_eq!(back.version, 1);
    }

    #[test]
    fn optimize_table_has_81_items() {
        assert_eq!(OPTIMIZE_ITEMS.len(), 81);
        let mut ids = std::collections::HashSet::new();
        for item in OPTIMIZE_ITEMS {
            assert!(ids.insert(item.id), "重複的 id：{}", item.id);
            assert!(!item.name.is_empty());
            assert!(!item.desc.is_empty());
            assert!(matches!(
                item.category,
                "AI" | "BloatwareAndServices"
                    | "Gpu"
                    | "PowerManagement"
                    | "SecurityAndPrivacy"
                    | "UserExperience"
                    | "Performance"
            ));
            // 風險與批次對應：Safe→3／6、Moderate→4／7、Risky→5。
            assert!(
                matches!(
                    (item.risk, item.batch),
                    (Risk::Safe, 3 | 6) | (Risk::Moderate, 4 | 7) | (Risk::Risky, 5)
                ),
                "{} 批次與風險不符",
                item.id
            );
            match item.kind {
                OptimizeKind::Static(ops) => {
                    if !item.is_choice {
                        assert!(!ops.is_empty(), "{} 沒有操作", item.id);
                    }
                }
                OptimizeKind::GpuRegistry { vendor, items } => {
                    assert!(!items.is_empty(), "{} 沒有 GPU 登錄值", item.id);
                    assert_eq!(item.condition, OptimizeCondition::Gpu(vendor));
                }
                _ => {}
            }
        }
        let batch3 = OPTIMIZE_ITEMS.iter().filter(|i| i.batch == 3).count();
        let batch4 = OPTIMIZE_ITEMS.iter().filter(|i| i.batch == 4).count();
        let batch5 = OPTIMIZE_ITEMS.iter().filter(|i| i.batch == 5).count();
        let batch6 = OPTIMIZE_ITEMS.iter().filter(|i| i.batch == 6).count();
        let batch7 = OPTIMIZE_ITEMS.iter().filter(|i| i.batch == 7).count();
        assert_eq!(batch3, 32);
        assert_eq!(batch4, 32);
        assert_eq!(batch5, 3);
        assert_eq!(batch6, 11);
        assert_eq!(batch7, 3);
        // 自訂與最佳化的 id 不可重複。
        for item in OPTIMIZE_ITEMS {
            assert!(
                !CUSTOMIZE_ITEMS.iter().any(|c| c.id == item.id),
                "id 與自訂項目重複：{}",
                item.id
            );
        }
        // 休眠是唯一的下拉型最佳化項目，兩個模式。
        let hibernate =
            optimize_item_by_id("disable-hibernate-and-fast-startup").expect("休眠項目不存在");
        assert!(hibernate.is_choice);
        assert_eq!(hibernate.choice_options.len(), 2);
        assert_eq!(hibernate.choice_options[0].label, "僅停用快速啟動");
    }

    #[test]
    fn parse_power_scheme_extracts_guid_and_name() {
        let text = "Power Scheme GUID: 8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c  (High performance)\n";
        let (guid, name) = parse_power_scheme(text).unwrap();
        assert_eq!(guid, "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c");
        assert_eq!(name, "High performance");
        assert!(parse_power_scheme("沒有 GUID").is_none());
    }

    #[test]
    fn parse_reserved_storage_state_reads_dism_output() {
        // 英文輸出："disabled" 包含 "enabled" 子字串，必須先比對 disabled。
        assert_eq!(
            parse_reserved_storage_state("Reserved storage is disabled."),
            Some(false)
        );
        assert_eq!(
            parse_reserved_storage_state("Reserved storage is enabled."),
            Some(true)
        );
        // 繁中輸出（本地化關鍵字）。
        assert_eq!(
            parse_reserved_storage_state("保留的儲存空間已停用。"),
            Some(false)
        );
        assert_eq!(
            parse_reserved_storage_state("保留的儲存空間已啟用。"),
            Some(true)
        );
        assert_eq!(parse_reserved_storage_state("無法辨識的輸出"), None);
    }

    #[test]
    fn parse_ven_code_reads_pci_vendor() {
        assert_eq!(
            parse_ven_code("PCI\\VEN_1002&DEV_73DF&SUBSYS_..."),
            Some("1002".to_string())
        );
        assert_eq!(
            parse_ven_code("PCI\\VEN_10DE&DEV_2684"),
            Some("10DE".to_string())
        );
        assert_eq!(parse_ven_code("USB\\VID_1234"), None);
        assert_eq!(parse_ven_code(""), None);
    }
}
