//! 系統匣與工作列圖示的點陣繪製（純 Rust，不依賴平台 API）。
//!
//! 跟 Windows 內建的匣圖示一樣是「單色字形＋透明背景」：深色工作列畫白色、
//! 淺色工作列畫黑色（`Glyph::rgba` 的 `light_taskbar`）。每個像素用 4×4
//! 超取樣算覆蓋率當 alpha，邊緣有反鋸齒，縮到 16px（100% 縮放）也清楚。
//!
//! 圖形都在 0~1 的正規化座標裡定義（y 向下），跟實際輸出尺寸無關。

// 只有 Windows 的匣執行緒會畫圖示；其他平台只跑單元測試。
#![cfg_attr(not(windows), allow(dead_code))]

/// 輸出邊長（px）。Windows 會依 DPI 縮放到 16／20／24／32。
pub const ICON_SIZE: u32 = 32;

/// 匣圖示要畫的字形。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Glyph {
    /// 喇叭：`level` 是音量（0.0~1.0），決定畫幾道聲波；`muted` 時改畫 ×。
    Speaker { level: f32, muted: bool },
    /// 太陽（亮度）。
    Sun,
}

impl Glyph {
    /// 音量對應的聲波數（0~3），跟 Windows／EarTrumpet 一樣分三級。
    pub fn wave_count(level: f32) -> u8 {
        if level <= 0.001 {
            0
        } else if level <= 0.33 {
            1
        } else if level <= 0.66 {
            2
        } else {
            3
        }
    }

    /// 兩個字形看起來是否一樣（音量只比聲波數，避免每 1% 就重畫圖示）。
    pub fn same_look(&self, other: &Glyph) -> bool {
        match (self, other) {
            (
                Glyph::Speaker { level, muted },
                Glyph::Speaker {
                    level: other_level,
                    muted: other_muted,
                },
            ) => {
                muted == other_muted
                    && (*muted || Self::wave_count(*level) == Self::wave_count(*other_level))
            }
            (Glyph::Sun, Glyph::Sun) => true,
            _ => false,
        }
    }

    /// 某個正規化座標點是否在字形內。
    fn contains(&self, x: f32, y: f32) -> bool {
        match *self {
            Glyph::Speaker { level, muted } => speaker_contains(x, y, level, muted),
            Glyph::Sun => sun_contains(x, y),
        }
    }

    /// 畫成 `size`×`size`，每個像素是覆蓋率（0~255）。
    pub fn coverage(&self, size: u32) -> Vec<u8> {
        const SAMPLES: u32 = 4;
        let mut out = vec![0u8; (size * size) as usize];
        for py in 0..size {
            for px in 0..size {
                let mut hits = 0u32;
                for sy in 0..SAMPLES {
                    for sx in 0..SAMPLES {
                        let x = (px as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / size as f32;
                        let y = (py as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / size as f32;
                        if self.contains(x, y) {
                            hits += 1;
                        }
                    }
                }
                out[(py * size + px) as usize] = (hits * 255 / (SAMPLES * SAMPLES)) as u8;
            }
        }
        out
    }

    /// 畫成 `ICON_SIZE`×`ICON_SIZE` 的 RGBA（未預乘 alpha）。
    pub fn rgba(&self, light_taskbar: bool) -> Vec<u8> {
        let color: u8 = if light_taskbar { 0x1c } else { 0xff };
        self.coverage(ICON_SIZE)
            .into_iter()
            .flat_map(|alpha| match alpha {
                0 => [0; 4],
                _ => [color, color, color, alpha],
            })
            .collect()
    }
}

/// 點 (x, y) 到線段 (ax, ay)-(bx, by) 的距離。
fn distance_to_segment(x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((x - ax) * dx + (y - ay) * dy) / len2).clamp(0.0, 1.0)
    };
    let (cx, cy) = (ax + t * dx, ay + t * dy);
    ((x - cx).powi(2) + (y - cy).powi(2)).sqrt()
}

fn speaker_contains(x: f32, y: f32, level: f32, muted: bool) -> bool {
    // 喇叭本體：左邊的小方塊。
    if (0.08..0.27).contains(&x) && (0.37..0.63).contains(&y) {
        return true;
    }
    // 喇叭錐：從本體往右張開的梯形。
    if (0.26..0.50).contains(&x) {
        let half = 0.13 + (x - 0.26) / 0.24 * 0.24;
        if (y - 0.5).abs() <= half {
            return true;
        }
    }
    if muted {
        // 靜音：右邊一個 ×。
        let (cx, cy, r, w) = (0.75, 0.5, 0.15, 0.055);
        return distance_to_segment(x, y, cx - r, cy - r, cx + r, cy + r) <= w
            || distance_to_segment(x, y, cx - r, cy + r, cx + r, cy - r) <= w;
    }
    // 聲波：以喇叭口為圓心的弧，只畫右側 ±48° 內。
    let (cx, cy) = (0.46, 0.5);
    let (dx, dy) = (x - cx, y - cy);
    if dx <= 0.0 {
        return false;
    }
    let angle = dy.atan2(dx).abs();
    if angle > 48f32.to_radians() {
        return false;
    }
    let dist = (dx * dx + dy * dy).sqrt();
    const RADII: [f32; 3] = [0.16, 0.29, 0.42];
    const HALF_WIDTH: f32 = 0.035;
    RADII
        .iter()
        .take(Glyph::wave_count(level) as usize)
        .any(|r| (dist - r).abs() <= HALF_WIDTH)
}

fn sun_contains(x: f32, y: f32) -> bool {
    let (cx, cy) = (0.5, 0.5);
    let (dx, dy) = (x - cx, y - cy);
    if (dx * dx + dy * dy).sqrt() <= 0.17 {
        return true;
    }
    (0..8).any(|k| {
        let a = k as f32 * std::f32::consts::FRAC_PI_4;
        let (s, c) = a.sin_cos();
        distance_to_segment(
            x,
            y,
            cx + c * 0.28,
            cy + s * 0.28,
            cx + c * 0.42,
            cy + s * 0.42,
        ) <= 0.045
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coverage(glyph: Glyph) -> usize {
        glyph
            .rgba(false)
            .chunks(4)
            .filter(|pixel| pixel[3] > 0)
            .count()
    }

    #[test]
    fn wave_count_has_three_levels() {
        assert_eq!(Glyph::wave_count(0.0), 0);
        assert_eq!(Glyph::wave_count(0.2), 1);
        assert_eq!(Glyph::wave_count(0.5), 2);
        assert_eq!(Glyph::wave_count(1.0), 3);
    }

    #[test]
    fn louder_speaker_draws_more_waves() {
        let silent = coverage(Glyph::Speaker {
            level: 0.0,
            muted: false,
        });
        let quiet = coverage(Glyph::Speaker {
            level: 0.2,
            muted: false,
        });
        let loud = coverage(Glyph::Speaker {
            level: 0.9,
            muted: false,
        });
        assert!(silent < quiet && quiet < loud);
    }

    #[test]
    fn glyphs_fit_inside_the_icon() {
        for glyph in [
            Glyph::Sun,
            Glyph::Speaker {
                level: 1.0,
                muted: false,
            },
            Glyph::Speaker {
                level: 1.0,
                muted: true,
            },
        ] {
            let rgba = glyph.rgba(true);
            assert_eq!(rgba.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
            // 最外圈像素留白，縮小時不會貼邊。
            for i in 0..ICON_SIZE {
                for (x, y) in [(i, 0), (i, ICON_SIZE - 1), (0, i), (ICON_SIZE - 1, i)] {
                    assert_eq!(rgba[((y * ICON_SIZE + x) * 4 + 3) as usize], 0);
                }
            }
        }
    }

    #[test]
    fn same_look_ignores_small_volume_changes() {
        let a = Glyph::Speaker {
            level: 0.70,
            muted: false,
        };
        let b = Glyph::Speaker {
            level: 0.71,
            muted: false,
        };
        let c = Glyph::Speaker {
            level: 0.71,
            muted: true,
        };
        assert!(a.same_look(&b));
        assert!(!a.same_look(&c));
        assert!(!a.same_look(&Glyph::Sun));
    }
}
