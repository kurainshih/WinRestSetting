//! 非 Windows 平台的範例實作：不碰系統 API，只回傳範例資料。

use super::{DisplayController, DisplayResult, Monitor};

pub struct StubDisplayController;

impl DisplayController for StubDisplayController {
    fn monitors(&self) -> DisplayResult<Vec<Monitor>> {
        Ok(vec![
            Monitor {
                id: "monitor-0".to_string(),
                name: "範例螢幕 1".to_string(),
                brightness: 70,
                max_brightness: 100,
                supports_ddc: true,
            },
            Monitor {
                id: "monitor-1".to_string(),
                name: "範例螢幕 2（不支援 DDC/CI）".to_string(),
                brightness: 0,
                max_brightness: 100,
                supports_ddc: false,
            },
        ])
    }

    fn set_brightness(&self, _id: &str, _value: u32) -> DisplayResult<()> {
        Ok(())
    }
}
