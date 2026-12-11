//! 非 Windows 平台的範例實作：不碰系統 API，只回傳範例資料。

use super::{BrightnessSource, DisplayController, DisplayResult, Monitor};

pub struct StubDisplayController;

impl DisplayController for StubDisplayController {
    fn monitors(&self) -> DisplayResult<Vec<Monitor>> {
        Ok(vec![
            Monitor {
                id: "monitor-0".to_string(),
                name: "範例螢幕 1（DDC/CI）".to_string(),
                brightness: 70,
                max_brightness: 100,
                supports_ddc: true,
                supports_wmi: false,
                source: BrightnessSource::Ddc,
                wmi_instance: None,
            },
            Monitor {
                id: "monitor-1".to_string(),
                name: "範例筆電內建螢幕（WMI）".to_string(),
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
}
