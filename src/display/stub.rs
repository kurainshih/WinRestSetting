//! 非 Windows 平台的範例實作：不碰系統 API，只回傳範例資料。

use std::sync::Mutex;

use super::{
    BrightnessSource, DisplayController, DisplayResult, Monitor, Projection, ProjectionMode,
};

/// 範例的顯示方式，切換後記住，開發預覽時看得到打勾移動。
static MODE: Mutex<ProjectionMode> = Mutex::new(ProjectionMode::Extend);

pub struct StubDisplayController;

impl DisplayController for StubDisplayController {
    fn monitors(&self) -> DisplayResult<Vec<Monitor>> {
        Ok(vec![
            Monitor {
                id: "monitor-0".to_string(),
                name: "範例螢幕 DELL U2720Q".to_string(),
                primary: true,
                brightness: 70,
                max_brightness: 100,
                supports_ddc: true,
                supports_wmi: false,
                source: BrightnessSource::Ddc,
                wmi_instance: None,
            },
            Monitor {
                id: "monitor-1".to_string(),
                name: "內建螢幕".to_string(),
                primary: false,
                brightness: 60,
                max_brightness: 100,
                supports_ddc: false,
                supports_wmi: true,
                source: BrightnessSource::Wmi,
                wmi_instance: Some("範例內建螢幕".to_string()),
            },
        ])
    }

    fn set_brightness(&self, _id: &str, _value: u32) -> DisplayResult<()> {
        Ok(())
    }

    fn projection(&self) -> DisplayResult<Projection> {
        let mode = MODE.lock().map(|m| *m).unwrap_or(ProjectionMode::Extend);
        Ok(Projection {
            connected: 2,
            mode: Some(mode),
        })
    }

    fn set_projection(&self, mode: ProjectionMode) -> DisplayResult<()> {
        if let Ok(mut current) = MODE.lock() {
            *current = mode;
        }
        Ok(())
    }
}
