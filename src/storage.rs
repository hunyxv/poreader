//! Library persistence and folder import. All functions take an explicit base directory so they
//! are unit-testable without touching the simulator container.

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

use crate::models::{Book, Chapter, Library};

const AUDIO_EXTS: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "wav", "aif", "aiff", "caf", "flac",
];
const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "heic", "bmp"];
const COVER_STEMS: &[&str] = &["cover", "folder", "front", "artwork", "art"];

pub fn library_file(base: &Path) -> PathBuf {
    base.join("library.json")
}

pub fn book_dir(base: &Path, book_id: &str) -> PathBuf {
    base.join("books").join(book_id)
}

pub fn imports_dir(base: &Path) -> PathBuf {
    base.join("Imports")
}

pub fn covers_dir(base: &Path) -> PathBuf {
    base.join("covers")
}

/// Resolve a book's cover file, rejecting anything that is not a plain file name.
pub fn cover_path(base: &Path, book: &Book) -> Option<PathBuf> {
    let name = book.cover.as_deref()?;
    let as_path = Path::new(name);
    if as_path.components().count() != 1 || as_path.file_name().is_none() {
        return None;
    }
    Some(covers_dir(base).join(name))
}

pub fn load_library(base: &Path) -> Library {
    let path = library_file(base);
    let Ok(raw) = fs::read_to_string(&path) else {
        return Library::default();
    };
    match serde_json::from_str::<Library>(&raw) {
        Ok(lib) => lib,
        Err(_) => {
            let backup = base.join("library.corrupt.json");
            let _ = fs::rename(&path, &backup);
            Library::default()
        }
    }
}

pub fn save_library(base: &Path, lib: &Library) -> Result<(), String> {
    fs::create_dir_all(base).map_err(|e| format!("创建数据目录失败：{e}"))?;
    let json = serde_json::to_string_pretty(lib).map_err(|e| format!("序列化书架失败：{e}"))?;
    let tmp = base.join("library.json.tmp");
    let path = library_file(base);
    fs::write(&tmp, json).map_err(|e| format!("写入书架失败：{e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("保存书架失败：{e}"))?;
    Ok(())
}

/// Audio files below `dir`, relative to it, in natural playback order.
pub fn scan_audio_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_audio(dir, dir, &mut out);
    out.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    out
}

fn collect_audio(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            collect_audio(root, &path, out);
        } else if ft.is_file() && is_audio(&path) {
            if let Ok(rel) = path.strip_prefix(root) {
                out.push(rel.to_path_buf());
            }
        }
    }
}

fn is_audio(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    AUDIO_EXTS.contains(&ext.as_str())
}

fn is_image(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    IMAGE_EXTS.contains(&ext.as_str())
}

/// Compare strings treating runs of digits as numbers ("2" sorts before "10").
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let a: Vec<char> = a.to_lowercase().chars().collect();
    let b: Vec<char> = b.to_lowercase().chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (ai, bj) = (i, j);
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let ar: String = a[ai..i].iter().collect();
            let br: String = b[bj..j].iter().collect();
            let at = ar.trim_start_matches('0');
            let bt = br.trim_start_matches('0');
            let ord = at.len().cmp(&bt.len()).then_with(|| at.cmp(bt));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            if a[i] != b[j] {
                return a[i].cmp(&b[j]);
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

pub fn chapter_title(rel: &Path) -> String {
    let stem = rel.file_stem().and_then(|s| s.to_str()).unwrap_or("未命名");
    let spaced = stem.replace('_', " ");
    let title = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return "未命名".to_string();
    }
    strip_track_number(&title).unwrap_or(title)
}

/// "01 第一章", "02 - Chapter Two" -> title without the redundant track number. Strings like
/// "1984" or "1.5 hours" are left alone.
fn strip_track_number(title: &str) -> Option<String> {
    let digits = title.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let rest = &title[digits..];
    let trimmed = rest.trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, '-' | '.' | '、' | '．' | '·' | '—')
    });
    if trimmed.len() == rest.len() || trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some(trimmed.trim().to_string())
}

fn rel_string(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

pub fn now_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn new_book_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("b{:x}{:x}", now_ms(), n)
}

/// Move a folder that the native picker already copied into the app sandbox into the library.
/// `source_dir` is consumed on success.
pub fn import_folder(base: &Path, source_dir: &Path) -> Result<Book, String> {
    if !source_dir.is_dir() {
        return Err("找不到所选文件夹".to_string());
    }
    let files = scan_audio_files(source_dir);
    if files.is_empty() {
        return Err("这个文件夹里没有可播放的音频文件".to_string());
    }
    let raw_title = source_dir
        .file_name()
        .map(|n| n.to_string_lossy().trim().to_string())
        .unwrap_or_default();
    let title = if raw_title.is_empty() {
        "未命名有声书".to_string()
    } else {
        raw_title
    };

    let id = new_book_id();
    fs::create_dir_all(base.join("books")).map_err(|e| format!("创建书架目录失败：{e}"))?;
    let dest = book_dir(base, &id);
    fs::rename(source_dir, &dest).map_err(|e| format!("导入文件夹失败：{e}"))?;

    let chapters: Vec<Chapter> = files
        .iter()
        .map(|rel| Chapter {
            title: chapter_title(rel),
            file: rel_string(rel),
        })
        .collect();
    let cover = adopt_cover(base, &id, &dest);
    let now = now_ms();
    Ok(Book {
        id,
        title,
        favorite: false,
        cover,
        chapters,
        last_chapter: 0,
        last_position: 0.0,
        last_played_at: 0,
        added_at: now,
        finished: false,
    })
}

/// Pick a cover image sitting next to the audio files (preferring cover/folder/front names).
fn adopt_cover(base: &Path, id: &str, book_dir: &Path) -> Option<String> {
    let mut images: Vec<PathBuf> = Vec::new();
    let Ok(entries) = fs::read_dir(book_dir) else {
        return None;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && is_image(&path) {
            images.push(path);
        }
    }
    if images.is_empty() {
        return None;
    }
    images.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    let chosen = images
        .iter()
        .find(|p| {
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            COVER_STEMS.contains(&stem.as_str())
        })
        .or_else(|| images.first())?
        .clone();
    let ext = chosen
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("jpg")
        .to_ascii_lowercase();
    fs::create_dir_all(covers_dir(base)).ok()?;
    let name = format!("{id}.{ext}");
    fs::copy(&chosen, covers_dir(base).join(&name)).ok()?;
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn touch(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let mut f = fs::File::create(path).unwrap();
        f.write_all(bytes).unwrap();
    }

    #[test]
    fn test_natural_cmp_numbers() {
        assert_eq!(natural_cmp("2.mp3", "10.mp3"), Ordering::Less);
        assert_eq!(natural_cmp("第2集.mp3", "第10集.mp3"), Ordering::Less);
        assert_eq!(natural_cmp("Chapter 1", "chapter 1"), Ordering::Equal);
        assert_eq!(natural_cmp("a10b", "a2b"), Ordering::Greater);
    }

    #[test]
    fn test_scan_audio_files_sorted_and_filtered() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in [
            "10.mp3",
            "2.mp3",
            "chapter 10.m4a",
            "chapter 1.m4a",
            "notes.txt",
            "._2.mp3",
        ] {
            touch(&root.join(name), b"x");
        }
        touch(&root.join("sub").join("3.flac"), b"x");
        touch(&root.join(".hidden").join("4.mp3"), b"x");
        let files: Vec<String> = scan_audio_files(root)
            .iter()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        assert_eq!(
            files,
            vec![
                "2.mp3",
                "10.mp3",
                "chapter 1.m4a",
                "chapter 10.m4a",
                "sub/3.flac",
            ]
        );
    }

    #[test]
    fn test_chapter_title() {
        assert_eq!(chapter_title(Path::new("01_序章.mp3")), "序章");
        assert_eq!(chapter_title(Path::new("sub/第二集.m4a")), "第二集");
        assert_eq!(chapter_title(Path::new("  .mp3")), "未命名");
        assert_eq!(
            chapter_title(Path::new("12 - Chapter One.mp3")),
            "Chapter One"
        );
        assert_eq!(chapter_title(Path::new("1984.mp3")), "1984");
        assert_eq!(chapter_title(Path::new("1.5 hours.mp3")), "1.5 hours");
    }

    #[test]
    fn test_import_folder_moves_files_and_adopts_cover() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("base");
        let src = tmp.path().join("三体 有声书");
        touch(&src.join("10.mp3"), b"ten");
        touch(&src.join("2.mp3"), b"two");
        touch(&src.join("cover.png"), b"png");
        touch(&src.join("readme.txt"), b"ignored");

        let book = import_folder(&base, &src).unwrap();
        assert_eq!(book.title, "三体 有声书");
        assert!(!src.exists());
        let moved = book_dir(&base, &book.id);
        assert!(moved.join("2.mp3").exists());
        assert!(moved.join("readme.txt").exists());
        assert_eq!(book.chapters.len(), 2);
        assert_eq!(book.chapters[0].file, "2.mp3");
        assert_eq!(book.chapters[1].file, "10.mp3");
        assert_eq!(book.chapters[0].title, "2");
        assert_eq!(
            book.cover.as_deref(),
            Some(format!("{}.png", book.id).as_str())
        );
        let cover = cover_path(&base, &book).unwrap();
        assert!(cover.exists());
        assert!(cover.ends_with(format!("{}.png", book.id)));
        assert!(book.added_at > 0);
    }

    #[test]
    fn test_import_folder_without_audio_fails_without_moving() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("base");
        let src = tmp.path().join("空文件夹");
        touch(&src.join("cover.jpg"), b"jpg");
        let err = import_folder(&base, &src).unwrap_err();
        assert!(err.contains("音频"));
        assert!(src.exists());
        assert!(!base.join("books").exists());
    }

    #[test]
    fn test_save_and_load_library_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let lib = Library {
            books: vec![Book {
                id: "b1".into(),
                title: "夜晚的潜水艇".into(),
                favorite: true,
                cover: Some("b1.jpg".into()),
                chapters: vec![Chapter {
                    title: "第一章".into(),
                    file: "01.mp3".into(),
                }],
                last_chapter: 0,
                last_position: 12.5,
                last_played_at: 123,
                added_at: 100,
                finished: false,
            }],
            last_played_book: Some("b1".into()),
            ..Default::default()
        };
        save_library(base, &lib).unwrap();
        assert!(library_file(base).exists());
        assert!(!base.join("library.json.tmp").exists());
        assert_eq!(load_library(base), lib);
    }

    #[test]
    fn test_load_library_quarantines_corrupt_json() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        fs::create_dir_all(base).unwrap();
        fs::write(library_file(base), "{not json").unwrap();
        let lib = load_library(base);
        assert!(lib.books.is_empty());
        assert!(base.join("library.corrupt.json").exists());
        assert!(!library_file(base).exists());
    }

    #[test]
    fn test_cover_path_rejects_traversal() {
        let mut book = Book {
            cover: Some("../secret.jpg".into()),
            ..Default::default()
        };
        assert!(cover_path(Path::new("/tmp/base"), &book).is_none());
        book.cover = Some("nested/cover.jpg".into());
        assert!(cover_path(Path::new("/tmp/base"), &book).is_none());
        book.cover = Some("ok.jpg".into());
        assert_eq!(
            cover_path(Path::new("/tmp/base"), &book),
            Some(PathBuf::from("/tmp/base/covers/ok.jpg"))
        );
    }

    #[test]
    fn test_new_book_id_unique() {
        assert_ne!(new_book_id(), new_book_id());
    }
}
