//! 把圖檔解成 GPUI 可以直接畫的像素。
//!
//! 改自 ViewRS 的 `src/decoder.rs`（MIT，見 THIRD_PARTY_NOTICES.md）。跟原版不同的地方：
//! - 半透明像素不再多除一次 alpha：GPUI 要的是沒有預乘的 BGRA，只有 SVG 畫出來是預乘的。
//! - 動圖邊播邊解（`play`），不先把所有格留在記憶體，也就不用限制格數；另外支援 APNG。
//! - 轉正（EXIF 方向）用 `image` 內建的功能。
//! - SVG 至少畫成 `SCREEN_EDGE` 像素，放大時邊緣還是清楚；不讀 SVG 裡指到的其他檔案。

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use fast_image_resize::pixels::{U8x3, U8x4};
use fast_image_resize::{self as fir};
use gpui::{RenderImage, swap_rgba_pa_to_bgra};
use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
use image::metadata::Orientation;
use image::{
    AnimationDecoder, DynamicImage, Frame, Frames, ImageBuffer, ImageDecoder, ImageFormat,
    ImageReader, Rgba, RgbaImage, imageops,
};
use smallvec::smallvec;

/// 一般瀏覽先縮到這個長邊：夠填滿大部分螢幕，記憶體與顯示卡用量又比原圖少很多。
/// 放大到不夠清楚時再用 `FULL_EDGE` 解一次。
pub const SCREEN_EDGE: u32 = 2048;
/// 顯示卡貼圖的上限（Direct3D 11）。
pub const FULL_EDGE: u32 = 16384;

/// 一張解好的圖。
pub struct Picture {
    pub image: Arc<RenderImage>,
    /// 圖片原本的寬高（已依 EXIF 方向與旋轉對調），跟 `image` 實際縮到多大無關。
    pub size: (u32, u32),
    /// 格式名稱，例如 `JPEG`。
    pub format: String,
    pub animated: bool,
}

impl Picture {
    /// 這份像素比原圖小（放大時要另外解原圖）。
    pub fn is_reduced(&self) -> bool {
        self.pixel_edge() < self.size.0.max(self.size.1)
    }

    /// 這份像素的長邊。
    pub fn pixel_edge(&self) -> u32 {
        let size = self.image.size(0);
        size.width.0.max(size.height.0).max(0) as u32
    }

    /// 順時針轉 `turns` 個 90 度。
    pub fn rotated(&self, turns: u8) -> Self {
        let (w, h) = self.size;
        Self {
            image: rotate(&self.image, turns),
            size: if turns % 2 == 1 { (h, w) } else { (w, h) },
            format: self.format.clone(),
            animated: self.animated,
        }
    }
}

/// 解碼，長邊超過 `max_edge` 就縮小。檔案壞到讓解碼器當掉也只回傳錯誤。
pub fn decode(path: &Path, max_edge: u32) -> Result<Picture, String> {
    catch_unwind(AssertUnwindSafe(|| decode_inner(path, max_edge)))
        .unwrap_or_else(|_| Err("圖片內容有問題，解碼時發生錯誤".to_string()))
}

/// 縮圖：長邊不超過 `edge`。
pub fn thumbnail(path: &Path, edge: u32) -> Result<Arc<RenderImage>, String> {
    decode(path, edge).map(|picture| picture.image)
}

/// 從已經解好的圖做縮圖，不用重讀檔案。
pub fn thumbnail_of(picture: &Picture, edge: u32) -> Arc<RenderImage> {
    match view(&picture.image) {
        Some(pixels) if pixels.width().max(pixels.height()) > edge => {
            let (w, h) = fit(pixels.width(), pixels.height(), edge);
            match resize::<U8x4>(pixels.as_raw(), pixels.dimensions(), (w, h))
                .and_then(|data| RgbaImage::from_raw(w, h, data))
            {
                Some(small) => render(small),
                None => picture.image.clone(),
            }
        }
        _ => picture.image.clone(),
    }
}

fn decode_inner(path: &Path, max_edge: u32) -> Result<Picture, String> {
    let bytes = std::fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "找不到檔案，可能已經移走或刪除".to_string(),
        std::io::ErrorKind::PermissionDenied => "沒有權限讀取這個檔案".to_string(),
        _ => format!("讀取檔案失敗：{e}"),
    })?;
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    // 先看內容，再看副檔名：副檔名寫錯的圖很常見；TGA 則沒有可以辨認的開頭。
    let format = image::guess_format(&bytes)
        .ok()
        .or_else(|| ImageFormat::from_extension(&ext));
    match format {
        _ if ext == "svg" || ext == "svgz" => decode_svg(&bytes, max_edge),
        Some(format) => decode_raster(&bytes, format, max_edge),
        None => Err("不支援這種檔案".to_string()),
    }
}

fn decode_raster(bytes: &[u8], format: ImageFormat, max_edge: u32) -> Result<Picture, String> {
    let (image, orientation) = match read_raster(bytes, format) {
        Ok(read) => read,
        Err(e) => match embedded_png(bytes, format) {
            Some(image) => (image, Orientation::NoTransforms),
            None => return Err(describe(&e)),
        },
    };
    let (w, h) = (image.width(), image.height());
    // 先縮小再轉正，要搬的像素少很多。
    let mut image = shrink(image, max_edge);
    image.apply_orientation(orientation);
    let turned = matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    Ok(Picture {
        size: if turned { (h, w) } else { (w, h) },
        image: render(to_bgra(image)),
        format: format!("{format:?}").to_ascii_uppercase(),
        animated: frames(bytes, format).is_some_and(|frames| frames.take(2).flatten().count() == 2),
    })
}

fn read_raster(
    bytes: &[u8],
    format: ImageFormat,
) -> image::ImageResult<(DynamicImage, Orientation)> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    // 預設上限 512 MB 會擋掉空拍、地圖這類上億像素的圖。
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(2 << 30);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    Ok((DynamicImage::from_decoder(decoder)?, orientation))
}

fn describe(error: &image::ImageError) -> String {
    match error {
        image::ImageError::Unsupported(_) => format!("不支援這種圖片：{error}"),
        image::ImageError::Limits(_) => "圖片太大，記憶體放不下".to_string(),
        _ => "圖片內容有問題，可能沒有下載完或已經損壞".to_string(),
    }
}

/// `.ico` 裡如果是沒有透明通道的 PNG，`image` 會拒絕；自己挑最大的那張來解。
fn embedded_png(bytes: &[u8], format: ImageFormat) -> Option<DynamicImage> {
    if format != ImageFormat::Ico {
        return None;
    }
    let count = usize::from(u16::from_le_bytes(bytes.get(4..6)?.try_into().ok()?));
    let field = |entry: &[u8], at: usize| -> Option<usize> {
        let raw = entry.get(at..at + 4)?.try_into().ok()?;
        Some(u32::from_le_bytes(raw) as usize)
    };
    let png = (0..count)
        .filter_map(|i| {
            let entry = bytes.get(6 + i * 16..22 + i * 16)?;
            let (len, start) = (field(entry, 8)?, field(entry, 12)?);
            bytes.get(start..start.checked_add(len)?)
        })
        .filter(|data| data.starts_with(b"\x89PNG\r\n\x1a\n"))
        .max_by_key(|data| data.len())?;
    image::load_from_memory_with_format(png, ImageFormat::Png).ok()
}

// ---------- 動圖 ----------

/// 一格畫面與它要停留多久。
pub type AnimationFrame = (Arc<RenderImage>, Duration);

fn frames(bytes: &[u8], format: ImageFormat) -> Option<Frames<'_>> {
    let input = Cursor::new(bytes);
    match format {
        ImageFormat::Gif => Some(GifDecoder::new(input).ok()?.into_frames()),
        ImageFormat::WebP => {
            let decoder = WebPDecoder::new(input).ok()?;
            decoder.has_animation().then(|| decoder.into_frames())
        }
        ImageFormat::Png => {
            let decoder = PngDecoder::new(input).ok()?;
            decoder.is_apng().ok()?.then_some(())?;
            Some(decoder.apng().ok()?.into_frames())
        }
        _ => None,
    }
}

/// 開一條執行緒不停地解動圖，只先解好兩格；接收端丟掉就結束。
pub fn play(path: &Path) -> async_channel::Receiver<AnimationFrame> {
    let (tx, rx) = async_channel::bounded(2);
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        let Ok(bytes) = std::fs::read(path) else {
            return;
        };
        let Ok(format) = image::guess_format(&bytes) else {
            return;
        };
        loop {
            let mut sent = 0;
            for frame in frames(&bytes, format).into_iter().flatten().flatten() {
                let delay = frame_delay(&frame);
                let image = shrink(DynamicImage::ImageRgba8(frame.into_buffer()), SCREEN_EDGE);
                if tx.send_blocking((render(to_bgra(image)), delay)).is_err() {
                    return;
                }
                sent += 1;
            }
            if sent < 2 {
                return;
            }
        }
    });
    rx
}

/// 跟瀏覽器一樣：沒寫或小於等於 10 毫秒的當成 100 毫秒。
fn frame_delay(frame: &Frame) -> Duration {
    let (numer, denom) = frame.delay().numer_denom_ms();
    match numer / denom.max(1) {
        0..=10 => Duration::from_millis(100),
        ms => Duration::from_millis(ms.into()),
    }
}

// ---------- SVG ----------

fn decode_svg(bytes: &[u8], max_edge: u32) -> Result<Picture, String> {
    use resvg::usvg;
    use std::sync::OnceLock;

    // 系統字型只載入一次，SVG 裡的文字才畫得出來。
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let fontdb = FONTS.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    });
    let mut options = usvg::Options {
        fontdb: fontdb.clone(),
        ..Default::default()
    };
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let bad = |e: &dyn std::fmt::Display| format!("SVG 內容有問題：{e}");
    let tree = usvg::Tree::from_data(bytes, &options).map_err(|e| bad(&e))?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let longest = w.max(h);
    let scale = longest.max(SCREEN_EDGE as f32).min(max_edge as f32) / longest;
    let pixels = |v: f32| ((v * scale).round() as u32).max(1);
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(pixels(w), pixels(h)).ok_or_else(|| bad(&"尺寸不正確"))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let (pw, ph) = (pixmap.width(), pixmap.height());
    let mut data = pixmap.take();
    // tiny-skia 的像素是預乘的，要還原。
    data.as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|px| swap_rgba_pa_to_bgra(px));
    let image = RgbaImage::from_raw(pw, ph, data).ok_or_else(|| bad(&"尺寸不正確"))?;
    Ok(Picture {
        image: render(image),
        size: ((w.round() as u32).max(1), (h.round() as u32).max(1)),
        format: "SVG".to_string(),
        animated: false,
    })
}

// ---------- 像素 ----------

fn render(bgra: RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(smallvec![Frame::new(bgra)]))
}

fn to_bgra(image: DynamicImage) -> RgbaImage {
    let mut pixels = image.into_rgba8();
    pixels
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|px| px.swap(0, 2));
    pixels
}

fn view(image: &RenderImage) -> Option<ImageBuffer<Rgba<u8>, &[u8]>> {
    let size = image.size(0);
    ImageBuffer::from_raw(
        size.width.0 as u32,
        size.height.0 as u32,
        image.as_bytes(0)?,
    )
}

/// 順時針轉 `turns` 個 90 度。
pub fn rotate(image: &Arc<RenderImage>, turns: u8) -> Arc<RenderImage> {
    match (turns % 4, view(image)) {
        (1, Some(pixels)) => render(imageops::rotate90(&pixels)),
        (2, Some(pixels)) => render(imageops::rotate180(&pixels)),
        (3, Some(pixels)) => render(imageops::rotate270(&pixels)),
        _ => image.clone(),
    }
}

fn fit(w: u32, h: u32, edge: u32) -> (u32, u32) {
    let scale = f64::from(edge) / f64::from(w.max(h).max(1));
    let side = |v: u32| ((f64::from(v) * scale).round() as u32).max(1);
    (side(w), side(h))
}

/// 長邊超過 `edge` 就縮小（SIMD，縮小時會平均周圍像素，不會有鋸齒）。
fn shrink(image: DynamicImage, edge: u32) -> DynamicImage {
    let size = (image.width(), image.height());
    if size.0.max(size.1) <= edge {
        return image;
    }
    let (w, h) = fit(size.0, size.1, edge);
    if image.color().has_alpha() {
        let pixels = image.into_rgba8();
        match resize::<U8x4>(&pixels, size, (w, h)).and_then(|data| RgbaImage::from_raw(w, h, data))
        {
            Some(small) => DynamicImage::ImageRgba8(small),
            None => DynamicImage::ImageRgba8(pixels).thumbnail_exact(w, h),
        }
    } else {
        let pixels = image.into_rgb8();
        match resize::<U8x3>(&pixels, size, (w, h))
            .and_then(|data| image::RgbImage::from_raw(w, h, data))
        {
            Some(small) => DynamicImage::ImageRgb8(small),
            None => DynamicImage::ImageRgb8(pixels).thumbnail_exact(w, h),
        }
    }
}

/// 直接指定像素型別：通用的 `Resizer::resize` 會把十幾種像素格式都編進 exe。
fn resize<P: fir::PixelTrait>(pixels: &[u8], from: (u32, u32), to: (u32, u32)) -> Option<Vec<u8>> {
    use fir::images::{TypedImage, TypedImageRef};
    let source = TypedImageRef::<P>::from_buffer(from.0, from.1, pixels).ok()?;
    let mut data = vec![0; to.0 as usize * to.1 as usize * size_of::<P>()];
    let mut target = TypedImage::<P>::from_buffer(to.0, to.1, &mut data).ok()?;
    let options = fir::ResizeOptions::new()
        .resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Bilinear));
    fir::Resizer::new()
        .resize_typed(&source, &mut target, &options)
        .ok()?;
    drop(target);
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Delay;
    use image::codecs::gif::GifEncoder;

    /// 寫進暫存檔再解開。
    fn decode_bytes(name: &str, bytes: &[u8], edge: u32) -> Result<Picture, String> {
        let path = temp(name);
        std::fs::write(&path, bytes).unwrap();
        let picture = decode(&path, edge);
        let _ = std::fs::remove_file(&path);
        picture
    }

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("winrest-{}-{name}", std::process::id()))
    }

    fn encode(image: DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn solid(w: u32, h: u32, color: [u8; 4]) -> DynamicImage {
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(w, h, Rgba(color)))
    }

    fn pixel(picture: &Picture, x: u32, y: u32) -> [u8; 4] {
        view(&picture.image).unwrap().get_pixel(x, y).0
    }

    #[test]
    fn keeps_colors_of_translucent_pixels() {
        let png = encode(solid(4, 4, [200, 100, 50, 128]), ImageFormat::Png);
        let picture = decode_bytes("alpha.png", &png, SCREEN_EDGE).unwrap();
        // BGRA，沒有預乘也沒有多除 alpha。
        assert_eq!(pixel(&picture, 1, 1), [50, 100, 200, 128]);
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#c86432" fill-opacity="0.5"/></svg>"##;
        let picture = decode_bytes("alpha.svg", svg, SCREEN_EDGE).unwrap();
        let [b, g, r, a] = pixel(&picture, 5, 5);
        for (value, expected) in [(b, 50i32), (g, 100), (r, 200), (a, 128)] {
            assert!((i32::from(value) - expected).abs() <= 2, "{b} {g} {r} {a}");
        }
    }

    #[test]
    fn small_svg_is_drawn_large_enough_to_zoom() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="12"/>"#;
        let picture = decode_bytes("icon.svg", svg, SCREEN_EDGE).unwrap();
        assert_eq!(
            (picture.size, picture.pixel_edge()),
            ((24, 12), SCREEN_EDGE)
        );
        assert!(!picture.is_reduced());
    }

    #[test]
    fn large_pictures_are_reduced_but_remember_their_size() {
        let jpeg = encode(
            DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                600,
                300,
                image::Rgb([10, 20, 30]),
            )),
            ImageFormat::Jpeg,
        );
        let picture = decode_bytes("big.jpg", &jpeg, 100).unwrap();
        assert_eq!((picture.size, picture.pixel_edge()), ((600, 300), 100));
        assert!(picture.is_reduced());
        let turned = picture.rotated(1);
        assert_eq!(turned.size, (300, 600));
        assert_eq!(view(&turned.image).unwrap().dimensions(), (50, 100));
    }

    #[test]
    fn rotates_clockwise() {
        let mut image = RgbaImage::from_pixel(3, 2, Rgba([0, 0, 0, 255]));
        image.put_pixel(0, 0, Rgba([255, 255, 255, 255]));
        let png = encode(DynamicImage::ImageRgba8(image), ImageFormat::Png);
        let picture = decode_bytes("turn.png", &png, SCREEN_EDGE).unwrap();
        // 左上角：轉一次到右上，兩次到右下，三次到左下。
        assert_eq!(pixel(&picture.rotated(1), 1, 0)[0], 255);
        assert_eq!(pixel(&picture.rotated(2), 2, 1)[0], 255);
        assert_eq!(pixel(&picture.rotated(3), 0, 2)[0], 255);
    }

    #[test]
    fn applies_exif_orientation() {
        // 方向 6：顯示時要順時針轉 90 度。
        let plain = encode(
            DynamicImage::ImageRgb8(image::RgbImage::from_pixel(64, 32, image::Rgb([9, 9, 9]))),
            ImageFormat::Jpeg,
        );
        let exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend(((exif.len() + 2) as u16).to_be_bytes());
        jpeg.extend(exif);
        jpeg.extend(&plain[2..]);
        assert_eq!(
            decode_bytes("o6.jpg", &jpeg, SCREEN_EDGE).unwrap().size,
            (32, 64)
        );
        assert_eq!(decode_bytes("o6s.jpg", &jpeg, 16).unwrap().size, (32, 64));
        assert_eq!(
            decode_bytes("o1.jpg", &plain, SCREEN_EDGE).unwrap().size,
            (64, 32)
        );
    }

    #[test]
    fn wrong_extension_still_opens() {
        let png = encode(solid(12, 8, [1, 2, 3, 255]), ImageFormat::Png);
        let picture = decode_bytes("really-png.jpg", &png, SCREEN_EDGE).unwrap();
        assert_eq!((picture.size, picture.format.as_str()), ((12, 8), "PNG"));
        let tga = encode(solid(16, 12, [1, 2, 3, 255]), ImageFormat::Tga);
        assert_eq!(
            decode_bytes("a.tga", &tga, SCREEN_EDGE).unwrap().size,
            (16, 12)
        );
    }

    #[test]
    fn opens_icons_holding_opaque_png() {
        let png = encode(
            DynamicImage::ImageRgb8(image::RgbImage::from_pixel(32, 32, image::Rgb([4, 5, 6]))),
            ImageFormat::Png,
        );
        let mut ico = vec![0, 0, 1, 0, 1, 0, 32, 32, 0, 0, 1, 0, 24, 0];
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend(22u32.to_le_bytes());
        ico.extend(&png);
        assert_eq!(
            decode_bytes("a.ico", &ico, SCREEN_EDGE).unwrap().size,
            (32, 32)
        );
    }

    #[test]
    fn broken_files_give_a_reason() {
        assert!(
            decode(&temp("missing.png"), 100)
                .err()
                .unwrap()
                .contains("找不到")
        );
        assert!(decode_bytes("bad.png", b"not a picture", 100).is_err());
        assert!(decode_bytes("bad.svg", b"<svg", 100).is_err());
        let png = encode(solid(64, 64, [1, 2, 3, 255]), ImageFormat::Png);
        assert!(decode_bytes("cut.png", &png[..60], 100).is_err());
    }

    #[test]
    fn plays_animations_in_a_loop() {
        let mut gif = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut gif);
            for (color, ms) in [([255, 0, 0, 255], 80), ([0, 0, 255, 255], 0)] {
                let image = RgbaImage::from_pixel(2, 2, Rgba(color));
                let delay = Delay::from_numer_denom_ms(ms, 1);
                encoder
                    .encode_frame(Frame::from_parts(image, 0, 0, delay))
                    .unwrap();
            }
        }
        assert!(decode_bytes("a.gif", &gif, SCREEN_EDGE).unwrap().animated);
        let path = temp("play.gif");
        std::fs::write(&path, &gif).unwrap();
        let frames = play(&path);
        let seen: Vec<_> = (0..5)
            .map(|_| {
                let (image, delay) = frames.recv_blocking().unwrap();
                (image.as_bytes(0).unwrap()[2], delay.as_millis())
            })
            .collect();
        let _ = std::fs::remove_file(&path);
        assert_eq!(seen, [(255, 80), (0, 100), (255, 80), (0, 100), (255, 80)]);
        // 靜態圖不是動圖。
        let png = encode(solid(4, 4, [1, 2, 3, 255]), ImageFormat::Png);
        assert!(
            !decode_bytes("still.png", &png, SCREEN_EDGE)
                .unwrap()
                .animated
        );
    }
}
