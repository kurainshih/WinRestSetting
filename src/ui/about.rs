//! 設定視窗的「關於」頁：目前版本、檢查新版、直接更新（實際工作在 `update.rs`）。

use gpui::{Context, Div, div, prelude::*, px};

use super::WinRestApp;
use crate::fluent::{self, ButtonKind, Glyph, Theme};
use crate::netcontrol::{self, Phase as Monitoring};
use crate::tray::{self, TrayCommand, TrayRequest};
use crate::update::{self, Phase};

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

impl WinRestApp {
    /// 更新狀態改變時叫主執行緒重畫。
    fn update_notifier(&self) -> impl Fn() + Send + 'static {
        let cmd_tx = self.cmd_tx.clone();
        move || {
            if let Some(tx) = &cmd_tx {
                let _ = tx.send(TrayCommand::UpdateChanged);
            }
        }
    }

    /// 切到「關於」頁。
    pub(super) fn open_about(&mut self) {
        update::check_if_stale(self.update_notifier());
    }

    fn install_update(&mut self) {
        let (tray_tx, cmd_tx) = (self.tray_tx.clone(), self.cmd_tx.clone());
        update::install(self.update_notifier(), move || {
            // 跟選單的「離開」走同一條路：先拿掉匣圖示再結束。匣執行緒不在就直接結束。
            let asked = tray_tx.is_some_and(|tx| tx.send(TrayRequest::Quit).is_ok());
            if !asked && let Some(tx) = cmd_tx {
                let _ = tx.send(TrayCommand::Quit);
            }
        });
    }

    pub(super) fn render_about_page(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let mut page = div().flex().flex_col();
        if let Some(from) = update::updated_from() {
            page = page.child(div().pb(px(4.)).child(fluent::info_bar(
                t,
                Glyph::Info,
                "更新完成",
                format!(
                    "已經從 v{from} 更新到 v{}，舊的檔案會自動刪除。",
                    update::VERSION
                ),
            )));
        }
        page.child(fluent::group_header(t, "版本"))
            .child(
                fluent::group()
                    .child(fluent::card_row(
                        t,
                        Some(Glyph::Info),
                        "WinRestSetting",
                        Some(format!("目前版本 v{}", update::VERSION)),
                        div(),
                    ))
                    .child(self.render_update_card(t, cx)),
            )
            .child(fluent::group_header(t, "專案"))
            .child(
                fluent::group()
                    .child(self.render_link_card(
                        t,
                        cx,
                        Glyph::History,
                        "所有版本",
                        "GitHub 上的下載頁，也可以在這裡下載舊版。",
                        format!("{}/releases", update::REPO_URL),
                    ))
                    .child(self.render_link_card(
                        t,
                        cx,
                        Glyph::Globe,
                        "原始碼與說明",
                        "MIT 授權的開放原始碼專案。",
                        update::REPO_URL.to_string(),
                    )),
            )
            .child(fluent::caption(
                t,
                "打開這一頁時才會連到 GitHub 檢查新版，平常不會。更新檔只從 WinRestSetting 自己的 \
                 GitHub 下載，檢查碼正確、而且試跑過才會換上；中途失敗會留在現在的版本。",
            ))
    }

    /// 檢查新版、下載進度、結果與對應的按鈕。
    fn render_update_card(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let phase = update::phase();
        let mut buttons = div().flex().flex_row().gap(px(8.));
        let mut progress = None;
        let (glyph, title, text) = match &phase {
            Phase::Idle | Phase::Checking => (
                Glyph::Cloud,
                "正在檢查新版本…".to_string(),
                "連到 GitHub 查詢。".to_string(),
            ),
            Phase::UpToDate => (
                Glyph::Cloud,
                "已經是最新版本".to_string(),
                "GitHub 上沒有比現在更新的版本。".to_string(),
            ),
            Phase::Available(release) => {
                let mut text = format!(
                    "下載 {}，換好之後 WinRestSetting 會自動重新開啟，設定都會保留。",
                    megabytes(release.size)
                );
                if matches!(
                    netcontrol::state().phase,
                    Monitoring::On | Monitoring::Starting(_)
                ) {
                    text.push_str("流量監看與限速會停止，更新後要再按一次「開始」。");
                }
                let url = release.version.changelog_url();
                buttons = buttons
                    .child(self.button(
                        t,
                        cx,
                        "update-changelog".into(),
                        "更新內容",
                        ButtonKind::Standard,
                        move |_| tray::open_uri(&url),
                    ))
                    .child(self.button(
                        t,
                        cx,
                        "update-install".into(),
                        "立即更新",
                        ButtonKind::Primary,
                        |this| this.install_update(),
                    ));
                (Glyph::Cloud, format!("有新版本 v{}", release.version), text)
            }
            Phase::Downloading { release, received } => {
                progress = Some(*received as f32 / release.size as f32);
                buttons = buttons.child(self.button(
                    t,
                    cx,
                    "update-cancel".into(),
                    "取消",
                    ButtonKind::Standard,
                    |_| update::cancel(),
                ));
                (
                    Glyph::Cloud,
                    format!("正在下載 v{}", release.version),
                    format!(
                        "{}%（{} / {}）",
                        received * 100 / release.size,
                        megabytes(*received),
                        megabytes(release.size)
                    ),
                )
            }
            Phase::Installing(release) => {
                progress = Some(1.0);
                (
                    Glyph::Cloud,
                    format!("正在換上 v{}", release.version),
                    "WinRestSetting 馬上會關閉並重新開啟。".to_string(),
                )
            }
            Phase::CheckFailed(reason) => {
                (Glyph::Warning, "檢查新版失敗".to_string(), reason.clone())
            }
            Phase::UpdateFailed(reason) => (
                Glyph::Warning,
                "更新沒有完成，還是原本的版本".to_string(),
                reason.clone(),
            ),
        };
        if matches!(phase, Phase::CheckFailed(_) | Phase::UpdateFailed(_)) {
            buttons = buttons.child(self.button(
                t,
                cx,
                "update-download-page".into(),
                "開啟下載頁",
                ButtonKind::Standard,
                |_| tray::open_uri(&format!("{}/releases/latest", update::REPO_URL)),
            ));
        }
        if matches!(
            phase,
            Phase::UpToDate | Phase::CheckFailed(_) | Phase::UpdateFailed(_)
        ) {
            buttons = buttons.child(self.button(
                t,
                cx,
                "update-check".into(),
                "檢查更新",
                ButtonKind::Standard,
                |this| update::check(this.update_notifier()),
            ));
        }
        fluent::card_shell(t)
            .child(fluent::row_inner(
                t,
                Some(fluent::icon(
                    glyph,
                    if glyph == Glyph::Warning {
                        t.warning
                    } else {
                        t.text
                    },
                )),
                title,
                Some(text),
                buttons,
            ))
            .children(progress.map(|fraction| {
                div()
                    .pl(px(fluent::CARD_INDENT))
                    .pr(px(fluent::CARD_PAD_X))
                    .pb(px(16.))
                    .child(fluent::progress_bar(t, fraction))
            }))
    }

    fn render_link_card(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        glyph: Glyph,
        title: &'static str,
        text: &str,
        url: String,
    ) -> Div {
        fluent::card_row(
            t,
            Some(glyph),
            title,
            Some(text.to_string()),
            self.button(
                t,
                cx,
                format!("about-link-{title}"),
                "開啟網頁",
                ButtonKind::Standard,
                move |_| tray::open_uri(&url),
            ),
        )
    }
}
