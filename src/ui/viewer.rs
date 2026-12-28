//! 設定視窗的「看圖」頁：打開看圖視窗、加到 Windows 的「開啟檔案」清單。

use gpui::{Context, Div, div, prelude::*, px};

use super::WinRestApp;
use crate::fluent::{self, ButtonKind, Glyph, Theme};
use crate::viewer::{self, associations};

impl WinRestApp {
    fn toggle_associations(&mut self) {
        let enabled = !self.viewer_registered;
        let result = associations::set_enabled(enabled);
        self.viewer_registered = associations::is_enabled();
        self.status = match result {
            Ok(()) if enabled => "已加到「開啟檔案」清單，預設的看圖程式沒有改變。".to_string(),
            Ok(()) => "已從「開啟檔案」清單移除。".to_string(),
            Err(e) => e,
        };
    }

    pub(super) fn render_viewer_page(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let registered = self.viewer_registered;
        let mut windows = fluent::group().child(fluent::card_row(
            t,
            Some(Glyph::Apps),
            "加到「開啟檔案」清單",
            Some(
                "在圖片上按右鍵 →「開啟檔案」就能選 WinRestSetting。\
                 只是多一個選項，不會改掉你現在的預設看圖程式。"
                    .to_string(),
            ),
            self.switch(t, cx, "viewer-open-with".into(), Some(registered), |this| {
                this.toggle_associations()
            }),
        ));
        if registered {
            windows = windows.child(fluent::card_row(
                t,
                Some(Glyph::Settings),
                "設成預設看圖程式",
                Some("Windows 規定要由你自己在「預設應用程式」裡選。".to_string()),
                self.button(
                    t,
                    cx,
                    "viewer-default-apps".into(),
                    "開啟 Windows 設定",
                    ButtonKind::Standard,
                    |_| associations::open_default_apps(),
                ),
            ));
        }
        div()
            .flex()
            .flex_col()
            .child(fluent::group_header(t, "看圖視窗"))
            .child(
                fluent::group().child(fluent::card_row(
                    t,
                    Some(Glyph::Picture),
                    "開啟看圖視窗",
                    Some(
                        "可以看 JPG、PNG、GIF、WebP、BMP、TIFF、ICO、SVG、TGA、QOI。\
                         工作列按鈕的右鍵選單也有「看圖…」，把圖片拖到 WinRestSetting 的 exe 上也可以。"
                            .to_string(),
                    ),
                    self.button(
                        t,
                        cx,
                        "viewer-launch".into(),
                        "開啟",
                        ButtonKind::Standard,
                        |this| {
                            if let Err(e) = viewer::launch() {
                                this.status = e;
                            }
                        },
                    ),
                )),
            )
            .child(fluent::group_header(t, "Windows"))
            .child(windows)
            .child(fluent::group_header(t, "操作"))
            .child(
                fluent::card_shell(t)
                    .py(px(8.))
                    .children(SHORTCUTS.map(|(action, keys)| {
                        div()
                            .flex()
                            .flex_row()
                            .justify_between()
                            .gap(px(16.))
                            .px(px(fluent::CARD_PAD_X))
                            .py(px(6.))
                            .text_sm()
                            .child(div().flex_none().child(action))
                            .child(div().text_color(t.text_secondary).child(keys))
                    })),
            )
            .child(fluent::caption(
                t,
                "看圖視窗跟 WinRestSetting 分開執行，關掉或當掉都不影響音量、亮度、網速這些常駐功能。\
                 看圖不會改到你的檔案。",
            ))
    }
}

const SHORTCUTS: [(&str, &str); 7] = [
    (
        "上一張、下一張",
        "← →、Page Up／Page Down、Ctrl＋滾輪；Home／End 到頭尾",
    ),
    ("縮放", "滾輪、＋／−"),
    ("適應視窗、實際大小", "1、2，或在圖片上點兩下"),
    ("旋轉", "R 向右、Shift＋R 向左"),
    ("全螢幕", "F11 或 F，Esc 離開"),
    ("圖片資訊、縮圖列", "I、T"),
    ("暫停動圖、重新讀取", "空白鍵、F5"),
];
