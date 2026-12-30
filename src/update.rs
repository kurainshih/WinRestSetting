//! 檢查新版並直接更新（設定視窗的「關於」頁）。
//!
//! 只在使用者打開「關於」頁或按按鈕時連網路，而且只問這個專案的 GitHub release：
//!
//! 1. 問 GitHub 最新的正式版（草稿、預先發布版不算），版本號比現在新才算有新版。
//! 2. 下載這個專案的 release 檔案，大小與 SHA-256 要跟 GitHub 登記的一樣才寫到磁碟。
//!    （這擋得住下載壞掉或中途被換掉；檢查碼跟檔案都來自 GitHub，擋不住 GitHub 帳號被盜。）
//! 3. 先用 `--update-check` 試跑下載的 exe：跑得起來、版本號也對，才動現在的檔案。
//! 4. 換檔（見 [`Plan`]）：執行中的 exe 不能刪除或覆寫，但可以改名。任何一步失敗就換回來。
//! 5. 啟動新版並帶上自己的 pid（`--after-update`），新版等舊版結束再開始。
//! 6. 新版確定跑起來之後才刪掉舊檔（[`finish`]）；還開著的看圖視窗會佔住舊檔，等它關掉再刪。
//!
//! `--update-check` 與 `--after-update` 是舊版呼叫新版的介面，以後的版本都要留著，
//! 不然舊版會更新不上來。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::http;
use crate::netcontrol::sha256_hex;

/// 目前的版本號（沒有 `v`）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// `--update-check <版本號>`：確認這個 exe 跑得起來，而且真的是那一版。
pub const CHECK_ARG: &str = "--update-check";
/// `--after-update <pid>`：等舊版結束再啟動。
pub const RESTART_ARG: &str = "--after-update";

pub const REPO_URL: &str = "https://github.com/kurainshih/WinRestSetting";
const API_HOST: &str = "api.github.com";
const API_PATH: &str = "/repos/kurainshih/WinRestSetting/releases/latest";
const DOWNLOAD_HOST: &str = "github.com";
const DOWNLOAD_PATH: &str = "/kurainshih/WinRestSetting/releases/download";

/// 更新之後的固定檔名（原本檔名裡有版本號時才會改）。
const STABLE_NAME: &str = "WinRestSetting.exe";
/// 下載好、還沒換上去的新版。
const STAGED_NAME: &str = "WinRestSetting.update.exe";

const MAX_API_BYTES: usize = 4 * 1024 * 1024;
const MAX_EXE_BYTES: u64 = 200 * 1024 * 1024;
/// 打開「關於」頁時，隔這麼久才自動重查（GitHub 沒登入每小時只能問 60 次）。
const RECHECK_AFTER: Duration = Duration::from_secs(10 * 60);
/// 試跑新版最多等多久（防毒軟體第一次掃描新檔案可能要一陣子）。
const SELF_CHECK_TIMEOUT: Duration = Duration::from_secs(60);
/// 新版啟動多久之後才刪舊檔：太早刪的話，新版一打開就當掉時沒有舊版可用。
const CLEANUP_DELAY: Duration = Duration::from_secs(10);

// ---------- 版本與 release ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u32, u32, u32);

impl Version {
    /// 只收 `1.2.3`：版本號會拿來組下載網址與檔名，多出任何字都不接受。
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse().ok())
                .flatten()
        });
        let version = Self(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }

    fn current() -> Self {
        Self::parse(VERSION).expect("Cargo.toml 的版本號是 x.y.z")
    }

    fn asset_name(self) -> String {
        format!("WinRestSetting-v{self}-windows-x64.exe")
    }

    /// 這一版的更新內容（CHANGELOG）。
    pub fn changelog_url(self) -> String {
        format!("{REPO_URL}/blob/v{self}/CHANGELOG.md")
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub size: u64,
    sha256: String,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    size: u64,
    state: String,
    digest: Option<String>,
}

/// GitHub 的回應 → 比現在新的版本；已經是最新就是 None。
fn newer_release(json: &[u8], current: Version) -> Result<Option<Release>, String> {
    let release: ApiRelease =
        serde_json::from_slice(json).map_err(|_| "看不懂 GitHub 的回應。".to_string())?;
    let version = release
        .tag_name
        .strip_prefix('v')
        .and_then(Version::parse)
        .ok_or("看不懂 GitHub 上的版本號。")?;
    if version <= current {
        return Ok(None);
    }
    let name = version.asset_name();
    // release 先公開、檔案才傳上去，中間有幾秒鐘沒有檔案。
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == name && asset.state == "uploaded")
        .ok_or_else(|| format!("v{version} 的檔案還沒準備好，請過幾分鐘再試。"))?;
    let sha256 = asset
        .digest
        .as_deref()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| format!("GitHub 沒有提供 v{version} 的檢查碼，沒辦法確認檔案正確。"))?;
    if asset.size == 0 || asset.size > MAX_EXE_BYTES {
        return Err(format!("v{version} 的檔案大小不對。"));
    }
    Ok(Some(Release {
        version,
        size: asset.size,
        sha256: sha256.to_ascii_lowercase(),
    }))
}

fn verify(release: &Release, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 != release.size {
        return Err("檔案沒有下載完整，請再試一次。".to_string());
    }
    if sha256_hex(bytes) != release.sha256 {
        return Err("下載的檔案跟 GitHub 登記的檢查碼不符，沒有使用。".to_string());
    }
    // 不是 Windows 程式的話，試跑時 Windows 會自己跳出看不懂的錯誤視窗。
    if !bytes.starts_with(b"MZ") {
        return Err("下載的檔案不是 Windows 程式，沒有使用。".to_string());
    }
    Ok(())
}

fn describe_api_error(error: http::Error) -> String {
    match error {
        http::Error::Status(403 | 429) => {
            "GitHub 暫時不讓這個網路再查詢（每小時有次數限制），請晚一點再試。".to_string()
        }
        http::Error::Status(404) => "GitHub 上找不到已發布的版本。".to_string(),
        http::Error::Status(code) => format!("GitHub 回應錯誤（{code}），請晚一點再試。"),
        other => format!("{other}。"),
    }
}

// ---------- 換檔 ----------

/// 這次更新要動到的檔案，全部在 exe 所在的資料夾。
///
/// - 檔名裡有版本號（release 下載回來的樣子）：新版叫 `WinRestSetting.exe`，舊檔原地不動，
///   換檔就只是多一個檔案。之後的更新檔名都不變。
/// - 其他檔名：新版沿用同一個檔名（捷徑、釘選都不受影響），舊檔先改名成 `….old.exe`。
#[derive(Debug, PartialEq, Eq)]
struct Plan {
    staged: PathBuf,
    current: PathBuf,
    /// 新版的位置。
    target: PathBuf,
    /// 換檔之後舊版的位置；跟 `current` 一樣就是不用改名。
    old: PathBuf,
}

/// 是不是 release 下載回來的檔名，例如 `WinRestSetting-v0.18.0-windows-x64 (1).exe`。
fn is_versioned_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.strip_prefix("winrestsetting-v")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        && name.ends_with(".exe")
}

impl Plan {
    fn new(current: &Path) -> Option<Self> {
        let dir = current.parent()?;
        let name = current.file_name()?.to_str()?;
        let staged = dir.join(STAGED_NAME);
        let stable = dir.join(STABLE_NAME);
        if is_versioned_name(name) && !stable.exists() {
            return Some(Self {
                staged,
                current: current.to_path_buf(),
                target: stable,
                old: current.to_path_buf(),
            });
        }
        // 上一次的舊檔可能還被看圖視窗佔著，刪不掉就換一個名字。
        let stem = current.file_stem()?.to_str()?;
        let old = (0..20)
            .map(|n| match n {
                0 => dir.join(format!("{stem}.old.exe")),
                n => dir.join(format!("{stem}.old{n}.exe")),
            })
            .find(|path| !path.exists() || std::fs::remove_file(path).is_ok())?;
        Some(Self {
            staged,
            current: current.to_path_buf(),
            target: current.to_path_buf(),
            old,
        })
    }

    fn keeps_name(&self) -> bool {
        self.target == self.current
    }

    /// 把新版換上去。失敗時舊版一定還在原本的位置。
    fn swap(&self) -> Result<(), String> {
        if self.keeps_name() {
            rename(&self.current, &self.old).map_err(|e| describe_swap_error(&e))?;
        }
        if let Err(e) = rename(&self.staged, &self.target) {
            if self.keeps_name() {
                let _ = rename(&self.old, &self.current);
            }
            return Err(describe_swap_error(&e));
        }
        Ok(())
    }

    /// 新版啟動不了：換回舊版。
    fn undo(&self) {
        if self.keeps_name() {
            let _ = rename(&self.target, &self.staged);
            let _ = rename(&self.old, &self.current);
        } else {
            let _ = std::fs::remove_file(&self.target);
        }
    }
}

fn describe_swap_error(error: &std::io::Error) -> String {
    match error.raw_os_error() {
        // ERROR_ACCESS_DENIED、ERROR_SHARING_VIOLATION
        Some(5 | 32) if cfg!(windows) => {
            "程式檔正被其他軟體使用（可能是防毒軟體在掃描），換不上去，請晚一點再試。".to_string()
        }
        _ => format!("程式檔換不上去（{error}）。"),
    }
}

/// 改名；剛寫好的 exe 常常正被防毒軟體掃描，等一下再試。
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(e) if tries < 10 && e.kind() != std::io::ErrorKind::NotFound => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(300));
                eprintln!("改名失敗，再試一次：{e}");
            }
            result => return result,
        }
    }
}

/// 換檔的紀錄（`update.json`）：給新版啟動後收尾用。
/// 只記檔名，刪檔時限定在 exe 自己的資料夾裡。
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    dir: PathBuf,
    /// 新版的檔名。
    installed: String,
    /// 更新前的檔名與版本；收尾過就清掉。
    previous: Option<String>,
    from: Option<String>,
    /// 還沒刪掉的舊檔。
    leftovers: Vec<String>,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Record {
    fn path() -> PathBuf {
        crate::settings::settings_path().with_file_name("update.json")
    }

    fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    /// 沒有要記的就把檔案刪掉。
    fn save(&self, path: &Path) -> std::io::Result<()> {
        if self.from.is_none() && self.leftovers.is_empty() {
            return match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_vec_pretty(self)?)
    }

    /// 這次更新的紀錄，接續上次還沒刪掉的舊檔。
    fn for_plan(plan: &Plan, before: Option<Record>) -> Self {
        let dir = plan.current.parent().unwrap_or(Path::new("")).to_path_buf();
        let installed = file_name(&plan.target);
        let mut leftovers = before
            .filter(|record| record.dir == dir)
            .map(|record| record.leftovers)
            .unwrap_or_default();
        leftovers.push(file_name(&plan.old));
        leftovers.retain(|name| *name != installed);
        leftovers.dedup();
        Self {
            dir,
            installed,
            previous: Some(file_name(&plan.current)),
            from: Some(VERSION.to_string()),
            leftovers,
        }
    }

    /// 這份紀錄是不是在講現在這個 exe。
    fn matches(&self, exe: &Path) -> bool {
        // Windows 的路徑不分大小寫，從不同地方啟動時大小寫可能不同。
        let installed = self.dir.join(&self.installed);
        exe.to_string_lossy().to_lowercase() == installed.to_string_lossy().to_lowercase()
    }

    /// 刪掉舊檔，刪不掉的留著下次再試。
    fn clean(&mut self, exe: &Path) {
        let current = file_name(exe);
        self.leftovers.retain(|name| {
            let is_plain_exe = Path::new(name)
                .file_name()
                .is_some_and(|n| n == name.as_str())
                && name.to_ascii_lowercase().ends_with(".exe")
                && !name.eq_ignore_ascii_case(&current);
            if !is_plain_exe {
                return false;
            }
            let path = self.dir.join(name);
            std::fs::remove_file(&path).is_err() && path.exists()
        });
    }
}

// ---------- 狀態 ----------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// 還沒檢查過。
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading {
        release: Release,
        received: u64,
    },
    /// 下載好了，正在試跑與換檔；接下來會重新啟動。
    Installing(Release),
    CheckFailed(String),
    /// 更新沒有完成，現在的版本沒有被動到。
    UpdateFailed(String),
}

impl Phase {
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading { .. } | Self::Installing(_)
        )
    }
}

struct Shared {
    phase: Phase,
    checked_at: Option<Instant>,
    /// 這次啟動是剛更新完：原本的版本號。
    updated_from: Option<String>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    phase: Phase::Idle,
    checked_at: None,
    updated_from: None,
});
static CANCEL: AtomicBool = AtomicBool::new(false);

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn phase() -> Phase {
    shared().phase.clone()
}

/// 剛更新完的話，原本是哪一版。
pub fn updated_from() -> Option<String> {
    shared().updated_from.clone()
}

/// 打開「關於」頁時：還沒查過、上次失敗、或查過一陣子了，就查一次。
pub fn check_if_stale(notify: impl Fn() + Send + 'static) {
    let fresh = {
        let shared = shared();
        shared
            .checked_at
            .is_some_and(|at| at.elapsed() < RECHECK_AFTER)
    };
    if !fresh {
        check(notify);
    }
}

/// 問 GitHub 有沒有新版。已經在檢查或更新就不動。`notify` 在狀態改變時呼叫。
pub fn check(notify: impl Fn() + Send + 'static) {
    {
        let mut shared = shared();
        if shared.phase.is_busy() {
            return;
        }
        shared.phase = Phase::Checking;
    }
    std::thread::spawn(move || {
        let result = http::get(API_HOST, API_PATH, MAX_API_BYTES, |_| true)
            .map_err(describe_api_error)
            .and_then(|json| newer_release(&json, Version::current()));
        {
            let mut shared = shared();
            shared.checked_at = result.is_ok().then(Instant::now);
            shared.phase = match result {
                Ok(Some(release)) => Phase::Available(release),
                Ok(None) => Phase::UpToDate,
                Err(reason) => Phase::CheckFailed(reason),
            };
        }
        notify();
    });
}

/// 下載並換上新版。成功時新版已經啟動、正在等我們結束，`quit` 要把程式關掉。
pub fn install(notify: impl Fn() + Send + 'static, quit: impl FnOnce() + Send + 'static) {
    let release = {
        let mut shared = shared();
        let Phase::Available(release) = shared.phase.clone() else {
            return;
        };
        shared.phase = Phase::Downloading {
            release: release.clone(),
            received: 0,
        };
        release
    };
    CANCEL.store(false, Ordering::Relaxed);
    std::thread::spawn(move || {
        let set = |phase: Phase| {
            shared().phase = phase;
            notify();
        };
        match run_install(&release, &set) {
            Ok(()) => {
                quit();
                // 正常幾百毫秒就會結束；萬一卡住，不能讓新版一直等。
                std::thread::sleep(Duration::from_secs(10));
                std::process::exit(0);
            }
            Err(InstallError::Cancelled) => set(Phase::Available(release)),
            Err(InstallError::Failed(reason)) => set(Phase::UpdateFailed(reason)),
        }
    });
}

/// 取消下載（換檔開始之後就不能取消了）。
pub fn cancel() {
    CANCEL.store(true, Ordering::Relaxed);
}

enum InstallError {
    Cancelled,
    Failed(String),
}

impl From<String> for InstallError {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
}

fn run_install(release: &Release, set: &impl Fn(Phase)) -> Result<(), InstallError> {
    let current = std::env::current_exe().map_err(|e| format!("取不到執行檔路徑：{e}"))?;
    let plan =
        Plan::new(&current).ok_or_else(|| "看不懂 WinRestSetting 現在的檔案位置。".to_string())?;
    // 先確定寫得進去，再花時間下載。
    std::fs::write(&plan.staged, b"").map_err(|e| describe_write_error(&plan.staged, &e))?;
    let result = download(release, set).and_then(|bytes| {
        set(Phase::Installing(release.clone()));
        write_synced(&plan.staged, &bytes).map_err(|e| describe_write_error(&plan.staged, &e))?;
        drop(bytes);
        self_check(&plan.staged, release.version)?;
        replace_and_launch(&plan)?;
        Ok(())
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&plan.staged);
    }
    result
}

fn download(release: &Release, set: &impl Fn(Phase)) -> Result<Vec<u8>, InstallError> {
    let path = format!(
        "{DOWNLOAD_PATH}/v{}/{}",
        release.version,
        release.version.asset_name()
    );
    let mut percent = 0;
    let bytes = http::get(DOWNLOAD_HOST, &path, release.size as usize, |received| {
        let received = received as u64;
        let now = received * 100 / release.size;
        if now != percent {
            percent = now;
            set(Phase::Downloading {
                release: release.clone(),
                received,
            });
        }
        !CANCEL.load(Ordering::Relaxed)
    })
    .map_err(|e| match e {
        http::Error::Cancelled => InstallError::Cancelled,
        e => InstallError::Failed(format!("下載失敗：{e}。")),
    })?;
    verify(release, &bytes)?;
    Ok(bytes)
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn describe_write_error(path: &Path, error: &std::io::Error) -> String {
    let dir = path.parent().unwrap_or(path).display();
    match error.kind() {
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => format!(
            "WinRestSetting 所在的資料夾不能寫入（{dir}）。\
             請把它移到你自己的資料夾（例如「文件」）再更新，或到下載頁手動下載。"
        ),
        std::io::ErrorKind::StorageFull => "磁碟空間不夠。".to_string(),
        _ => format!("寫不進 {dir}（{error}）。"),
    }
}

/// 試跑下載好的 exe，確認它在這台電腦上跑得起來、而且是我們要的版本。
fn self_check(exe: &Path, version: Version) -> Result<(), String> {
    let mut child = std::process::Command::new(exe)
        .args([CHECK_ARG, &version.to_string()])
        .spawn()
        .map_err(|e| format!("新版在這台電腦上打不開（{e}），可能被防毒軟體擋下。"))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err("新版沒有通過啟動前的檢查。".to_string()),
            Ok(None) if started.elapsed() < SELF_CHECK_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("新版在啟動前的檢查沒有回應。".to_string());
            }
        }
    }
}

fn replace_and_launch(plan: &Plan) -> Result<(), String> {
    // 先寫紀錄再換檔：換到一半斷電，下次啟動還是收得了尾。
    let path = Record::path();
    let before = Record::load(&path);
    let restore = |before: Option<Record>| {
        let _ = before.unwrap_or_default().save(&path);
    };
    Record::for_plan(plan, before.clone())
        .save(&path)
        .map_err(|e| format!("寫不進更新紀錄（{e}）。"))?;
    if let Err(e) = plan.swap() {
        restore(before);
        return Err(e);
    }
    if let Err(e) = std::process::Command::new(&plan.target)
        .args([RESTART_ARG, &std::process::id().to_string()])
        .spawn()
    {
        plan.undo();
        restore(before);
        return Err(format!("新版啟動失敗（{e}），已換回原本的版本。"));
    }
    Ok(())
}

// ---------- 新版啟動時 ----------

/// `--update-check` 的結束代碼：0 是「我就是那一版」。
pub fn self_check_exit_code(expected: Option<&str>) -> i32 {
    if expected == Some(VERSION) { 0 } else { 3 }
}

/// `--after-update <pid>`：等舊版結束（最多 30 秒），它要先放開「只允許一份」的 mutex。
#[cfg_attr(not(windows), allow(unused_variables))]
pub fn wait_for_exit(pid: Option<&str>) {
    #[cfg(windows)]
    if let Some(pid) = pid.and_then(|pid| pid.parse().ok()) {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
        };
        unsafe {
            // 打不開就是已經結束了。
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(process, 30_000);
                let _ = CloseHandle(process);
            }
        }
    }
}

/// 常駐的主程式每次啟動時呼叫：收拾上一次更新。回傳是不是剛更新完。
pub fn finish() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    // 下載或試跑到一半被關掉時留下的檔案。
    let _ = std::fs::remove_file(exe.with_file_name(STAGED_NAME));

    let path = Record::path();
    let Some(mut record) = Record::load(&path).filter(|record| record.matches(&exe)) else {
        return false;
    };
    // 檔名變了的話，開機啟動要跟著指到新檔。
    if let Some(previous) = record.previous.take()
        && let Err(e) = crate::startup::follow_rename(&record.dir.join(previous))
    {
        eprintln!("更新開機啟動的路徑失敗：{e}");
    }
    let from = record.from.take().filter(|from| from != VERSION);
    let updated = from.is_some();
    shared().updated_from = from;
    let _ = record.save(&path);
    std::thread::spawn(move || {
        std::thread::sleep(CLEANUP_DELAY);
        for attempt in 0u32.. {
            record.clean(&exe);
            if record.leftovers.is_empty() {
                let _ = record.save(&path);
                return;
            }
            // 看圖視窗還開著舊檔：先密一點，之後每分鐘看一次。
            std::thread::sleep(Duration::from_secs(if attempt < 12 { 5 } else { 60 }));
        }
    });
    updated
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn api(tag: &str, asset: &str, digest: &str) -> Vec<u8> {
        format!(
            r#"{{"tag_name":"{tag}","draft":false,"assets":[
                {{"name":"readme.txt","size":3,"state":"uploaded","digest":null}},
                {{"name":"{asset}","size":5,"state":"uploaded","digest":{digest}}}]}}"#
        )
        .into_bytes()
    }

    const EXE_SHA: &str = "2b8f278dcd32271e1fb928841600b75cf0f60df38c76ba49d92e62920d4a6f93";

    #[test]
    fn versions_compare_by_number() {
        assert!(version("0.18.0") > version("0.9.12"));
        assert!(version("1.0.0") > version("0.99.99"));
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "v1.2.3",
            "1.2.3-rc1",
            "1..3",
            "+1.2.3",
            "1.2.3/..",
            "99999999999.0.0",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert_eq!(Version::current().to_string(), VERSION);
    }

    #[test]
    fn only_newer_complete_releases_count() {
        let current = version("0.18.0");
        let digest = format!("\"sha256:{EXE_SHA}\"");
        let name = "WinRestSetting-v0.19.0-windows-x64.exe";
        let found = newer_release(&api("v0.19.0", name, &digest), current).unwrap();
        assert_eq!(
            found,
            Some(Release {
                version: version("0.19.0"),
                size: 5,
                sha256: EXE_SHA.to_string()
            })
        );
        // 一樣、比較舊：不是新版（也不管它的檔案）。
        for tag in ["v0.18.0", "v0.17.0"] {
            assert_eq!(newer_release(&api(tag, "x", "null"), current), Ok(None));
        }
        // 檔案還沒傳好、沒有檢查碼、檢查碼格式不對、版本號不對：都不能更新。
        assert!(newer_release(&api("v0.19.0", "other.exe", &digest), current).is_err());
        assert!(newer_release(&api("v0.19.0", name, "null"), current).is_err());
        assert!(newer_release(&api("v0.19.0", name, "\"sha256:12\""), current).is_err());
        assert!(newer_release(&api("nightly", name, &digest), current).is_err());
        assert!(newer_release(b"<html>", current).is_err());
    }

    #[test]
    fn download_must_match_size_and_hash() {
        let release = Release {
            version: version("0.19.0"),
            size: 5,
            sha256: EXE_SHA.to_string(),
        };
        assert_eq!(verify(&release, b"MZ..!"), Ok(()));
        assert!(verify(&release, b"MZ..").is_err());
        assert!(verify(&release, b"MZ..?").is_err());
        let text = Release {
            sha256: sha256_hex(b"hello"),
            ..release
        };
        assert!(verify(&text, b"hello").is_err());
    }

    #[test]
    fn versioned_names_become_stable() {
        for name in [
            "WinRestSetting-v0.18.0-windows-x64.exe",
            "winrestsetting-v0.18.0-windows-x64 (1).exe",
        ] {
            assert!(is_versioned_name(name), "{name}");
        }
        for name in ["WinRestSetting.exe", "音量.exe", "WinRestSetting-view.exe"] {
            assert!(!is_versioned_name(name), "{name}");
        }
    }

    /// 每個測試自己的空資料夾，裡面有一個「執行中」的 exe 與下載好的新版。
    struct Folder(PathBuf);

    impl Folder {
        fn new(test: &str, exe: &str) -> (Self, PathBuf) {
            let dir =
                std::env::temp_dir().join(format!("wrs-update-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let exe = dir.join(exe);
            std::fs::write(&exe, "old").unwrap();
            std::fs::write(dir.join(STAGED_NAME), "new").unwrap();
            (Self(dir), exe)
        }

        fn files(&self) -> Vec<(String, String)> {
            let mut files: Vec<_> = std::fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| {
                    let path = entry.unwrap().path();
                    (file_name(&path), std::fs::read_to_string(&path).unwrap())
                })
                .collect();
            files.sort();
            files
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn named(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(name, text)| (name.to_string(), text.to_string()))
            .collect()
    }

    #[test]
    fn same_name_swap_clean_and_undo() {
        let (folder, exe) = Folder::new("same", "WinRestSetting.exe");
        let plan = Plan::new(&exe).unwrap();
        plan.swap().unwrap();
        assert_eq!(
            folder.files(),
            named(&[
                ("WinRestSetting.exe", "new"),
                ("WinRestSetting.old.exe", "old")
            ])
        );
        plan.undo();
        assert_eq!(
            folder.files(),
            named(&[("WinRestSetting.exe", "old"), (STAGED_NAME, "new")])
        );
        plan.swap().unwrap();
        let mut record = Record::for_plan(&plan, None);
        assert!(record.matches(&exe));
        record.clean(&exe);
        assert!(record.leftovers.is_empty());
        assert_eq!(folder.files(), named(&[("WinRestSetting.exe", "new")]));
    }

    #[test]
    fn versioned_name_swap_clean_and_undo() {
        let old = "WinRestSetting-v0.18.0-windows-x64.exe";
        let (folder, exe) = Folder::new("versioned", old);
        let plan = Plan::new(&exe).unwrap();
        plan.swap().unwrap();
        assert_eq!(
            folder.files(),
            named(&[(old, "old"), ("WinRestSetting.exe", "new")])
        );
        let mut record = Record::for_plan(&plan, None);
        // 舊版自己不會把這份紀錄當成更新完成。
        assert!(!record.matches(&exe));
        assert!(record.matches(&plan.target));
        record.clean(&plan.target);
        assert_eq!(folder.files(), named(&[("WinRestSetting.exe", "new")]));

        let (folder, exe) = Folder::new("versioned-undo", old);
        let plan = Plan::new(&exe).unwrap();
        plan.swap().unwrap();
        plan.undo();
        assert_eq!(folder.files(), named(&[(old, "old")]));
    }

    #[test]
    fn failed_swap_keeps_the_old_version() {
        let (folder, exe) = Folder::new("failed", "WinRestSetting.exe");
        std::fs::remove_file(folder.0.join(STAGED_NAME)).unwrap();
        assert!(Plan::new(&exe).unwrap().swap().is_err());
        assert_eq!(folder.files(), named(&[("WinRestSetting.exe", "old")]));
    }

    #[test]
    fn does_not_touch_another_copy() {
        // 資料夾裡已經有別的 WinRestSetting.exe：不蓋掉它，沿用自己的檔名。
        let old = "WinRestSetting-v0.18.0-windows-x64.exe";
        let (folder, exe) = Folder::new("other", old);
        std::fs::write(folder.0.join(STABLE_NAME), "other").unwrap();
        let plan = Plan::new(&exe).unwrap();
        assert_eq!(plan.target, exe);
        plan.swap().unwrap();
        assert_eq!(std::fs::read(folder.0.join(STABLE_NAME)).unwrap(), b"other");
    }

    #[test]
    fn cleanup_stays_in_its_own_folder() {
        let (folder, exe) = Folder::new("clean", "sub.exe");
        let inner = folder.0.join("inner");
        std::fs::create_dir(&inner).unwrap();
        std::fs::write(folder.0.join("notes.txt"), "x").unwrap();
        let mut record = Record {
            dir: inner.clone(),
            installed: "app.exe".to_string(),
            leftovers: ["../sub.exe", "../notes.txt", "app.exe", ""]
                .map(str::to_string)
                .to_vec(),
            ..Record::default()
        };
        std::fs::write(inner.join("app.exe"), "x").unwrap();
        record.clean(&inner.join("app.exe"));
        assert!(record.leftovers.is_empty());
        assert!(exe.exists() && inner.join("app.exe").exists());
        std::fs::remove_dir_all(&inner).unwrap();
    }

    #[test]
    fn record_round_trips_and_disappears_when_done() {
        let (folder, exe) = Folder::new("record", "WinRestSetting.exe");
        let path = folder.0.join("state").join("update.json");
        let plan = Plan::new(&exe).unwrap();
        let before = Record {
            dir: folder.0.clone(),
            leftovers: vec!["WinRestSetting-v0.1.0-windows-x64.exe".to_string()],
            ..Record::default()
        };
        let mut record = Record::for_plan(&plan, Some(before));
        assert_eq!(record.leftovers.len(), 2);
        record.save(&path).unwrap();
        assert_eq!(Record::load(&path), Some(record.clone()));
        record.from = None;
        record.leftovers.clear();
        record.save(&path).unwrap();
        assert!(!path.exists());
        record.save(&path).unwrap();
    }

    #[test]
    fn self_check_wants_the_exact_version() {
        assert_eq!(self_check_exit_code(Some(VERSION)), 0);
        assert_ne!(self_check_exit_code(Some("9.9.9")), 0);
        assert_ne!(self_check_exit_code(None), 0);
    }
}
