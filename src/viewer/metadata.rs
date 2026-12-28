//! 圖片資訊：檔案大小、拍攝參數、GPS 座標。
//!
//! 改自 ViewRS 的 `src/metadata.rs`（MIT，見 THIRD_PARTY_NOTICES.md）。沒有搬 AI 繪圖參數解析
//! 與開地圖網頁。

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use exif::{Exif, In, Reader, Tag, Value};

/// 資訊面板的一列：名稱、內容。
pub type Row = (&'static str, String);

/// 讀檔案大小與 EXIF（在背景執行緒呼叫）。沒有的欄位就不列。
pub fn read(path: &Path) -> Vec<Row> {
    let mut rows = Vec::new();
    if let Ok(meta) = path.metadata() {
        rows.push(("檔案大小", format_size(meta.len())));
    }
    let Some(exif) = File::open(path).ok().and_then(|file| {
        Reader::new()
            .read_from_container(&mut BufReader::new(file))
            .ok()
    }) else {
        return rows;
    };
    let fields: [(&'static str, Option<String>); 8] = [
        (
            "拍攝時間",
            // EXIF 的日期寫成「2026:10:18 17:32:05」。
            text(&exif, Tag::DateTimeOriginal).map(|v| v.replacen(':', "-", 2)),
        ),
        ("相機", camera(&exif)),
        ("鏡頭", text(&exif, Tag::LensModel)),
        ("光圈", text(&exif, Tag::FNumber).map(|v| format!("f/{v}"))),
        (
            "快門",
            text(&exif, Tag::ExposureTime).map(|v| format!("{v} 秒")),
        ),
        ("ISO", text(&exif, Tag::PhotographicSensitivity)),
        (
            "焦距",
            text(&exif, Tag::FocalLength).map(|v| format!("{v} mm")),
        ),
        ("軟體", text(&exif, Tag::Software)),
    ];
    rows.extend(
        fields
            .into_iter()
            .filter_map(|(name, value)| Some((name, value?))),
    );
    if let Some(position) = gps(&exif) {
        rows.push(("GPS 位置", position));
    }
    rows
}

/// 廠牌＋型號；型號本身就寫了廠牌（例如「Canon EOS R6」）時不重複。
fn camera(exif: &Exif) -> Option<String> {
    let model = text(exif, Tag::Model);
    let make = text(exif, Tag::Make);
    match (make, model) {
        (Some(make), Some(model)) => {
            let brand = make
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_lowercase();
            if model.to_lowercase().contains(&brand) {
                Some(model)
            } else {
                Some(format!("{make} {model}"))
            }
        }
        (make, model) => model.or(make),
    }
}

fn text(exif: &Exif, tag: Tag) -> Option<String> {
    let field = exif.get_field(tag, In::PRIMARY)?;
    let value = match &field.value {
        // 有些相機用空白或 NUL 補滿固定長度，`display_value` 會印成跳脫字元。
        Value::Ascii(parts) => parts
            .iter()
            .map(|part| {
                String::from_utf8_lossy(part)
                    .trim_matches(['\0', ' '])
                    .to_string()
            })
            .find(|part| !part.is_empty())?,
        _ => field.display_value().to_string(),
    };
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn gps(exif: &Exif) -> Option<String> {
    let lat = degrees(exif, Tag::GPSLatitude)?;
    let lon = degrees(exif, Tag::GPSLongitude)?;
    if lat > 90.0 || lon > 180.0 {
        return None;
    }
    let south = text(exif, Tag::GPSLatitudeRef).is_some_and(|r| r.starts_with(['S', 's']));
    let west = text(exif, Tag::GPSLongitudeRef).is_some_and(|r| r.starts_with(['W', 'w']));
    Some(format!(
        "{} {lat:.5}°, {} {lon:.5}°",
        if south { "南緯" } else { "北緯" },
        if west { "西經" } else { "東經" },
    ))
}

/// 度、分、秒換成小數的度。
fn degrees(exif: &Exif, tag: Tag) -> Option<f64> {
    let Value::Rational(parts) = &exif.get_field(tag, In::PRIMARY)?.value else {
        return None;
    };
    let [d, m, s] = parts.get(..3)? else {
        return None;
    };
    let value = d.to_f64() + m.to_f64() / 60.0 + s.to_f64() / 3600.0;
    value.is_finite().then_some(value)
}

pub fn format_size(bytes: u64) -> String {
    let size = bytes as f64;
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KB", size / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.2} MB", size / 1_048_576.0),
        _ => format!("{:.2} GB", size / 1_073_741_824.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use exif::{Field, Rational, experimental::Writer};
    use std::io::Cursor;

    fn jpeg_with(fields: &[Field]) -> Vec<u8> {
        let mut writer = Writer::new();
        fields.iter().for_each(|field| writer.push_field(field));
        let mut tiff = Cursor::new(Vec::new());
        writer.write(&mut tiff, false).unwrap();
        let tiff = tiff.into_inner();
        // SOI、APP1（Exif）、EOI：讀 EXIF 只看到這裡。
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend(((tiff.len() + 8) as u16).to_be_bytes());
        jpeg.extend(b"Exif\0\0");
        jpeg.extend(tiff);
        jpeg.extend([0xff, 0xd9]);
        jpeg
    }

    #[test]
    fn reads_camera_and_position() {
        let ascii = |tag, value: &str| Field {
            tag,
            ifd_num: In::PRIMARY,
            value: Value::Ascii(vec![value.as_bytes().to_vec()]),
        };
        let rational = |tag, values: &[(u32, u32)]| Field {
            tag,
            ifd_num: In::PRIMARY,
            value: Value::Rational(
                values
                    .iter()
                    .map(|&(num, denom)| Rational { num, denom })
                    .collect(),
            ),
        };
        let jpeg = jpeg_with(&[
            ascii(Tag::Make, "Canon"),
            ascii(Tag::Model, "Canon EOS R6  "),
            rational(Tag::FNumber, &[(28, 10)]),
            rational(Tag::ExposureTime, &[(1, 250)]),
            ascii(Tag::DateTimeOriginal, "2026:10:18 17:32:05"),
            ascii(Tag::GPSLatitudeRef, "N"),
            rational(Tag::GPSLatitude, &[(25, 1), (2, 1), (0, 1)]),
            ascii(Tag::GPSLongitudeRef, "E"),
            rational(Tag::GPSLongitude, &[(121, 1), (33, 1), (54, 1)]),
        ]);
        let path = std::env::temp_dir().join(format!("winrest-exif-{}.jpg", std::process::id()));
        std::fs::write(&path, jpeg).unwrap();
        let rows = read(&path);
        let _ = std::fs::remove_file(&path);
        let get = |name| {
            rows.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("相機"), Some("Canon EOS R6"));
        assert_eq!(get("光圈"), Some("f/2.8"));
        assert_eq!(get("快門"), Some("1/250 秒"));
        assert_eq!(get("GPS 位置"), Some("北緯 25.03333°, 東經 121.56500°"));
        assert_eq!(get("拍攝時間"), Some("2026-10-18 17:32:05"));
        assert_eq!(get("鏡頭"), None);
    }

    #[test]
    fn formats_file_sizes() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(5 * 1_048_576), "5.00 MB");
    }
}
