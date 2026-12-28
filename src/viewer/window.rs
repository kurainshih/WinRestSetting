//! 看圖視窗的畫面與操作。
//!
//! 解碼都在背景執行緒，畫面只拿結果：`pump` 決定下一張要解誰（目前這張優先，再來是前後兩張），
//! 每解完一張就再叫一次，所以按住方向鍵快速切換時，不會累積一堆已經沒人要看的解碼工作。
//! 縮放平移的單位是實體像素（見 `viewport.rs`），畫的時候才換算成 GPUI 的邏輯像素。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, Div, ExternalPaths, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, ObjectFit, Pixels, Point, RenderImage, ScrollDelta,
    ScrollEvent, Stateful, Task, Window, div, img, prelude::*, px, rgb,
};
use serde::{Deserialize, Serialize};

use super::cache::Recent;
use super::decoder::{self, FULL_EDGE, Picture, SCREEN_EDGE};
use super::dialog::{self, Pick};
use super::metadata;
use super::scanner::{self, name_of};
use super::viewport::{Dims, FitMode, Viewport, ZOOM_STEP};
use crate::fluent::{self, ButtonKind, Glyph, Theme};
use crate::settings;

pub const TITLE: &str = "WinRestSetting 看圖";

const TOOLBAR_H: f32 = 48.0;
const INFO_W: f32 = 300.0;
const STRIP_H: f32 = 76.0;
const THUMB_W: f32 = 72.0;
const THUMB_H: f32 = 56.0;
const THUMB_GAP: f32 = 6.0;
/// 縮圖長邊（像素），150% 縮放時還夠清楚。
const THUMB_EDGE: u32 = 160;

/// 目前這張加前後各兩張，再多留一張剛看過的。
const KEEP_PICTURES: usize = 6;
/// 一張約 80 KB；資料夾再大也只留這麼多。
const KEEP_THUMBS: usize = 300;
/// 解碼還沒好超過這個時間才顯示「讀取中」，免得一閃而過。
const BUSY_DELAY: Duration = Duration::from_millis(250);
/// 全螢幕時滑鼠停多久就把按鈕收起來。
const CHROME_IDLE: Duration = Duration::from_secs(2);

/// 畫面上的圖。
struct Shown {
    path: PathBuf,
    turns: u8,
    picture: Arc<Picture>,
}

/// 記住的版面。放在自己的檔案：看圖是另一個程序，跟主程式同時改 `settings.json` 會互相蓋掉。
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Layout {
    thumbnails: bool,
    info: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            thumbnails: true,
            info: false,
        }
    }
}

impl Layout {
    fn path() -> PathBuf {
        settings::settings_path().with_file_name("viewer.json")
    }

    fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        let path = Self::path();
        if let (Some(dir), Ok(text)) = (path.parent(), serde_json::to_string_pretty(self)) {
            let _ = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, text));
        }
    }
}

pub struct ViewerWindow {
    focus: FocusHandle,
    title: String,
    layout: Layout,

    files: Vec<PathBuf>,
    index: usize,
    /// 整個資料夾或檔案打不開的原因。
    problem: Option<String>,
    scan: Option<Task<()>>,

    pictures: Recent<Arc<Picture>>,
    loading: HashSet<PathBuf>,
    failed: HashMap<PathBuf, String>,
    /// 重新整理後加一，之前還沒解完的結果就不要了。
    epoch: u64,

    shown: Option<Shown>,
    turns: u8,
    turning: Option<Task<()>>,
    /// 放大後補上的原圖；每張、每個方向只解一次。
    sharpen: Option<Task<()>>,
    busy_since: Instant,

    playing: bool,
    animation: Option<Task<()>>,
    /// 動圖目前這一格（已經轉好方向）。
    frame: Option<Arc<RenderImage>>,

    thumbs: Recent<Option<Arc<RenderImage>>>,
    thumb_loading: bool,

    info: Option<(PathBuf, Vec<metadata::Row>)>,

    viewport: Viewport,
    /// 看圖區大小（實體像素）與螢幕縮放比例，每次畫的時候更新。
    view: Dims,
    scale: f32,
    /// 看圖區左上角（邏輯像素）。
    origin: Dims,
    drag: Option<Point<Pixels>>,
    wheel: f32,

    fullscreen: bool,
    chrome: bool,
    chrome_timer: bool,
    last_move: Instant,
}

impl ViewerWindow {
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // 拖到別的縮放比例的螢幕、改亮暗色：重畫一次就會跟上。
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();
        let mut this = Self {
            focus,
            title: String::new(),
            layout: Layout::load(),
            files: Vec::new(),
            index: 0,
            problem: None,
            scan: None,
            pictures: Recent::new(KEEP_PICTURES),
            loading: HashSet::new(),
            failed: HashMap::new(),
            epoch: 0,
            shown: None,
            turns: 0,
            turning: None,
            sharpen: None,
            busy_since: Instant::now(),
            playing: true,
            animation: None,
            frame: None,
            thumbs: Recent::new(KEEP_THUMBS),
            thumb_loading: false,
            info: None,
            viewport: Viewport::default(),
            view: (1.0, 1.0),
            scale: 1.0,
            origin: (0.0, 0.0),
            drag: None,
            wheel: 0.0,
            fullscreen: false,
            chrome: true,
            chrome_timer: false,
            last_move: Instant::now(),
        };
        if let Some(path) = path {
            this.open(path, cx);
        }
        this
    }

    // ---------- 開啟與切換 ----------

    /// 打開圖片（同資料夾的其他圖片一起列出來）或資料夾。
    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // 相對路徑沒有資料夾名稱可以顯示，先換成完整路徑。
        let path = std::path::absolute(&path).unwrap_or(path);
        self.epoch += 1;
        self.loading.clear();
        self.failed.clear();
        self.problem = None;
        self.info = None;
        let is_file = path.is_file();
        self.files = if is_file {
            vec![path.clone()]
        } else {
            Vec::new()
        };
        // 單張圖不用等資料夾掃完，先開始解。
        self.select(0, cx);
        let job = cx
            .background_executor()
            .spawn(async move { scanner::scan(&path) });
        self.scan = Some(cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| this.scanned(result, is_file, cx));
        }));
    }

    fn scanned(
        &mut self,
        result: std::io::Result<(Vec<PathBuf>, usize)>,
        is_file: bool,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok((files, index)) if is_file => {
                // 目前這張已經在顯示或解碼中，只補上清單。
                self.files = files;
                self.index = index;
                self.pump(cx);
                self.pump_thumbs(cx);
            }
            Ok((files, _)) if files.is_empty() => {
                self.problem = Some("這個資料夾裡沒有可以顯示的圖片".to_string());
            }
            Ok((files, index)) => {
                self.files = files;
                self.select(index, cx);
            }
            // 圖片本身打得開、只是資料夾列不出來：照樣看那一張。
            Err(_) if is_file => {}
            Err(e) => {
                self.problem = Some(match e.kind() {
                    std::io::ErrorKind::NotFound => "找不到這個檔案或資料夾".to_string(),
                    _ => format!("讀取資料夾失敗：{e}"),
                });
            }
        }
        cx.notify();
    }

    fn pick(&mut self, what: Pick, window: &Window, cx: &mut Context<Self>) {
        let answer = dialog::pick(what, window, cx);
        cx.spawn(async move |this, cx| {
            if let Ok(path) = answer.recv().await {
                let _ = this.update(cx, |this, cx| this.open(path, cx));
            }
        })
        .detach();
    }

    /// 重讀資料夾與目前這張（檔案可能被別的程式改過）。
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.current().cloned() else {
            return;
        };
        let pictures = self.pictures.take_all();
        let thumbs = self.thumbs.take_all();
        self.open(path, cx);
        for picture in pictures {
            self.release(&picture.image, cx);
        }
        for thumb in thumbs.into_iter().flatten() {
            self.release(&thumb, cx);
        }
    }

    fn current(&self) -> Option<&PathBuf> {
        self.files.get(self.index)
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let last = self.files.len().saturating_sub(1);
        let next = self.index.saturating_add_signed(delta).min(last);
        if next != self.index {
            self.select(next, cx);
        }
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.index = index;
        self.turns = 0;
        self.turning = None;
        self.sharpen = None;
        self.animation = None;
        self.playing = true;
        self.drag = None;
        self.busy_since = Instant::now();
        self.pump(cx);
        self.pump_thumbs(cx);
        if self.is_busy() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(BUSY_DELAY).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        cx.notify();
    }

    /// 目前這張還沒顯示出來，也還沒失敗。
    fn is_busy(&self) -> bool {
        self.current().is_some_and(|path| {
            !self.failed.contains_key(path)
                && self.shown.as_ref().is_none_or(|shown| shown.path != *path)
        })
    }

    // ---------- 解碼 ----------

    /// 目前這張解好了就顯示，再看看要不要多解幾張。
    fn pump(&mut self, cx: &mut Context<Self>) {
        let Some(current) = self.current().cloned() else {
            return;
        };
        self.pictures.touch(&current);
        if self.failed.contains_key(&current) {
            // 打不開：不要留著上一張，工具列才不會對著看不到的圖縮放、旋轉。
            if let Some(old) = self.shown.take() {
                self.release(&old.picture.image, cx);
            }
            self.set_frame(None, cx);
        }
        if self.is_busy() && self.pictures.get(&current).is_some() {
            self.present(cx);
        }
        let around = [1, -1, 2, -2]
            .into_iter()
            .filter_map(|delta| self.files.get(self.index.checked_add_signed(delta)?))
            .cloned();
        for path in std::iter::once(current.clone()).chain(around.collect::<Vec<_>>()) {
            if self.pictures.get(&path).is_some()
                || self.failed.contains_key(&path)
                || self.loading.contains(&path)
            {
                continue;
            }
            // 使用者在等的那張可以插隊，預先解碼一次只做一張。
            let limit = if path == current { 3 } else { 1 };
            if self.loading.len() >= limit {
                break;
            }
            self.load(path, cx);
        }
    }

    fn load(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.loading.insert(path.clone());
        let epoch = self.epoch;
        let source = path.clone();
        let job = cx
            .background_executor()
            .spawn(async move { decoder::decode(&source, SCREEN_EDGE) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                this.loading.remove(&path);
                match result {
                    Ok(picture) => {
                        let wanted = this.current() == Some(&path);
                        for old in this.pictures.insert(path, Arc::new(picture)) {
                            this.release(&old.image, cx);
                        }
                        // 重新讀取時路徑沒變，也要換成新的內容。
                        if wanted {
                            this.present(cx);
                        }
                    }
                    Err(reason) => {
                        this.failed.insert(path, reason);
                    }
                }
                this.pump(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// 顯示目前這張；有旋轉就先在背景轉好。
    fn present(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.current().cloned() else {
            return;
        };
        let Some(picture) = self.pictures.get(&path).cloned() else {
            return;
        };
        let turns = self.turns;
        if turns == 0 {
            self.turning = None;
            self.show(path, turns, picture, cx);
            return;
        }
        let job = cx
            .background_executor()
            .spawn(async move { Arc::new(picture.rotated(turns)) });
        self.turning = Some(cx.spawn(async move |this, cx| {
            let picture = job.await;
            let _ = this.update(cx, |this, cx| this.show(path, turns, picture, cx));
        }));
    }

    fn show(&mut self, path: PathBuf, turns: u8, picture: Arc<Picture>, cx: &mut Context<Self>) {
        let same_file = self.shown.as_ref().is_some_and(|shown| shown.path == path);
        self.viewport.reset_fit(dims(&picture), self.view);
        if picture.animated && !(same_file && self.animation.is_some()) {
            self.animate(path.clone(), cx);
        }
        let old = self.shown.replace(Shown {
            path,
            turns,
            picture,
        });
        if let Some(old) = old {
            self.release(&old.picture.image, cx);
        }
        self.set_frame(None, cx);
        self.load_info(cx);
        cx.notify();
    }

    /// 放大到手上的像素不夠用時，補解原圖。
    fn sharpen_if_needed(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else {
            return;
        };
        let picture = &shown.picture;
        let drawn = picture.size.0.max(picture.size.1) as f32 * self.viewport.zoom();
        if self.sharpen.is_some()
            || picture.animated
            || !picture.is_reduced()
            || drawn <= picture.pixel_edge() as f32 * 1.1
        {
            return;
        }
        let (path, turns) = (shown.path.clone(), shown.turns);
        let source = path.clone();
        let job = cx.background_executor().spawn(async move {
            let full = decoder::decode(&source, FULL_EDGE)?;
            Ok::<_, String>(if turns == 0 {
                full
            } else {
                full.rotated(turns)
            })
        });
        self.sharpen = Some(cx.spawn(async move |this, cx| {
            // 解不開（例如記憶體不夠）就繼續用縮小版。
            let Ok(full) = job.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let Some(shown) = &mut this.shown else {
                    return;
                };
                if shown.path == path && shown.turns == turns {
                    let old = std::mem::replace(&mut shown.picture, Arc::new(full));
                    this.release(&old.image, cx);
                    cx.notify();
                }
            });
        }));
    }

    /// 沒有地方在用了就釋放顯示卡貼圖。
    fn release(&self, image: &Arc<RenderImage>, cx: &mut Context<Self>) {
        let same = |other: &Arc<RenderImage>| Arc::ptr_eq(image, other);
        let used = self.shown.as_ref().is_some_and(|s| same(&s.picture.image))
            || self.frame.as_ref().is_some_and(same)
            || self.pictures.values().any(|p| same(&p.image))
            || self.thumbs.values().flatten().any(same);
        if !used {
            cx.drop_image(image.clone(), None);
        }
    }

    // ---------- 動圖 ----------

    fn animate(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let frames = decoder::play(&path);
        self.animation = Some(cx.spawn(async move |this, cx| {
            let mut due = Instant::now();
            while let Ok((image, delay)) = frames.recv().await {
                // 暫停時停在這裡，手上這格留到繼續播放再畫。
                let turns = loop {
                    match this.read_with(cx, |this, _| (this.playing, this.turns)) {
                        Ok((true, turns)) => break turns,
                        Ok((false, _)) => {
                            cx.background_executor()
                                .timer(Duration::from_millis(100))
                                .await;
                        }
                        Err(_) => return,
                    }
                };
                let image = if turns == 0 {
                    image
                } else {
                    cx.background_executor()
                        .spawn(async move { decoder::rotate(&image, turns) })
                        .await
                };
                cx.background_executor()
                    .timer(due.saturating_duration_since(Instant::now()))
                    .await;
                due = Instant::now() + delay;
                let updated = this.update(cx, |this, cx| {
                    // 剛好在這時候按了旋轉：方向不對的這格跳過。
                    if this
                        .shown
                        .as_ref()
                        .is_some_and(|shown| shown.turns == turns)
                    {
                        this.set_frame(Some(image), cx);
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    return;
                }
            }
        }));
    }

    fn set_frame(&mut self, frame: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        if let Some(old) = std::mem::replace(&mut self.frame, frame) {
            self.release(&old, cx);
        }
    }

    fn is_animated(&self) -> bool {
        self.shown
            .as_ref()
            .is_some_and(|shown| shown.picture.animated)
    }

    // ---------- 縮圖與資訊 ----------

    /// 縮圖列放得下的範圍，目前這張盡量在中間。
    fn thumb_range(&self) -> std::ops::Range<usize> {
        let width = self.view.0 / self.scale + if self.layout.info { INFO_W } else { 0.0 };
        let count = ((width / (THUMB_W + THUMB_GAP)) as usize).clamp(1, 60);
        let start = self
            .index
            .saturating_sub(count / 2)
            .min(self.files.len().saturating_sub(count));
        start..(start + count).min(self.files.len())
    }

    fn show_strip(&self) -> bool {
        self.layout.thumbnails && self.files.len() > 1 && !self.fullscreen
    }

    /// 一次做一張看得到的縮圖，離目前這張近的先做。
    fn pump_thumbs(&mut self, cx: &mut Context<Self>) {
        // 目前這張先解好；正在解碼的等它解完直接縮小，不要同一個檔案解兩次。
        if self.thumb_loading || !self.show_strip() || self.is_busy() {
            return;
        }
        let missing = self
            .thumb_range()
            .filter(|&i| {
                let path = &self.files[i];
                self.thumbs.get(path).is_none() && !self.loading.contains(path)
            })
            .min_by_key(|i| i.abs_diff(self.index));
        let Some(path) = missing.map(|i| self.files[i].clone()) else {
            return;
        };
        self.thumb_loading = true;
        let picture = self.pictures.get(&path).cloned();
        let source = path.clone();
        let job = cx.background_executor().spawn(async move {
            match picture {
                Some(picture) => Some(decoder::thumbnail_of(&picture, THUMB_EDGE)),
                None => decoder::thumbnail(&source, THUMB_EDGE).ok(),
            }
        });
        cx.spawn(async move |this, cx| {
            let thumb = job.await;
            let _ = this.update(cx, |this, cx| {
                this.thumb_loading = false;
                for old in this.thumbs.insert(path, thumb).into_iter().flatten() {
                    this.release(&old, cx);
                }
                this.pump_thumbs(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// 資訊面板開著時，讀目前這張的檔案大小與 EXIF。
    fn load_info(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.current().cloned() else {
            return;
        };
        if !self.layout.info || self.info.as_ref().is_some_and(|(of, _)| *of == path) {
            return;
        }
        let source = path.clone();
        let job = cx
            .background_executor()
            .spawn(async move { metadata::read(&source) });
        cx.spawn(async move |this, cx| {
            let rows = job.await;
            let _ = this.update(cx, |this, cx| {
                if this.current() == Some(&path) {
                    this.info = Some((path, rows));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn toggle_info(&mut self, cx: &mut Context<Self>) {
        self.layout.info = !self.layout.info;
        self.layout.save();
        self.load_info(cx);
        cx.notify();
    }

    fn toggle_thumbs(&mut self, cx: &mut Context<Self>) {
        self.layout.thumbnails = !self.layout.thumbnails;
        self.layout.save();
        self.pump_thumbs(cx);
        cx.notify();
    }

    // ---------- 縮放、旋轉、全螢幕 ----------

    fn image_dims(&self) -> Option<Dims> {
        self.shown.as_ref().map(|shown| dims(&shown.picture))
    }

    /// 滑鼠位置換成看圖區裡的實體像素。
    fn cursor(&self, position: Point<Pixels>) -> Dims {
        (
            (f32::from(position.x) - self.origin.0) * self.scale,
            (f32::from(position.y) - self.origin.1) * self.scale,
        )
    }

    fn center(&self) -> Dims {
        (self.view.0 * 0.5, self.view.1 * 0.5)
    }

    fn zoom(&mut self, factor: f32, at: Dims, cx: &mut Context<Self>) {
        if let Some(image) = self.image_dims() {
            self.viewport.zoom_at(factor, at, image, self.view);
            cx.notify();
        }
    }

    fn fit(&mut self, cx: &mut Context<Self>) {
        if let Some(image) = self.image_dims() {
            self.viewport.reset_fit(image, self.view);
            cx.notify();
        }
    }

    /// 適應視窗 ↔ 實際大小。
    fn toggle_actual(&mut self, at: Dims, cx: &mut Context<Self>) {
        if let Some(image) = self.image_dims() {
            self.viewport.toggle_actual(at, image, self.view);
            cx.notify();
        }
    }

    /// 只轉畫面，不改檔案。
    fn turn(&mut self, turns: u8, cx: &mut Context<Self>) {
        if self.shown.is_none() || self.is_busy() {
            return;
        }
        self.turns = (self.turns + turns) % 4;
        self.sharpen = None;
        self.present(cx);
        // 目前這張已經被擠出快取的話，`pump` 會重新解一次。
        self.pump(cx);
    }

    fn toggle_fullscreen(&mut self, window: &Window, cx: &mut Context<Self>) {
        window.toggle_fullscreen();
        self.wake_chrome(cx);
        cx.notify();
    }

    /// 全螢幕時滑鼠一動就顯示按鈕，停下來一陣子再收起來。
    fn wake_chrome(&mut self, cx: &mut Context<Self>) {
        self.last_move = Instant::now();
        if !self.chrome {
            self.chrome = true;
            cx.notify();
        }
        if self.chrome_timer {
            return;
        }
        self.chrome_timer = true;
        cx.spawn(async move |this, cx| {
            let mut wait = CHROME_IDLE;
            loop {
                cx.background_executor().timer(wait).await;
                let left = this.update(cx, |this, cx| {
                    let left = CHROME_IDLE.saturating_sub(this.last_move.elapsed());
                    if left.is_zero() {
                        this.chrome = false;
                        this.chrome_timer = false;
                        cx.notify();
                    }
                    left
                });
                match left {
                    Ok(left) if !left.is_zero() => wait = left,
                    _ => return,
                }
            }
        })
        .detach();
    }

    // ---------- 輸入 ----------

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let (ctrl, shift) = (key.modifiers.control, key.modifiers.shift);
        if key.modifiers.alt || key.modifiers.platform {
            return;
        }
        match (key.key.as_str(), ctrl) {
            ("o", true) if shift => self.pick(Pick::Folder, window, cx),
            ("o", true) => self.pick(Pick::File, window, cx),
            ("left" | "pageup", false) => self.step(-1, cx),
            ("right" | "pagedown", false) => self.step(1, cx),
            ("home", false) => self.step(isize::MIN, cx),
            ("end", false) => self.step(isize::MAX, cx),
            ("+" | "=" | "add", _) => self.zoom(ZOOM_STEP, self.center(), cx),
            ("-" | "_" | "subtract", _) => self.zoom(1.0 / ZOOM_STEP, self.center(), cx),
            ("0", _) | ("1", false) => self.fit(cx),
            ("2", false) => {
                if self.viewport.mode() != FitMode::ActualSize {
                    self.toggle_actual(self.center(), cx);
                }
            }
            ("r", _) => self.turn(if shift { 3 } else { 1 }, cx),
            ("f" | "f11", false) => self.toggle_fullscreen(window, cx),
            ("escape", false) if window.is_fullscreen() => self.toggle_fullscreen(window, cx),
            ("i", false) => self.toggle_info(cx),
            ("t", false) => self.toggle_thumbs(cx),
            ("space", false) if self.is_animated() => self.toggle_playing(cx),
            ("f5", false) => self.reload(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn toggle_playing(&mut self, cx: &mut Context<Self>) {
        self.playing = !self.playing;
        cx.notify();
    }

    /// 滾輪縮放；按著 Ctrl 是切換上下張。
    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        // 換算成滾輪的格數；觸控板送的是像素。
        let lines = match event.delta {
            ScrollDelta::Lines(delta) => delta.y,
            ScrollDelta::Pixels(delta) => f32::from(delta.y) / 48.0,
        };
        if event.modifiers.control {
            self.scroll_files(lines, cx);
        } else if lines != 0.0 {
            // Windows 設定一次捲三行，滾一格會送來 3：還是只算一格。
            let steps = match event.delta {
                ScrollDelta::Lines(_) => lines.signum(),
                ScrollDelta::Pixels(_) => lines.clamp(-3.0, 3.0),
            };
            self.zoom(1.15f32.powf(steps), self.cursor(event.position), cx);
        }
    }

    fn scroll_files(&mut self, lines: f32, cx: &mut Context<Self>) {
        self.wheel += lines;
        if self.wheel.abs() >= 1.0 {
            let back = self.wheel > 0.0;
            self.wheel = 0.0;
            self.step(if back { -1 } else { 1 }, cx);
        }
    }

    fn on_stage_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.click_count == 2 {
            self.toggle_actual(self.cursor(event.position), cx);
        } else if self.can_drag() {
            self.drag = Some(event.position);
            cx.notify();
        }
    }

    fn can_drag(&self) -> bool {
        self.image_dims()
            .is_some_and(|image| self.viewport.overflows(image, self.view))
    }

    fn on_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.fullscreen {
            self.wake_chrome(cx);
        }
        if event.pressed_button != Some(MouseButton::Left) {
            // 在視窗外面放開的。
            self.drag = None;
        }
        if let (Some(from), Some(image)) = (self.drag, self.image_dims()) {
            let delta = event.position - from;
            self.drag = Some(event.position);
            self.viewport.pan_by(
                (
                    f32::from(delta.x) * self.scale,
                    f32::from(delta.y) * self.scale,
                ),
                image,
                self.view,
            );
            cx.notify();
        }
    }

    // ---------- 畫面 ----------

    /// 看圖區的大小跟著視窗、面板改變。
    fn measure(&mut self, window: &Window) {
        self.fullscreen = window.is_fullscreen();
        self.scale = window.scale_factor();
        let size = window.viewport_size();
        let (mut w, mut h) = (f32::from(size.width), f32::from(size.height));
        self.origin = (0.0, 0.0);
        if !self.fullscreen {
            self.origin.1 = TOOLBAR_H;
            h -= TOOLBAR_H;
            if self.layout.info {
                w -= INFO_W;
            }
            if self.show_strip() {
                h -= STRIP_H;
            }
        }
        let view = (w.max(1.0) * self.scale, h.max(1.0) * self.scale);
        if view != self.view {
            self.view = view;
            if let Some(image) = self.image_dims() {
                self.viewport.on_resize(image, view);
            }
        }
    }

    fn render_stage(&self, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut stage = div()
            .id("stage")
            .relative()
            .flex_1()
            .h_full()
            .min_w_0()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_stage_down))
            .on_scroll(cx.listener(Self::on_scroll));
        if self.fullscreen {
            stage = stage.bg(rgb(0x000000));
        }
        if self.can_drag() {
            stage = if self.drag.is_some() {
                stage.cursor_grabbing()
            } else {
                stage.cursor_grab()
            };
        }
        if let Some(problem) = &self.problem {
            return stage.child(self.render_empty(t, Some(problem), cx));
        }
        let Some(path) = self.current() else {
            // 掃描資料夾時先留白，不要閃一下「開啟圖片」。
            let scanning = self.scan.is_some();
            return stage.children((!scanning).then(|| self.render_empty(t, None, cx)));
        };
        if let Some(reason) = self.failed.get(path) {
            stage = stage.child(message(t, "打不開這張圖片", Some(reason)));
        } else if let Some(shown) = &self.shown {
            let image = self.frame.as_ref().unwrap_or(&shown.picture.image);
            let (x, y, w, h) = self.viewport.placement(dims(&shown.picture), self.view);
            let at = |v: f32| px(v / self.scale);
            stage = stage.child(
                img(image.clone())
                    .absolute()
                    .left(at(x))
                    .top(at(y))
                    .w(at(w))
                    .h(at(h))
                    .object_fit(ObjectFit::Fill),
            );
        }
        if self.is_busy() && self.busy_since.elapsed() >= BUSY_DELAY {
            stage = stage.child(
                div()
                    .absolute()
                    .bottom(px(16.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(4.))
                            .bg(t.card)
                            .border_1()
                            .border_color(t.card_border)
                            .text_xs()
                            .text_color(t.text)
                            .child("讀取中…"),
                    ),
            );
        }
        if self.files.len() > 1 && (!self.fullscreen || self.chrome) {
            if self.index > 0 {
                stage = stage.child(self.render_step(t, cx, -1));
            }
            if self.index + 1 < self.files.len() {
                stage = stage.child(self.render_step(t, cx, 1));
            }
        }
        stage
    }

    /// 看圖區左右兩邊的上一張、下一張。
    fn render_step(&self, t: Theme, cx: &mut Context<Self>, delta: isize) -> Div {
        let (id, glyph, tip) = if delta < 0 {
            ("previous", Glyph::ChevronLeft, "上一張（←）")
        } else {
            ("next", Glyph::ChevronRight, "下一張（→）")
        };
        let button = fluent::icon_button(t, glyph, t.text)
            .size(px(40.))
            .bg(t.card)
            .border_1()
            .border_color(t.card_border)
            .opacity(0.8)
            .id(id)
            .tooltip(tooltip(tip))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| this.step(delta, cx)));
        let side = div().absolute().top_0().bottom_0().flex().items_center();
        if delta < 0 {
            side.left(px(12.)).child(button)
        } else {
            side.right(px(12.)).child(button)
        }
    }

    fn render_empty(&self, t: Theme, problem: Option<&String>, cx: &mut Context<Self>) -> Div {
        let title = problem.map_or("把圖片或資料夾拖進來", String::as_str);
        message(t, title, None).child(
            div()
                .flex()
                .flex_row()
                .gap(px(8.))
                .pt(px(8.))
                .child(self.open_button(t, cx, "empty-file", "開啟圖片…", Pick::File))
                .child(self.open_button(t, cx, "empty-folder", "開啟資料夾…", Pick::Folder)),
        )
    }

    fn open_button(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        id: &'static str,
        label: &str,
        what: Pick,
    ) -> Stateful<Div> {
        fluent::button(t, label, ButtonKind::Standard)
            .id(id)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| this.pick(what, window, cx)))
    }

    /// 工具列的一個圖示按鈕。
    #[allow(clippy::too_many_arguments)]
    fn tool(
        &self,
        t: Theme,
        cx: &mut Context<Self>,
        id: &'static str,
        glyph: Glyph,
        tip: &'static str,
        state: Tool,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let color = match state {
            Tool::Off => t.disabled,
            Tool::Active => t.accent,
            Tool::Normal => t.text,
        };
        let button = fluent::icon_button(t, glyph, color)
            .when(state == Tool::Active, |b| b.bg(t.nav_selected))
            .id(id)
            .tooltip(tooltip(tip));
        if state == Tool::Off {
            return button;
        }
        button.on_click(cx.listener(move |this, _, window, cx| f(this, window, cx)))
    }

    fn render_toolbar(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let has = |yes: bool| if yes { Tool::Normal } else { Tool::Off };
        let active = |yes: bool| if yes { Tool::Active } else { Tool::Normal };
        let image = has(self.shown.is_some() && self.problem.is_none());
        let zoom = if image == Tool::Off {
            "—".to_string()
        } else {
            format!("{}%", self.viewport.zoom_percent())
        };
        let mut bar = div()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .h(px(TOOLBAR_H))
            .px(px(8.))
            .bg(t.window)
            .border_b_1()
            .border_color(t.card_border)
            .child(self.tool(
                t,
                cx,
                "open-file",
                Glyph::Picture,
                "開啟圖片（Ctrl+O）",
                Tool::Normal,
                |this, window, cx| this.pick(Pick::File, window, cx),
            ))
            .child(self.tool(
                t,
                cx,
                "open-folder",
                Glyph::Folder,
                "開啟資料夾（Ctrl+Shift+O）",
                Tool::Normal,
                |this, window, cx| this.pick(Pick::Folder, window, cx),
            ))
            .child(self.render_name(t));
        if self.is_animated() {
            bar = bar.child(
                fluent::button(
                    t,
                    if self.playing { "暫停" } else { "播放" },
                    ButtonKind::Standard,
                )
                .min_w(px(64.))
                .id("play")
                .tooltip(tooltip("播放或暫停動圖（空白鍵）"))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_playing(cx))),
            );
        }
        bar.child(self.tool(
            t,
            cx,
            "zoom-out",
            Glyph::ZoomOut,
            "縮小（−）",
            image,
            |this, _, cx| this.zoom(1.0 / ZOOM_STEP, this.center(), cx),
        ))
        .child(
            fluent::value_text(t, zoom, 48.0)
                .justify_center()
                .cursor_pointer()
                .id("zoom")
                .tooltip(tooltip("切換適應視窗與實際大小（點兩下圖片也可以）"))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_actual(this.center(), cx))),
        )
        .child(self.tool(
            t,
            cx,
            "zoom-in",
            Glyph::ZoomIn,
            "放大（+）",
            image,
            |this, _, cx| this.zoom(ZOOM_STEP, this.center(), cx),
        ))
        .child(self.tool(
            t,
            cx,
            "fit",
            Glyph::Fit,
            "適應視窗（1）",
            image,
            |this, _, cx| this.fit(cx),
        ))
        .child(self.tool(
            t,
            cx,
            "rotate",
            Glyph::Rotate,
            "向右轉 90°（R，Shift+R 向左），不會改到檔案",
            image,
            |this, _, cx| this.turn(1, cx),
        ))
        .child(self.tool(
            t,
            cx,
            "info",
            Glyph::Info,
            "圖片資訊（I）",
            active(self.layout.info),
            |this, _, cx| this.toggle_info(cx),
        ))
        .child(self.tool(
            t,
            cx,
            "thumbnails",
            Glyph::Thumbnails,
            "縮圖列（T）",
            active(self.layout.thumbnails),
            |this, _, cx| this.toggle_thumbs(cx),
        ))
        .child(self.tool(
            t,
            cx,
            "fullscreen",
            if self.fullscreen {
                Glyph::ExitFullScreen
            } else {
                Glyph::FullScreen
            },
            if self.fullscreen {
                "離開全螢幕（Esc）"
            } else {
                "全螢幕（F11）"
            },
            Tool::Normal,
            |this, window, cx| this.toggle_fullscreen(window, cx),
        ))
    }

    /// 工具列中間：檔名、第幾張。
    fn render_name(&self, t: Theme) -> Div {
        let mut name = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.))
            .flex_1()
            .min_w_0()
            .px(px(8.));
        if let Some(path) = self.current() {
            name = name
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text)
                        .child(name_of(path)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(t.text_secondary)
                        .child(format!("{} / {}", self.index + 1, self.files.len())),
                );
        }
        name
    }

    fn render_info(&self, t: Theme) -> Stateful<Div> {
        let mut panel = div()
            .id("info-panel")
            .flex_none()
            .w(px(INFO_W))
            .h_full()
            .overflow_y_scroll()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .border_l_1()
            .border_color(t.card_border)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child("圖片資訊"),
            );
        let Some(path) = self.current() else {
            return panel.child(info_row(t, "", "還沒有開啟圖片"));
        };
        panel = panel.child(info_row(t, "檔名", &name_of(path)));
        if let Some(folder) = path.parent() {
            panel = panel.child(info_row(t, "資料夾", &folder.display().to_string()));
        }
        if let Some(shown) = self.shown.as_ref().filter(|shown| shown.path == *path) {
            // 顯示檔案本身的寬高，不受畫面旋轉影響。
            let (mut w, mut h) = shown.picture.size;
            if shown.turns % 2 == 1 {
                (w, h) = (h, w);
            }
            let format = match shown.picture.animated {
                true => format!("{}（動圖）", shown.picture.format),
                false => shown.picture.format.clone(),
            };
            panel = panel
                .child(info_row(t, "尺寸", &format!("{w} × {h}")))
                .child(info_row(t, "格式", &format));
        }
        if let Some((_, rows)) = self.info.as_ref().filter(|(of, _)| of == path) {
            for (name, value) in rows {
                panel = panel.child(info_row(t, name, value));
            }
        }
        panel
    }

    fn render_strip(&self, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut strip = div()
            .id("thumbnails-strip")
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(THUMB_GAP))
            .h(px(STRIP_H))
            .overflow_hidden()
            .border_t_1()
            .border_color(t.card_border)
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let lines = match event.delta {
                    ScrollDelta::Lines(delta) => delta.y.signum() * delta.y.abs().ceil().min(1.0),
                    ScrollDelta::Pixels(delta) => f32::from(delta.y) / 48.0,
                };
                this.scroll_files(lines, cx);
            }));
        for i in self.thumb_range() {
            let selected = i == self.index;
            let border = if selected { t.accent } else { t.card_border };
            let thumb: AnyElement = match self.thumbs.get(&self.files[i]) {
                Some(Some(image)) => img(image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                // 做不出縮圖的（檔案壞了）放一個警告圖示。
                Some(None) => fluent::icon(Glyph::Warning, t.text_tertiary).into_any_element(),
                None => div().into_any_element(),
            };
            strip = strip.child(
                div()
                    .id(("thumb", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(THUMB_W))
                    .h(px(THUMB_H))
                    .p(px(1.))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(t.card)
                    .border_2()
                    .border_color(border)
                    .cursor_pointer()
                    .when(!selected, |d| d.opacity(0.75).hover(|s| s.opacity(1.0)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if i < this.files.len() && i != this.index {
                            this.select(i, cx);
                        }
                    }))
                    .child(thumb),
            );
        }
        strip
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Normal,
    /// 開著的面板。
    Active,
    /// 沒有圖片時不能按。
    Off,
}

fn dims(picture: &Picture) -> Dims {
    (picture.size.0 as f32, picture.size.1 as f32)
}

/// 看圖區中間的說明文字。
fn message(t: Theme, title: &str, detail: Option<&str>) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .px(px(64.))
        .child(
            fluent::icon(Glyph::Picture, t.text_tertiary)
                .text_size(px(40.))
                .line_height(px(48.)),
        )
        .child(div().text_color(t.text).child(title.to_string()))
        .children(detail.map(|detail| {
            div()
                .text_sm()
                .text_color(t.text_secondary)
                .child(detail.to_string())
        }))
}

fn info_row(t: Theme, name: &str, value: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .text_xs()
                .text_color(t.text_secondary)
                .child(name.to_string()),
        )
        .child(div().text_sm().text_color(t.text).child(value.to_string()))
}

/// 游標提示。
struct Tip(&'static str);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::app();
        div()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(4.))
            .bg(t.card)
            .border_1()
            .border_color(t.control_border)
            .text_xs()
            .text_color(t.text)
            .child(self.0)
    }
}

fn tooltip(text: &'static str) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView {
    move |_, cx| cx.new(|_| Tip(text)).into()
}

impl Render for ViewerWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.measure(window);
        self.sharpen_if_needed(cx);
        self.pump_thumbs(cx);
        let title = match self.current() {
            Some(path) => format!("{} - {TITLE}", name_of(path)),
            None => TITLE.to_string(),
        };
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }

        let t = Theme::app();
        let mut root = div()
            .id("viewer")
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(t.window)
            .text_color(t.text)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(Self::on_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().first() {
                    this.open(path.clone(), cx);
                }
            }));
        if self.fullscreen {
            root = root.child(self.render_stage(t, cx));
            if self.chrome {
                root = root.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .child(self.render_toolbar(t, cx)),
                );
            }
            return root;
        }
        root = root.child(self.render_toolbar(t, cx)).child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .child(self.render_stage(t, cx))
                .children(self.layout.info.then(|| self.render_info(t))),
        );
        root.children(self.show_strip().then(|| self.render_strip(t, cx)))
    }
}
