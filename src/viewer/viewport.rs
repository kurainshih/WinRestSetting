//! 看圖的縮放與平移計算（純數值，跟畫面元件無關）。
//!
//! 改自 ViewRS 的 `src/viewer.rs`（MIT，見 THIRD_PARTY_NOTICES.md）：以游標為中心縮放、
//! 適應視窗／實際大小切換、平移邊界。拿掉無邊框貼圖模式。
//!
//! 單位是「實體像素」：100% 就是圖片的一個像素對到螢幕的一個像素，Windows 縮放比例設
//! 125%、150% 時也不會被放大變糊（ViewRS 用的是邏輯像素）。

/// 最小縮放倍率（2%，上萬像素的大圖也放得進視窗）。
pub const MIN_ZOOM: f32 = 0.02;
/// 最大縮放倍率（1000%）。
pub const MAX_ZOOM: f32 = 10.0;
/// 按鈕、鍵盤一次放大的倍數。
pub const ZOOM_STEP: f32 = 1.25;

/// 寬、高（實體像素）。
pub type Dims = (f32, f32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FitMode {
    /// 整張放進視窗；比視窗小的圖維持 100%。
    #[default]
    FitWindow,
    /// 實際大小（100%）。
    ActualSize,
    /// 使用者自己縮放或拖曳過。
    Manual,
}

/// 目前的縮放倍率，與圖片中心相對於畫面中心的位移。
#[derive(Clone, Copy, Debug)]
pub struct Viewport {
    zoom: f32,
    pan: Dims,
    mode: FitMode,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: (0.0, 0.0),
            mode: FitMode::FitWindow,
        }
    }
}

impl Viewport {
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn zoom_percent(&self) -> u32 {
        (self.zoom * 100.0).round() as u32
    }

    pub fn mode(&self) -> FitMode {
        self.mode
    }

    /// 圖片在畫面裡的位置：左、上、寬、高。
    pub fn placement(&self, img: Dims, view: Dims) -> (f32, f32, f32, f32) {
        let (w, h) = (img.0 * self.zoom, img.1 * self.zoom);
        (
            (view.0 - w) * 0.5 + self.pan.0,
            (view.1 - h) * 0.5 + self.pan.1,
            w,
            h,
        )
    }

    /// 圖片有沒有超出畫面（超出才需要拖曳）。
    pub fn overflows(&self, img: Dims, view: Dims) -> bool {
        img.0 * self.zoom > view.0 + 0.5 || img.1 * self.zoom > view.1 + 0.5
    }

    /// 整張放進畫面的倍率，不會把小圖放大。
    pub fn fit_zoom(img: Dims, view: Dims) -> f32 {
        if img.0 <= 0.0 || img.1 <= 0.0 || view.0 <= 0.0 || view.1 <= 0.0 {
            return 1.0;
        }
        (view.0 / img.0).min(view.1 / img.1).clamp(MIN_ZOOM, 1.0)
    }

    pub fn reset_fit(&mut self, img: Dims, view: Dims) {
        self.zoom = Self::fit_zoom(img, view);
        self.pan = (0.0, 0.0);
        self.mode = FitMode::FitWindow;
    }

    /// 在「適應視窗」與「實際大小」之間切換；`cursor` 底下的像素留在原位。
    pub fn toggle_actual(&mut self, cursor: Dims, img: Dims, view: Dims) {
        if self.mode == FitMode::ActualSize {
            self.reset_fit(img, view);
        } else {
            self.zoom_to(1.0, cursor, img, view);
            self.mode = FitMode::ActualSize;
        }
    }

    /// 以 `cursor` 為中心縮放 `factor` 倍。
    pub fn zoom_at(&mut self, factor: f32, cursor: Dims, img: Dims, view: Dims) {
        let next = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (next - self.zoom).abs() < f32::EPSILON {
            return;
        }
        self.zoom_to(next, cursor, img, view);
        self.mode = FitMode::Manual;
    }

    fn zoom_to(&mut self, zoom: f32, cursor: Dims, img: Dims, view: Dims) {
        let ratio = zoom / self.zoom.max(MIN_ZOOM);
        let rel = (cursor.0 - view.0 * 0.5, cursor.1 - view.1 * 0.5);
        self.pan.0 = rel.0 - (rel.0 - self.pan.0) * ratio;
        self.pan.1 = rel.1 - (rel.1 - self.pan.1) * ratio;
        self.zoom = zoom;
        self.clamp_pan(img, view);
    }

    /// 拖曳。圖片沒有超出畫面的那個方向固定置中。
    pub fn pan_by(&mut self, delta: Dims, img: Dims, view: Dims) {
        if !self.overflows(img, view) {
            return;
        }
        self.pan.0 += delta.0;
        self.pan.1 += delta.1;
        self.mode = FitMode::Manual;
        self.clamp_pan(img, view);
    }

    fn clamp_pan(&mut self, img: Dims, view: Dims) {
        let max_x = ((img.0 * self.zoom - view.0) * 0.5).max(0.0);
        let max_y = ((img.1 * self.zoom - view.1) * 0.5).max(0.0);
        self.pan.0 = self.pan.0.clamp(-max_x, max_x);
        self.pan.1 = self.pan.1.clamp(-max_y, max_y);
    }

    /// 視窗大小變了：適應視窗時重算倍率，其他模式只把位移收回範圍內。
    pub fn on_resize(&mut self, img: Dims, view: Dims) {
        if self.mode == FitMode::FitWindow {
            self.reset_fit(img, view);
        } else {
            self.clamp_pan(img, view);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_fills_the_stage_and_centers() {
        let (img, view) = ((3840.0, 2160.0), (1280.0, 800.0));
        let mut vp = Viewport::default();
        vp.reset_fit(img, view);
        let (x, y, w, h) = vp.placement(img, view);
        assert!((w - 1280.0).abs() < 1e-2 && (h - 720.0).abs() < 1e-2);
        assert!(x.abs() < 1e-2 && (y - 40.0).abs() < 1e-2);
        // 小圖不放大。
        assert_eq!(Viewport::fit_zoom((64.0, 64.0), view), 1.0);
    }

    #[test]
    fn zoom_keeps_the_pixel_under_the_cursor() {
        let (img, view) = ((2000.0, 1000.0), (1000.0, 800.0));
        let cursor = (700.0, 300.0);
        let mut vp = Viewport::default();
        vp.reset_fit(img, view);
        let pixel = |vp: &Viewport| {
            let (x, y, _, _) = vp.placement(img, view);
            ((cursor.0 - x) / vp.zoom(), (cursor.1 - y) / vp.zoom())
        };
        let before = pixel(&vp);
        vp.zoom_at(4.0, cursor, img, view);
        let after = pixel(&vp);
        assert!((before.0 - after.0).abs() < 1e-2 && (before.1 - after.1).abs() < 1e-2);
    }

    #[test]
    fn zoom_stays_in_range_and_recenters() {
        let (img, view) = ((800.0, 600.0), (800.0, 600.0));
        let mut vp = Viewport::default();
        vp.zoom_at(1000.0, (0.0, 0.0), img, view);
        assert_eq!(vp.zoom(), MAX_ZOOM);
        vp.pan_by((300.0, -200.0), img, view);
        vp.zoom_at(0.0001, (10.0, 10.0), img, view);
        assert_eq!(vp.zoom(), MIN_ZOOM);
        let (x, y, w, h) = vp.placement(img, view);
        assert!((x * 2.0 + w - view.0).abs() < 1e-2 && (y * 2.0 + h - view.1).abs() < 1e-2);
    }

    #[test]
    fn dragging_needs_overflow_and_stops_at_the_edge() {
        let (img, view) = ((800.0, 600.0), (1200.0, 800.0));
        let mut vp = Viewport::default();
        vp.reset_fit(img, view);
        vp.pan_by((120.0, -80.0), img, view);
        assert_eq!(vp.mode(), FitMode::FitWindow);
        vp.zoom_at(2.0, (600.0, 400.0), img, view);
        vp.pan_by((9999.0, 9999.0), img, view);
        let (x, y, _, _) = vp.placement(img, view);
        assert!(x.abs() < 1e-2 && y.abs() < 1e-2);
    }

    #[test]
    fn toggle_goes_to_actual_size_and_back() {
        let (img, view) = ((2400.0, 1600.0), (1200.0, 800.0));
        let mut vp = Viewport::default();
        vp.reset_fit(img, view);
        vp.toggle_actual((900.0, 200.0), img, view);
        assert_eq!((vp.mode(), vp.zoom()), (FitMode::ActualSize, 1.0));
        vp.toggle_actual((900.0, 200.0), img, view);
        assert_eq!((vp.mode(), vp.zoom()), (FitMode::FitWindow, 0.5));
    }
}
