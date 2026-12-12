//! 非 Windows 平台的範例實作：不碰系統 API，只回傳範例資料，
//! 讓 UI 與專案結構可以在 Linux / macOS 上編譯與預覽。

use super::{BatteryController, BatteryDevice, BatteryResult, DeviceKind};

pub struct StubBatteryController;

impl BatteryController for StubBatteryController {
    fn devices(&self) -> BatteryResult<Vec<BatteryDevice>> {
        Ok(vec![
            BatteryDevice {
                key: "stub-mouse".to_string(),
                name: "範例無線滑鼠".to_string(),
                kind: DeviceKind::Mouse,
                percent: Some(93),
                charging: false,
                connected: true,
                source: "藍牙",
            },
            BatteryDevice {
                key: "stub-headset".to_string(),
                name: "範例藍牙耳機".to_string(),
                kind: DeviceKind::Headset,
                percent: Some(18),
                charging: false,
                connected: true,
                source: "藍牙",
            },
            BatteryDevice {
                key: "stub-controller".to_string(),
                name: "Xbox 手把 1".to_string(),
                kind: DeviceKind::Controller,
                percent: Some(60),
                charging: false,
                connected: true,
                source: "XInput",
            },
        ])
    }
}
