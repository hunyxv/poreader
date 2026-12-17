//! Application state, native bridge orchestration and user actions.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::models::{format_time, Book, Library};
use crate::player::{self, NativeEvent, PlayerState};
use crate::storage;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use dioxus::prelude::*;

pub const SPEEDS: [f64; 6] = [0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
pub const SLEEP_PRESETS: [u32; 5] = [15, 30, 45, 60, 90];

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Library,
    Favorites,
    Book(String),
    Player,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Modal {
    Rename { book_id: String, text: String },
    Cover { book_id: String },
    Sleep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingCover {
    pub book_id: String,
    pub destination: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiState {
    pub view: View,
    /// Where the full-screen player returns to.
    pub previous: View,
    /// The currently selected bottom tab (library or favorites).
    pub root_tab: View,
    pub toast: Option<Toast>,
    pub importing: bool,
    pub pending_cover: Option<PendingCover>,
    pub modal: Option<Modal>,
    pub chapters_open: bool,
    pub seeking: Option<f64>,
}

impl UiState {
    fn new(toast: Option<Toast>) -> Self {
        Self {
            view: View::Library,
            previous: View::Library,
            root_tab: View::Library,
            toast,
            importing: false,
            pending_cover: None,
            modal: None,
            chapters_open: false,
            seeking: None,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Ctx {
    pub library: Signal<Library>,
    pub state: Signal<PlayerState>,
    pub covers: Signal<HashMap<String, String>>,
    pub ui: Signal<UiState>,
}

#[derive(Clone)]
pub struct Boot {
    pub library: Library,
    pub state: PlayerState,
    pub covers: HashMap<String, String>,
    pub ui: UiState,
}

static BASE_DIR: OnceLock<PathBuf> = OnceLock::new();
static NEXT_TOAST: AtomicU64 = AtomicU64::new(1);

/// The app stylesheet is inlined into the initial HTML so the WebView has the complete
/// layout before Dioxus renders its first DOM node. A `<link>` added by `document::Link`
/// arrives too late on Android and produces a frame of unstyled HTML on cold start.
fn full_index_html() -> String {
    include_str!("../assets/index.html")
        .replace("/*__POREADER_CSS__*/", include_str!("../assets/main.css"))
}

pub fn run() {
    #[cfg(feature = "mobile")]
    {
        let config = dioxus::mobile::Config::new()
            .with_custom_index(full_index_html())
            .with_background_color((8, 10, 13, 255));
        dioxus::LaunchBuilder::new()
            .with_cfg(config)
            .launch(crate::ui::Root);
    }
    #[cfg(all(feature = "desktop", not(feature = "mobile")))]
    {
        let config = dioxus::desktop::Config::new()
            .with_custom_index(full_index_html())
            .with_background_color((8, 10, 13, 255));
        dioxus::LaunchBuilder::new()
            .with_cfg(config)
            .launch(crate::ui::Root);
    }
    #[cfg(not(any(feature = "mobile", feature = "desktop")))]
    {
        dioxus::launch(crate::ui::Root);
    }
}

pub fn base_dir() -> &'static Path {
    BASE_DIR
        .get()
        .map(PathBuf::as_path)
        .unwrap_or_else(|| Path::new("."))
}

fn set_base_dir(dir: PathBuf) {
    let _ = BASE_DIR.set(dir);
}

// ---------------------------------------------------------------------------
// Boot and polling
// ---------------------------------------------------------------------------

pub fn boot() -> Boot {
    let mut startup_error: Option<String> = None;
    let base = match player::data_dir() {
        Ok(dir) => PathBuf::from(dir),
        Err(err) => {
            startup_error = Some(format!("原生播放器初始化失败：{err}"));
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            PathBuf::from(home).join("Library/Application Support/Poreader")
        }
    };
    set_base_dir(base.clone());
    for dir in [
        base.clone(),
        storage::covers_dir(&base),
        base.join("books"),
        storage::imports_dir(&base),
    ] {
        let _ = fs::create_dir_all(dir);
    }
    clean_import_dir(&base);

    let dev = dev_options();
    if dev.clear {
        let _ = fs::remove_file(storage::library_file(&base));
        let _ = fs::remove_dir_all(base.join("books"));
        let _ = fs::remove_dir_all(storage::covers_dir(&base));
        let _ = fs::remove_dir_all(storage::imports_dir(&base));
        for dir in [
            base.join("books"),
            storage::covers_dir(&base),
            storage::imports_dir(&base),
        ] {
            let _ = fs::create_dir_all(dir);
        }
    }

    let mut library = storage::load_library(&base);
    if let Some(cp) = player::checkpoint() {
        if library.apply_checkpoint(&cp) {
            let _ = storage::save_library(&base, &library);
        }
    }

    if let Some(source) = &dev.import {
        match dev_import_folder(&base, source) {
            Ok(book) => {
                let id = book.id.clone();
                library.books.push(book);
                if let Some(book) = library.find_mut(&id) {
                    book.last_played_at = storage::now_ms();
                }
                library.last_played_book = Some(id);
                let _ = storage::save_library(&base, &library);
            }
            Err(err) => {
                startup_error.get_or_insert(format!("开发导入失败：{err}"));
            }
        }
    }

    let mut state = player::poll();
    let _ = std::mem::take(&mut state.events);
    if state.has_queue() {
        // The native engine already has a queue (for example after a live reload).
        sync_library_from_state(&mut library, &state);
    } else if let Some(book) = library.last_played().cloned() {
        let queue = player::queue_for_book(&base, &book);
        if !queue.is_empty() {
            let index = book.last_chapter.min(queue.len() - 1);
            let position = book.last_position.max(0.0);
            if let Err(err) =
                player::load_queue(&queue, index, position, dev.autoplay, book.finished)
            {
                startup_error.get_or_insert(format!("恢复上次播放位置失败：{err}"));
            }
            state = player::poll();
            let _ = std::mem::take(&mut state.events);
        }
    }

    let covers = build_covers(&base, &library);
    let toast = startup_error.map(|message| new_toast(ToastKind::Error, message));
    let mut ui = UiState::new(toast);
    if dev.player {
        ui.view = View::Player;
        ui.previous = View::Library;
    }
    Boot {
        library,
        state,
        covers,
        ui,
    }
}

#[derive(Default)]
struct DevOptions {
    clear: bool,
    autoplay: bool,
    player: bool,
    import: Option<PathBuf>,
}

#[cfg(all(debug_assertions, not(target_os = "android")))]
fn dev_options() -> DevOptions {
    let args: Vec<String> = std::env::args().collect();
    let mut options = DevOptions::default();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--dev-clear" => options.clear = true,
            "--dev-autoplay" => options.autoplay = true,
            "--dev-player" => options.player = true,
            "--dev-import" if index + 1 < args.len() => {
                options.import = Some(PathBuf::from(&args[index + 1]));
                index += 1;
            }
            _ => {}
        }
        index += 1;
    }
    options
}

#[cfg(any(not(debug_assertions), target_os = "android"))]
fn dev_options() -> DevOptions {
    DevOptions::default()
}

/// Debug-only shortcut for automated simulator checks: import a readable folder without the
/// system picker. Copies first because `import_folder` consumes its source.
#[cfg(debug_assertions)]
fn dev_import_folder(base: &Path, source: &Path) -> Result<Book, String> {
    let name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "dev-book".into());
    let wrapper = storage::imports_dir(base).join(format!("dev-{}", storage::new_book_id()));
    let destination = wrapper.join(&name);
    copy_tree(source, &destination).map_err(|e| format!("复制测试文件夹失败：{e}"))?;
    storage::import_folder(base, &destination)
}

#[cfg(debug_assertions)]
fn copy_tree(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn clean_import_dir(base: &Path) {
    let Ok(entries) = fs::read_dir(storage::imports_dir(base)) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        } else {
            let _ = fs::remove_file(&path);
        }
    }
}

pub async fn poll_loop(mut ctx: Ctx) {
    let mut last_book = String::new();
    let mut last_index = usize::MAX;
    let mut last_finished = false;
    let mut last_position = -1.0_f64;
    let mut last_playing = false;
    let mut last_save = Instant::now();

    loop {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut next = player::poll();
        let events = std::mem::take(&mut next.events);
        let prev = ctx.state.read().clone();
        if prev != next {
            ctx.state.set(next.clone());
        }

        if !next.book_id.is_empty() {
            let transition = next.book_id != last_book
                || next.index != last_index
                || next.finished != last_finished;
            let moved = (next.position - last_position).abs() >= 0.9;
            let paused_now = last_playing && !next.is_playing();
            let due = last_save.elapsed() >= Duration::from_secs(2);
            if transition || (moved && due) || paused_now {
                sync_library_from_state(&mut ctx.library.write(), &next);
                if let Err(err) = storage::save_library(base_dir(), &ctx.library.read()) {
                    eprintln!("[poreader] failed to persist progress: {err}");
                }
                last_book = next.book_id.clone();
                last_index = next.index;
                last_finished = next.finished;
                last_position = next.position;
                last_save = Instant::now();
            }
            last_playing = next.is_playing();
        }

        if !events.is_empty() {
            handle_native_events(ctx, events).await;
        }
    }
}

fn sync_library_from_state(library: &mut Library, state: &PlayerState) {
    let Some(book) = library.find_mut(&state.book_id) else {
        return;
    };
    let index = if book.chapters.is_empty() {
        0
    } else {
        state.index.min(book.chapters.len() - 1)
    };
    let position = if state.finished {
        state.duration.max(state.position).max(0.0)
    } else {
        state.position.max(0.0)
    };
    book.last_chapter = index;
    book.last_position = position;
    book.finished = state.finished;
    book.last_played_at = storage::now_ms();
    library.last_played_book = Some(state.book_id.clone());
}

fn build_covers(base: &Path, library: &Library) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for book in &library.books {
        if let Some(url) = cover_data_url(base, book) {
            map.insert(book.id.clone(), url);
        }
    }
    map
}

fn cover_data_url(base: &Path, book: &Book) -> Option<String> {
    let path = storage::cover_path(base, book)?;
    let bytes = fs::read(&path).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("jpg")
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "bmp" => "image/bmp",
        _ => "image/jpeg",
    };
    Some(format!("data:{mime};base64,{}", BASE64.encode(bytes)))
}

fn refresh_covers(ctx: &Ctx) {
    let map = build_covers(base_dir(), &ctx.library.read());
    let mut covers = ctx.covers;
    covers.set(map);
}

// ---------------------------------------------------------------------------
// Native events
// ---------------------------------------------------------------------------

async fn handle_native_events(mut ctx: Ctx, events: Vec<NativeEvent>) {
    for event in events {
        match event.kind.as_str() {
            "folderPicked" => {
                let Some(path) = event.path else {
                    continue;
                };
                let base = base_dir().to_path_buf();
                let cleanup = path.clone();
                let result = tokio::task::spawn_blocking(move || {
                    storage::import_folder(&base, Path::new(&path))
                })
                .await;
                match result {
                    Ok(Ok(book)) => {
                        let count = book.chapters.len();
                        let title = book.title.clone();
                        ctx.library.write().books.push(book);
                        persist_library(&ctx);
                        refresh_covers(&ctx);
                        update_ui(&ctx, |ui| {
                            ui.importing = false;
                        });
                        show_toast(
                            &ctx,
                            ToastKind::Success,
                            format!("已导入《{title}》，共 {count} 集"),
                        );
                    }
                    Ok(Err(err)) => {
                        let _ = fs::remove_dir_all(&cleanup);
                        update_ui(&ctx, |ui| ui.importing = false);
                        show_toast(&ctx, ToastKind::Error, format!("导入失败：{err}"));
                    }
                    Err(err) => {
                        let _ = fs::remove_dir_all(&cleanup);
                        update_ui(&ctx, |ui| ui.importing = false);
                        show_toast(&ctx, ToastKind::Error, format!("导入失败：{err}"));
                    }
                }
            }
            "folderPickCancelled" => {
                update_ui(&ctx, |ui| ui.importing = false);
            }
            "folderPickFailed" => {
                update_ui(&ctx, |ui| ui.importing = false);
                let message = event.message.unwrap_or_else(|| "复制文件夹失败".into());
                show_toast(&ctx, ToastKind::Error, message);
            }
            "coverPicked" => {
                let pending = ctx.ui.read().pending_cover.clone();
                update_ui(&ctx, |ui| ui.pending_cover = None);
                let Some(pending) = pending else {
                    continue;
                };
                let Some(path) = event.path else {
                    continue;
                };
                let Some(file_name) = Path::new(&path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                else {
                    continue;
                };
                if Path::new(&file_name).components().count() != 1 {
                    continue;
                }
                let base = base_dir();
                let new_cover = file_name;
                let old_cover = {
                    let mut library = ctx.library.write();
                    let Some(book) = library.find_mut(&pending.book_id) else {
                        continue;
                    };
                    let old = book.cover.replace(new_cover.clone());
                    old
                };
                if let Some(old) = old_cover {
                    if old != new_cover {
                        let _ = fs::remove_file(storage::covers_dir(base).join(old));
                    }
                }
                persist_library(&ctx);
                refresh_covers(&ctx);
                push_queue_metadata(&ctx, &pending.book_id);
                show_toast(&ctx, ToastKind::Success, "封面已更新");
            }
            "coverPickCancelled" => {
                update_ui(&ctx, |ui| ui.pending_cover = None);
            }
            "coverPickFailed" => {
                update_ui(&ctx, |ui| ui.pending_cover = None);
                let message = event.message.unwrap_or_else(|| "封面更新失败".into());
                show_toast(&ctx, ToastKind::Error, message);
            }
            "sleepTimerFired" => {
                let message = event
                    .message
                    .unwrap_or_else(|| "睡眠定时已到，已停止播放".into());
                show_toast(&ctx, ToastKind::Info, message);
            }
            "bookFinished" => {
                let message = event.message.unwrap_or_else(|| "本书已听完".into());
                show_toast(&ctx, ToastKind::Success, message);
            }
            "routeLost" => {
                let message = event
                    .message
                    .unwrap_or_else(|| "音频输出已断开，已暂停播放".into());
                show_toast(&ctx, ToastKind::Info, message);
            }
            "interruptionBegan" => {
                let message = event
                    .message
                    .unwrap_or_else(|| "音频被中断，已暂停播放".into());
                show_toast(&ctx, ToastKind::Info, message);
            }
            "error" => {
                let message = event.message.unwrap_or_else(|| "播放器发生错误".into());
                show_toast(&ctx, ToastKind::Error, message);
            }
            other => {
                eprintln!("[poreader] unknown native event: {other}");
            }
        }
    }
}

// ---------------------------------------------------------------------------
// UI helpers
// ---------------------------------------------------------------------------

pub fn update_ui(ctx: &Ctx, f: impl FnOnce(&mut UiState)) {
    let mut ui_signal = ctx.ui;
    let mut ui = ui_signal.read().clone();
    f(&mut ui);
    ui_signal.set(ui);
}

fn new_toast(kind: ToastKind, message: impl Into<String>) -> Toast {
    Toast {
        id: NEXT_TOAST.fetch_add(1, Ordering::Relaxed),
        kind,
        message: message.into(),
    }
}

pub fn show_toast(ctx: &Ctx, kind: ToastKind, message: impl Into<String>) {
    let toast = new_toast(kind, message);
    let id = toast.id;
    update_ui(ctx, |ui| ui.toast = Some(toast));
    let mut ui_signal = ctx.ui;
    // Toasts are often shown from modals that unmount immediately; a component-scoped `spawn`
    // would be cancelled on unmount and leave the toast stuck on screen.
    dioxus::core::spawn_forever(async move {
        tokio::time::sleep(Duration::from_millis(2900)).await;
        let current = ui_signal.read().toast.as_ref().map(|t| t.id);
        if current == Some(id) {
            let mut ui = ui_signal.read().clone();
            if ui.toast.as_ref().map(|t| t.id) == Some(id) {
                ui.toast = None;
                ui_signal.set(ui);
            }
        }
    });
}

pub fn persist_library(ctx: &Ctx) -> bool {
    match storage::save_library(base_dir(), &ctx.library.read()) {
        Ok(()) => true,
        Err(err) => {
            eprintln!("[poreader] {err}");
            show_toast(ctx, ToastKind::Error, "保存书架失败，请稍后重试");
            false
        }
    }
}

fn run_player_command(ctx: &Ctx, result: Result<(), String>, error_prefix: &str) -> bool {
    match result {
        Ok(()) => true,
        Err(err) => {
            show_toast(ctx, ToastKind::Error, format!("{error_prefix}：{err}"));
            false
        }
    }
}

// ---------------------------------------------------------------------------
// Navigation and playback actions
// ---------------------------------------------------------------------------

pub fn switch_tab(ctx: &Ctx, tab: View) {
    update_ui(ctx, |ui| {
        ui.root_tab = tab.clone();
        ui.previous = tab.clone();
        ui.view = tab;
        ui.modal = None;
        ui.chapters_open = false;
        ui.seeking = None;
    });
}

pub fn open_book(ctx: &Ctx, book_id: String) {
    update_ui(ctx, |ui| {
        ui.view = View::Book(book_id);
        ui.modal = None;
        ui.chapters_open = false;
        ui.seeking = None;
    });
}

pub fn go_back_from_book(ctx: &Ctx) {
    update_ui(ctx, |ui| {
        ui.view = ui.root_tab.clone();
        ui.modal = None;
        ui.chapters_open = false;
        ui.seeking = None;
    });
}

pub fn open_player(ctx: &Ctx) {
    update_ui(ctx, |ui| {
        if ui.view != View::Player {
            ui.previous = ui.view.clone();
            ui.view = View::Player;
        }
        ui.modal = None;
        ui.chapters_open = false;
    });
}

pub fn close_player(ctx: &Ctx) {
    update_ui(ctx, |ui| {
        let previous = ui.previous.clone();
        ui.view = if previous == View::Player {
            ui.root_tab.clone()
        } else {
            previous
        };
        ui.modal = None;
        ui.chapters_open = false;
        ui.seeking = None;
    });
}

pub fn start_import(ctx: &Ctx) {
    if ctx.ui.read().importing {
        return;
    }
    update_ui(ctx, |ui| {
        ui.importing = true;
        ui.modal = None;
    });
    if let Err(err) = player::pick_folder() {
        update_ui(ctx, |ui| ui.importing = false);
        show_toast(
            ctx,
            ToastKind::Error,
            format!("无法打开文件夹选择器：{err}"),
        );
    }
}

fn chapter_index_for(book: &Book, index: usize) -> usize {
    if book.chapters.is_empty() {
        0
    } else {
        index.min(book.chapters.len() - 1)
    }
}

fn start_position_for(book: &Book) -> (usize, f64) {
    if book.finished {
        (0, 0.0)
    } else {
        (
            chapter_index_for(book, book.last_chapter),
            book.last_position.max(0.0),
        )
    }
}

pub fn resume_last(ctx: &Ctx) {
    let Some(book) = ctx.library.read().last_played().cloned() else {
        show_toast(ctx, ToastKind::Info, "书架还是空的，先导入一本有声书吧");
        return;
    };
    if book.chapters.is_empty() {
        show_toast(ctx, ToastKind::Error, "这本书没有可播放的音频文件");
        return;
    }
    let state = ctx.state.read().clone();
    if state.book_id == book.id && !state.finished {
        if !state.is_playing() {
            run_player_command(ctx, player::play(), "无法继续播放");
        }
        open_player(ctx);
        return;
    }
    if state.book_id == book.id && state.finished {
        play_book_from(ctx, &book.id, 0, 0.0);
        return;
    }
    let (index, position) = start_position_for(&book);
    play_book_from(ctx, &book.id, index, position);
}

pub fn book_primary(ctx: &Ctx, book_id: String) {
    let Some(book) = ctx.library.read().find(&book_id).cloned() else {
        return;
    };
    if book.chapters.is_empty() {
        show_toast(ctx, ToastKind::Error, "这本书没有可播放的音频文件");
        return;
    }
    let state = ctx.state.read().clone();
    if state.book_id == book.id && !state.finished {
        if !state.is_playing() {
            run_player_command(ctx, player::play(), "无法继续播放");
        }
        open_player(ctx);
        return;
    }
    let (index, position) = start_position_for(&book);
    play_book_from(ctx, &book.id, index, position);
}

pub fn play_chapter(ctx: &Ctx, book_id: String, chapter: usize) {
    play_book_from(ctx, &book_id, chapter, 0.0);
}

fn play_book_from(ctx: &Ctx, book_id: &str, index: usize, position: f64) {
    let queue = {
        let library = ctx.library.read();
        let Some(book) = library.find(book_id) else {
            return;
        };
        player::queue_for_book(base_dir(), book)
    };
    if queue.is_empty() {
        show_toast(ctx, ToastKind::Error, "这本书没有可播放的音频文件");
        return;
    }
    let index = index.min(queue.len() - 1);
    let position = position.max(0.0);
    if let Err(err) = player::load_queue(&queue, index, position, true, false) {
        show_toast(ctx, ToastKind::Error, format!("无法开始播放：{err}"));
        return;
    }
    let mut library_signal = ctx.library;
    {
        let mut library = library_signal.write();
        if let Some(book) = library.find_mut(book_id) {
            book.last_chapter = index;
            book.last_position = position;
            book.last_played_at = storage::now_ms();
            book.finished = false;
        }
        library.last_played_book = Some(book_id.to_string());
    }
    let _ = persist_library(ctx);
    update_ui(ctx, |ui| {
        if ui.view != View::Player {
            ui.previous = ui.view.clone();
        }
        ui.view = View::Player;
        ui.modal = None;
        ui.chapters_open = false;
        ui.seeking = None;
    });
}

pub fn toggle_play_pause(ctx: &Ctx) {
    let state = ctx.state.read().clone();
    if !state.has_queue() {
        resume_last(ctx);
        return;
    }
    let result = if state.is_playing() {
        player::pause()
    } else {
        player::play()
    };
    run_player_command(ctx, result, "播放控制失败");
}

pub fn next_chapter(ctx: &Ctx) {
    run_player_command(ctx, player::next(), "切换下一集失败");
}

pub fn prev_chapter(ctx: &Ctx) {
    run_player_command(ctx, player::prev(), "切换上一集失败");
}

pub fn skip_by(ctx: &Ctx, delta: f64) {
    run_player_command(ctx, player::skip(delta), "跳转失败");
}

pub fn cycle_speed(ctx: &Ctx) {
    let current = ctx.state.read().speed;
    let next = SPEEDS
        .iter()
        .copied()
        .find(|s| *s > current + 0.01)
        .unwrap_or(SPEEDS[0]);
    if run_player_command(ctx, player::set_speed(next), "设置倍速失败") {
        // The chip itself shows the new speed on the next poll tick.
    }
}

pub fn set_seeking(ctx: &Ctx, value: Option<f64>) {
    update_ui(ctx, |ui| ui.seeking = value);
}

pub fn commit_seek(ctx: &Ctx, seconds: f64) {
    let _ = player::seek(seconds);
    // Keep the thumb where the user dropped it until the native state catches up.
    update_ui(ctx, |ui| ui.seeking = Some(seconds));
    let mut ui_signal = ctx.ui;
    spawn(async move {
        tokio::time::sleep(Duration::from_millis(650)).await;
        let mut ui = ui_signal.read().clone();
        if let Some(seeking) = ui.seeking {
            if (seeking - seconds).abs() < 0.01 {
                ui.seeking = None;
                ui_signal.set(ui);
            }
        }
    });
}

pub fn toggle_favorite(ctx: &Ctx, book_id: String) {
    let mut library_signal = ctx.library;
    let (title, favorite) = {
        let mut library = library_signal.write();
        let Some(book) = library.find_mut(&book_id) else {
            return;
        };
        book.favorite = !book.favorite;
        (book.title.clone(), book.favorite)
    };
    persist_library(ctx);
    let message = if favorite {
        format!("已收藏《{title}》")
    } else {
        format!("已取消收藏《{title}》")
    };
    show_toast(ctx, ToastKind::Success, message);
}

pub fn toggle_chapters(ctx: &Ctx) {
    update_ui(ctx, |ui| {
        ui.chapters_open = !ui.chapters_open;
        if ui.chapters_open {
            ui.modal = None;
        }
    });
}

pub fn close_chapters(ctx: &Ctx) {
    update_ui(ctx, |ui| ui.chapters_open = false);
}

pub fn close_modal(ctx: &Ctx) {
    update_ui(ctx, |ui| ui.modal = None);
}

pub fn open_rename(ctx: &Ctx, book_id: String) {
    let Some(book) = ctx.library.read().find(&book_id).cloned() else {
        return;
    };
    update_ui(ctx, |ui| {
        ui.modal = Some(Modal::Rename {
            book_id,
            text: book.title,
        });
    });
}

pub fn save_rename(ctx: &Ctx, book_id: &str, text: &str) {
    if !matches!(ctx.ui.read().modal.as_ref(), Some(Modal::Rename { .. })) {
        return;
    }
    let title = text.trim().to_string();
    if title.is_empty() {
        show_toast(ctx, ToastKind::Error, "书名不能为空");
        return;
    }
    if title.chars().count() > 60 {
        show_toast(ctx, ToastKind::Error, "书名不能超过 60 个字符");
        return;
    }
    let mut library_signal = ctx.library;
    let changed = {
        let mut library = library_signal.write();
        match library.find_mut(book_id) {
            Some(book) if book.title != title => {
                book.title = title;
                true
            }
            _ => false,
        }
    };
    if changed {
        persist_library(ctx);
        push_queue_metadata(ctx, book_id);
    }
    update_ui(ctx, |ui| ui.modal = None);
    if changed {
        show_toast(ctx, ToastKind::Success, "书名已修改");
    }
}

pub fn open_cover_modal(ctx: &Ctx, book_id: String) {
    update_ui(ctx, |ui| ui.modal = Some(Modal::Cover { book_id }));
}

pub fn choose_cover(ctx: &Ctx, from_photos: bool) {
    let Some(Modal::Cover { book_id }) = ctx.ui.read().modal.clone() else {
        return;
    };
    let covers = storage::covers_dir(base_dir());
    if let Err(err) = fs::create_dir_all(&covers) {
        show_toast(ctx, ToastKind::Error, format!("创建封面目录失败：{err}"));
        return;
    }
    let destination = covers
        .join(format!("{book_id}.jpg"))
        .to_string_lossy()
        .into_owned();
    update_ui(ctx, |ui| {
        ui.modal = None;
        ui.pending_cover = Some(PendingCover {
            book_id,
            destination: destination.clone(),
        });
    });
    if let Err(err) = player::pick_cover(&destination, from_photos) {
        update_ui(ctx, |ui| ui.pending_cover = None);
        show_toast(ctx, ToastKind::Error, format!("无法打开图片选择器：{err}"));
    }
}

pub fn open_sleep_modal(ctx: &Ctx) {
    update_ui(ctx, |ui| {
        ui.modal = Some(Modal::Sleep);
        ui.chapters_open = false;
    });
}

pub fn set_sleep_minutes(ctx: &Ctx, minutes: u32) {
    if run_player_command(ctx, player::set_sleep_timer(minutes), "设置睡眠定时失败") {
        update_ui(ctx, |ui| ui.modal = None);
        show_toast(
            ctx,
            ToastKind::Info,
            format!("将在 {minutes} 分钟后停止播放"),
        );
    }
}

pub fn set_sleep_chapter(ctx: &Ctx) {
    if run_player_command(ctx, player::set_sleep_chapter_end(), "设置睡眠定时失败") {
        update_ui(ctx, |ui| ui.modal = None);
        show_toast(ctx, ToastKind::Info, "本集播完后将停止播放");
    }
}

pub fn cancel_sleep(ctx: &Ctx) {
    if run_player_command(ctx, player::cancel_sleep(), "关闭睡眠定时失败") {
        update_ui(ctx, |ui| ui.modal = None);
        show_toast(ctx, ToastKind::Info, "已关闭睡眠定时");
    }
}

pub fn dismiss_toast(ctx: &Ctx, id: u64) {
    update_ui(ctx, |ui| {
        if ui.toast.as_ref().map(|t| t.id) == Some(id) {
            ui.toast = None;
        }
    });
}

/// Push renamed titles / new covers to the native queue so lock screen and car displays update
/// immediately, without interrupting playback.
fn push_queue_metadata(ctx: &Ctx, book_id: &str) {
    let (current_book, finished) = {
        let state = ctx.state.read();
        (state.book_id.clone(), state.finished)
    };
    if current_book != book_id {
        return;
    }
    let queue = {
        let library = ctx.library.read();
        library
            .find(book_id)
            .map(|book| player::queue_for_book(base_dir(), book))
            .unwrap_or_default()
    };
    if queue.is_empty() {
        return;
    }
    let _ = finished;
    if let Err(err) = player::update_queue(&queue) {
        eprintln!("[poreader] failed to update native metadata: {err}");
    }
}

// ---------------------------------------------------------------------------
// Small formatting helpers shared by the views
// ---------------------------------------------------------------------------

pub fn chapter_label(book: &Book, index: usize) -> String {
    match book.chapters.get(index) {
        Some(ch) => format!("第{}集 · {}", index + 1, ch.title),
        None => "暂无章节".to_string(),
    }
}

pub fn speed_label(speed: f64) -> String {
    let mut s = format!("{speed:.2}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if !s.contains('.') {
        s.push_str(".0");
    }
    format!("{s}×")
}

pub fn sleep_remaining_label(remaining: f64) -> String {
    format_time(remaining.max(0.0))
}

pub fn tone_class(id: &str) -> &'static str {
    let sum: u32 = id.bytes().map(u32::from).sum();
    match sum % 6 {
        0 => "tone-0",
        1 => "tone-1",
        2 => "tone-2",
        3 => "tone-3",
        4 => "tone-4",
        _ => "tone-5",
    }
}

pub fn first_char(title: &str) -> String {
    title
        .trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "听".to_string())
}

pub fn output_icon(output_type: &str) -> &'static str {
    match output_type {
        "bluetooth" => "bluetooth",
        "airplay" => "airplay",
        "headphones" => "headphones",
        "speaker" => "speaker",
        _ => "speaker",
    }
}

pub fn output_label(output_type: &str) -> &'static str {
    match output_type {
        "bluetooth" => "蓝牙设备",
        "airplay" => "AirPlay",
        "headphones" => "耳机",
        "car" => "车载音频",
        "usb" => "USB 音频",
        "speaker" => "扬声器",
        _ => "音频输出",
    }
}
