//! 找出資料夾裡的圖片，照人的習慣排序（`img2` 在 `img10` 前面）。
//!
//! 改自 ViewRS 的 `src/scanner.rs`（MIT，見 THIRD_PARTY_NOTICES.md）。

use std::cmp::Ordering;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// 看得懂的副檔名（小寫）。
pub const EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "jfif", "png", "gif", "webp", "bmp", "tif", "tiff", "ico", "svg", "svgz", "tga",
    "qoi", "ppm", "pgm", "pbm", "pnm",
];

pub fn is_supported(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

/// 列出 `target` 所在資料夾（或 `target` 本身是資料夾）的圖片，回傳清單與 `target` 的位置。
/// `target` 是檔案時一定會在清單裡，就算副檔名不認得（例如沒有副檔名的圖片）。
pub fn scan(target: &Path) -> io::Result<(Vec<PathBuf>, usize)> {
    let is_dir = target.is_dir();
    let dir = match target.parent() {
        _ if is_dir => target,
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .flatten()
        .filter(|entry| is_supported(Path::new(&entry.file_name())))
        .filter(|entry| match entry.file_type() {
            Ok(kind) if kind.is_symlink() => entry.path().is_file(),
            Ok(kind) => kind.is_file(),
            Err(_) => false,
        })
        .map(|entry| entry.path())
        .collect();
    files.sort_by(|a, b| natural_cmp(&name_of(a), &name_of(b)));
    if is_dir {
        return Ok((files, 0));
    }
    let name = name_of(target);
    let found = files
        .iter()
        .position(|p| p.file_name() == target.file_name())
        // Windows 的檔名不分大小寫。
        .or_else(|| {
            files
                .iter()
                .position(|p| cfg!(windows) && name_of(p).eq_ignore_ascii_case(&name))
        });
    let index = found.unwrap_or_else(|| {
        let at = files.partition_point(|p| natural_cmp(&name_of(p), &name) == Ordering::Less);
        files.insert(at, target.to_path_buf());
        at
    });
    Ok((files, index))
}

pub fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 不分大小寫的自然順序：連續數字當成一個數比較。
pub fn natural_cmp(left: &str, right: &str) -> Ordering {
    let (a, b) = (left.as_bytes(), right.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (x, y) = (digits(&a[i..]), digits(&b[j..]));
            i += x.len();
            j += y.len();
            let (nx, ny) = (trim_zeros(x), trim_zeros(y));
            let order = nx
                .len()
                .cmp(&ny.len())
                .then_with(|| nx.cmp(ny))
                .then_with(|| x.len().cmp(&y.len()));
            if order != Ordering::Equal {
                return order;
            }
            continue;
        }
        let (Some(ca), Some(cb)) = (left[i..].chars().next(), right[j..].chars().next()) else {
            break;
        };
        let order = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
        if order != Ordering::Equal {
            return order;
        }
        i += ca.len_utf8();
        j += cb.len_utf8();
    }
    (a.len() - i).cmp(&(b.len() - j))
}

fn digits(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(bytes.len());
    &bytes[..end]
}

fn trim_zeros(digits: &[u8]) -> &[u8] {
    let start = digits
        .iter()
        .position(|&b| b != b'0')
        .unwrap_or(digits.len());
    &digits[start..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_numbers_as_numbers() {
        let mut names = vec![
            "圖10.png",
            "img10.png",
            "圖2.png",
            "img002.png",
            "img2.png",
            "IMG20.jpg",
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            [
                "img2.png",
                "img002.png",
                "img10.png",
                "IMG20.jpg",
                "圖2.png",
                "圖10.png"
            ]
        );
    }

    #[test]
    fn knows_supported_files() {
        assert!(is_supported(Path::new("photo.JPEG")));
        assert!(is_supported(Path::new("a.b.webp")));
        assert!(!is_supported(Path::new("notes.txt")));
        assert!(!is_supported(Path::new("png")));
    }

    #[test]
    fn finds_the_opened_file_even_without_extension() {
        let dir = std::env::temp_dir().join(format!("winrest-scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("folder.png")).unwrap();
        for name in ["a1.png", "a10.png", "a2.png", "readme.txt", "a3"] {
            fs::write(dir.join(name), b"").unwrap();
        }
        let names = |files: &[PathBuf]| files.iter().map(|p| name_of(p)).collect::<Vec<_>>();
        let (files, index) = scan(&dir.join("a10.png")).unwrap();
        assert_eq!(
            (names(&files), index),
            (vec!["a1.png".into(), "a2.png".into(), "a10.png".into()], 2)
        );
        let (files, index) = scan(&dir.join("a3")).unwrap();
        assert_eq!(
            (files.len(), index, name_of(&files[2])),
            (4, 2, "a3".to_string())
        );
        let (files, index) = scan(&dir).unwrap();
        assert_eq!((files.len(), index), (3, 0));
        let _ = fs::remove_dir_all(&dir);
    }
}
