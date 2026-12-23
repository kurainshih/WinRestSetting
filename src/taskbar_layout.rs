//! 工作列上那一塊（網速＋喇叭、太陽兩個按鈕）的排版、點擊判斷與上色。
//!
//! 純計算、不碰 Windows API，所以在 Linux 上也能測；視窗本身在 `taskbar_speed.rs`。
//!
//! ```text
//! 橫的工作列：  ↑ 12.3 KB/s  [喇叭][太陽] ｜ 通知區域
//!               ↓ 1.25 MB/s
//! ```

// 非 Windows 只有單元測試會用到。
#![cfg_attr(not(windows), allow(dead_code))]

use crate::icons::Glyph;

/// 可以點的三個區域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Button {
    /// 網速文字：開各軟體流量面板。
    Speed,
    /// 喇叭：音量面板。
    Volume,
    /// 太陽：螢幕面板。
    Display,
}

impl Button {
    pub const ALL: [Button; 3] = [Button::Speed, Button::Volume, Button::Display];
}

/// 視窗內座標的矩形（實體像素，右、下不含）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Area {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Layout {
    pub width: i32,
    pub height: i32,
    speed: Area,
    volume: Area,
    display: Area,
    /// 圖示字形的邊長。
    icon: i32,
    dpi: i32,
}

impl Layout {
    /// 橫的工作列：網速在左，兩個圖示接在右邊，高度跟工作列一樣。
    pub fn horizontal(text_width: i32, band_height: i32, dpi: i32) -> Self {
        let button = scale(32, dpi).min(band_height.max(scale(20, dpi)));
        let area = |left: i32, width: i32| Area {
            left,
            top: 0,
            right: left + width,
            bottom: band_height,
        };
        Self {
            width: text_width + 2 * button,
            height: band_height,
            speed: area(0, text_width),
            volume: area(text_width, button),
            display: area(text_width + button, button),
            icon: scale(16, dpi).min(button * 3 / 4),
            dpi,
        }
    }

    /// 直的工作列（Win10 放在左右兩側）：網速在上，圖示在下；夠寬就並排，不夠就疊起來。
    pub fn vertical(band_width: i32, text_height: i32, dpi: i32) -> Self {
        let button = scale(32, dpi);
        let side_by_side = band_width >= 2 * scale(24, dpi);
        let row = |index: i32, column: Option<i32>| {
            let (left, right) = match column {
                Some(0) => (0, band_width / 2),
                Some(_) => (band_width / 2, band_width),
                None => (0, band_width),
            };
            Area {
                left,
                top: text_height + index * button,
                right,
                bottom: text_height + (index + 1) * button,
            }
        };
        let (volume, display, rows) = if side_by_side {
            (row(0, Some(0)), row(0, Some(1)), 1)
        } else {
            (row(0, None), row(1, None), 2)
        };
        Self {
            width: band_width,
            height: text_height + rows * button,
            speed: Area {
                left: 0,
                top: 0,
                right: band_width,
                bottom: text_height,
            },
            volume,
            display,
            icon: scale(16, dpi).min(volume.width() * 3 / 4),
            dpi,
        }
    }

    pub fn area(&self, button: Button) -> Area {
        match button {
            Button::Speed => self.speed,
            Button::Volume => self.volume,
            Button::Display => self.display,
        }
    }

    /// 這個點在哪個按鈕上。
    pub fn hit(&self, x: i32, y: i32) -> Option<Button> {
        Button::ALL
            .into_iter()
            .find(|button| self.area(*button).contains(x, y))
    }

    /// 上色：`pixels` 進來時是 GDI 畫好的白字（黑底，亮度就是字形覆蓋率），
    /// 出去時是可以交給 `UpdateLayeredWindow` 的預乘 BGRA。
    ///
    /// 每個像素至少留 1/255 的不透明度：layered 視窗完全透明的地方，
    /// 滑鼠會直接穿到後面的工作列，那樣就得剛好點在筆畫上才有反應。
    pub fn compose(&self, pixels: &mut [u32], volume: Glyph, hover: Option<Button>, light: bool) {
        debug_assert_eq!(pixels.len(), (self.width * self.height).max(0) as usize);
        let color: u32 = if light { 0x10 } else { 0xff };
        let hover_alpha = if light { 0x14 } else { 0x20 };
        let icons = [
            (self.volume, volume.coverage(self.icon as u32)),
            (self.display, Glyph::Sun.coverage(self.icon as u32)),
        ];
        let highlight = hover.map(|button| {
            let area = self.area(button);
            let inset = scale(4, self.dpi).min(area.height() / 6);
            let side = scale(1, self.dpi);
            Area {
                left: area.left + side,
                top: area.top + inset,
                right: area.right - side,
                bottom: area.bottom - inset,
            }
        });
        for (index, pixel) in pixels.iter_mut().enumerate() {
            let (x, y) = (index as i32 % self.width, index as i32 / self.width);
            let text = *pixel;
            let mut ink = ((text >> 16) & 0xff)
                .max((text >> 8) & 0xff)
                .max(text & 0xff);
            for (area, coverage) in &icons {
                let left = area.left + (area.width() - self.icon) / 2;
                let top = area.top + (area.height() - self.icon) / 2;
                let (ix, iy) = (x - left, y - top);
                if (0..self.icon).contains(&ix) && (0..self.icon).contains(&iy) {
                    ink = ink.max(u32::from(coverage[(iy * self.icon + ix) as usize]));
                }
            }
            let under = match highlight {
                Some(area) => {
                    let covered = rounded_coverage(&area, scale(4, self.dpi) as f32, x, y);
                    (hover_alpha as f32 * covered).round() as u32
                }
                None => 0,
            }
            .max(1);
            // 字與底色同色（都是白或都是黑），疊起來只要算不透明度。
            let alpha = ink + under * (255 - ink) / 255;
            let channel = color * alpha / 255;
            *pixel = (alpha << 24) | (channel << 16) | (channel << 8) | channel;
        }
    }
}

fn scale(value: i32, dpi: i32) -> i32 {
    value * dpi / 96
}

/// 圓角矩形在這個像素的覆蓋率（0~1，邊緣有反鋸齒）。
fn rounded_coverage(area: &Area, radius: f32, x: i32, y: i32) -> f32 {
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let half = (area.width() as f32 / 2.0, area.height() as f32 / 2.0);
    let center = (area.left as f32 + half.0, area.top as f32 + half.1);
    let radius = radius.min(half.0).min(half.1);
    let dx = (px - center.0).abs() - half.0 + radius;
    let dy = (py - center.1).abs() - half.1 + radius;
    let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
    let distance = outside + dx.max(dy).min(0.0) - radius;
    (0.5 - distance).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOUD: Glyph = Glyph::Speaker {
        level: 1.0,
        muted: false,
    };

    fn layouts() -> Vec<Layout> {
        let mut all = Vec::new();
        for dpi in [96, 120, 144, 192] {
            for band in [30, 40, 48] {
                all.push(Layout::horizontal(scale(84, dpi), scale(band, dpi), dpi));
            }
            for band in [40, 62, 100] {
                all.push(Layout::vertical(scale(band, dpi), scale(40, dpi), dpi));
            }
        }
        all
    }

    #[test]
    fn buttons_fill_the_window_without_overlapping() {
        for layout in layouts() {
            let mut covered = 0;
            for button in Button::ALL {
                let area = layout.area(button);
                assert!(area.width() > 0 && area.height() > 0, "{layout:?}");
                assert!(area.right <= layout.width && area.bottom <= layout.height);
                assert!(layout.icon <= layout.volume.width());
                covered += area.width() * area.height();
            }
            assert_eq!(covered, layout.width * layout.height, "{layout:?}");
        }
    }

    #[test]
    fn icons_sit_right_next_to_the_speed() {
        let layout = Layout::horizontal(84, 48, 96);
        assert_eq!(layout.hit(10, 20), Some(Button::Speed));
        assert_eq!(layout.hit(84, 20), Some(Button::Volume));
        assert_eq!(layout.hit(84 + 32, 20), Some(Button::Display));
        assert_eq!(layout.hit(84 + 64, 20), None);
        assert_eq!(layout.hit(10, -1), None);
    }

    #[test]
    fn every_pixel_is_clickable_and_premultiplied() {
        for layout in layouts() {
            for light in [false, true] {
                let mut pixels = vec![0u32; (layout.width * layout.height) as usize];
                pixels[0] = 0x00ff_ffff;
                layout.compose(&mut pixels, LOUD, Some(Button::Speed), light);
                for pixel in &pixels {
                    let alpha = pixel >> 24;
                    assert!(alpha > 0);
                    assert!(pixel & 0xff <= alpha, "顏色不能超過不透明度");
                }
                assert_eq!(pixels[0] >> 24, 255);
            }
        }
    }

    #[test]
    fn both_icons_are_drawn_and_hover_only_touches_one_button() {
        let layout = Layout::horizontal(84, 48, 96);
        let paint = |hover| {
            let mut pixels = vec![0u32; (layout.width * layout.height) as usize];
            layout.compose(&mut pixels, LOUD, hover, false);
            pixels
        };
        let max_alpha = |pixels: &[u32], button| {
            pixels
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    let (x, y) = (*i as i32 % layout.width, *i as i32 / layout.width);
                    layout.hit(x, y) == Some(button)
                })
                .map(|(_, p)| p >> 24)
                .max()
                .unwrap()
        };
        let plain = paint(None);
        assert_eq!(max_alpha(&plain, Button::Speed), 1);
        assert_eq!(max_alpha(&plain, Button::Volume), 255);
        assert_eq!(max_alpha(&plain, Button::Display), 255);
        let hovered = paint(Some(Button::Speed));
        assert!(max_alpha(&hovered, Button::Speed) > 0x18);
        for (a, b) in plain.iter().zip(&hovered).enumerate().filter_map(|(i, p)| {
            (layout.hit(i as i32 % layout.width, 1) != Some(Button::Speed)).then_some(p)
        }) {
            assert_eq!(a, b);
        }
    }
}
