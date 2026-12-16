//! Core data model. Everything here is platform independent so it can be unit tested on the host.

use serde::{Deserialize, Serialize};

pub const LIBRARY_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Library {
    pub version: u32,
    pub books: Vec<Book>,
    pub last_played_book: Option<String>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            version: LIBRARY_VERSION,
            books: Vec::new(),
            last_played_book: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Book {
    pub id: String,
    pub title: String,
    pub favorite: bool,
    /// File name inside `<base>/covers`, never a path.
    pub cover: Option<String>,
    pub chapters: Vec<Chapter>,
    pub last_chapter: usize,
    pub last_position: f64,
    /// Milliseconds since the Unix epoch. Zero means "never played".
    pub last_played_at: u64,
    pub added_at: u64,
    pub finished: bool,
}

impl Default for Book {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            favorite: false,
            cover: None,
            chapters: Vec::new(),
            last_chapter: 0,
            last_position: 0.0,
            last_played_at: 0,
            added_at: 0,
            finished: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Chapter {
    pub title: String,
    /// Path relative to the book directory, using `/` separators.
    pub file: String,
}

/// Playback checkpoint written by the native player, so progress survives when the WebView
/// (and its polling loop) is suspended in the background.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Checkpoint {
    pub book_id: String,
    pub index: usize,
    pub position: f64,
    pub finished: bool,
    /// Milliseconds since the Unix epoch.
    pub updated_at: f64,
}

impl Library {
    pub fn find(&self, id: &str) -> Option<&Book> {
        self.books.iter().find(|b| b.id == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut Book> {
        self.books.iter_mut().find(|b| b.id == id)
    }

    /// The book shown in the "continue listening" card.
    pub fn last_played(&self) -> Option<&Book> {
        self.last_played_book
            .as_deref()
            .and_then(|id| self.find(id))
            .or_else(|| {
                self.books
                    .iter()
                    .filter(|b| b.last_played_at > 0)
                    .max_by_key(|b| b.last_played_at)
            })
    }

    /// Books ordered by recent listening, then by import time.
    pub fn sorted_books(&self) -> Vec<&Book> {
        let mut books: Vec<&Book> = self.books.iter().collect();
        books.sort_by(|a, b| {
            b.last_played_at
                .cmp(&a.last_played_at)
                .then_with(|| b.added_at.cmp(&a.added_at))
        });
        books
    }

    /// Merge a native checkpoint. Returns true when the library changed.
    pub fn apply_checkpoint(&mut self, cp: &Checkpoint) -> bool {
        if cp.book_id.is_empty() {
            return false;
        }
        let Some(book) = self.find_mut(&cp.book_id) else {
            return false;
        };
        let index = if book.chapters.is_empty() {
            0
        } else {
            cp.index.min(book.chapters.len() - 1)
        };
        let stamp = cp.updated_at.max(0.0) as u64;
        let changed = book.last_chapter != index
            || (book.last_position - cp.position.max(0.0)).abs() > 0.0001
            || book.finished != cp.finished
            || book.last_played_at < stamp;
        book.last_chapter = index;
        book.last_position = cp.position.max(0.0);
        book.finished = cp.finished;
        book.last_played_at = book.last_played_at.max(stamp);
        self.last_played_book = Some(cp.book_id.clone());
        changed
    }
}

/// `65.2 -> "1:05"`, `3661 -> "1:01:01"`. Invalid values render as `0:00`.
pub fn format_time(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "0:00".to_string();
    }
    let total = seconds.floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_book(id: &str) -> Book {
        Book {
            id: id.to_string(),
            title: "测试书".to_string(),
            chapters: vec![
                Chapter {
                    title: "一".into(),
                    file: "1.mp3".into(),
                },
                Chapter {
                    title: "二".into(),
                    file: "2.mp3".into(),
                },
                Chapter {
                    title: "三".into(),
                    file: "3.mp3".into(),
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn test_format_time() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(-4.0), "0:00");
        assert_eq!(format_time(f64::NAN), "0:00");
        assert_eq!(format_time(65.9), "1:05");
        assert_eq!(format_time(3661.0), "1:01:01");
    }

    #[test]
    fn test_apply_checkpoint_updates_and_clamps_index() {
        let mut lib = Library {
            books: vec![sample_book("a"), sample_book("b")],
            ..Default::default()
        };
        let changed = lib.apply_checkpoint(&Checkpoint {
            book_id: "b".into(),
            index: 99,
            position: 12.5,
            finished: true,
            updated_at: 1_700_000_000_000.0,
        });
        assert!(changed);
        let book = lib.find("b").unwrap();
        assert_eq!(book.last_chapter, 2);
        assert_eq!(book.last_position, 12.5);
        assert!(book.finished);
        assert_eq!(lib.last_played_book.as_deref(), Some("b"));
        assert_eq!(lib.last_played().unwrap().id, "b");
        // Applying the exact same checkpoint again is a no-op.
        assert!(!lib.apply_checkpoint(&Checkpoint {
            book_id: "b".into(),
            index: 99,
            position: 12.5,
            finished: true,
            updated_at: 1_700_000_000_000.0,
        }));
    }

    #[test]
    fn test_apply_checkpoint_unknown_book_is_ignored() {
        let mut lib = Library {
            books: vec![sample_book("a")],
            ..Default::default()
        };
        assert!(!lib.apply_checkpoint(&Checkpoint {
            book_id: "missing".into(),
            index: 0,
            position: 10.0,
            finished: false,
            updated_at: 1.0,
        }));
        assert!(lib.last_played_book.is_none());
    }

    #[test]
    fn test_last_played_falls_back_to_most_recent() {
        let mut a = sample_book("a");
        let mut b = sample_book("b");
        a.last_played_at = 100;
        b.last_played_at = 200;
        let lib = Library {
            books: vec![a, b],
            last_played_book: None,
            ..Default::default()
        };
        assert_eq!(lib.last_played().unwrap().id, "b");
    }

    #[test]
    fn test_checkpoint_parses_fractional_timestamp_from_native() {
        let cp: Checkpoint = serde_json::from_str(
            r#"{"bookId":"b1","index":2,"position":8.25,"finished":false,"updatedAt":1765760000123.5}"#,
        )
        .unwrap();
        assert_eq!(cp.book_id, "b1");
        assert_eq!(cp.index, 2);
        assert!((cp.updated_at - 1_765_760_000_123.5).abs() < 0.01);
    }
}
