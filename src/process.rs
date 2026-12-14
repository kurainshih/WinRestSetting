//! 啟動外部命令（schtasks、powercfg、DISM、netsh…）。
//!
//! release 版是 GUI 子系統（沒有主控台），直接 `Command::new` 跑主控台程式時，
//! Windows 會替每個子程序開一個新的主控台視窗，畫面會一直閃黑框。這裡在
//! 「自己沒有主控台」時加上 `CREATE_NO_WINDOW`；`--tool` 提權模式有主控台
//! （`AllocConsole`），子程序照常沿用它，進度看得到。

use std::ffi::OsStr;
use std::process::Command;

/// 建立一個不會跳出黑色主控台視窗的 `Command`。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn command(program: impl AsRef<OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let has_console =
            !unsafe { windows::Win32::System::Console::GetConsoleWindow() }.is_invalid();
        if !has_console {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
    }
    cmd
}
