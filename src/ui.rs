//! All Dioxus views for Poreader.

use dioxus::prelude::*;

use crate::app::{self, Ctx, Modal, Toast, ToastKind, View};
use crate::models::{format_time, Book};
use crate::player::PlayerState;

const MAIN_CSS: Asset = asset!("/assets/main.css");

#[component]
pub fn Root() -> Element {
    let app::Boot {
        library: initial_library,
        state: initial_state,
        covers: initial_covers,
        ui: initial_ui,
    } = use_hook(app::boot);
    let library = use_signal(|| initial_library);
    let state = use_signal(|| initial_state);
    let covers = use_signal(|| initial_covers);
    let ui = use_signal(|| initial_ui);
    let ctx = use_context_provider(|| Ctx {
        library,
        state,
        covers,
        ui,
    });
    use_future(move || app::poll_loop(ctx));

    let snapshot = ui.read().clone();
    let view = snapshot.view.clone();
    let view_key = view_key(&view);
    let is_player = view == View::Player;
    let show_dock = !is_player;

    let main_view = match view {
        View::Library => rsx! { LibraryView { favorites_only: false } },
        View::Favorites => rsx! { LibraryView { favorites_only: true } },
        View::Book(book_id) => rsx! { BookView { book_id } },
        View::Player => rsx! { PlayerView {} },
    };

    rsx! {
        document::Link { rel: "stylesheet", href: MAIN_CSS }
        div { class: "app-shell",
            div { class: "viewport", key: "{view_key}", {main_view} }
            if show_dock {
                div { class: "dock",
                    MiniPlayer {}
                    BottomNav {}
                }
            }
            if let Some(modal) = snapshot.modal.clone() {
                ModalLayer { modal }
            }
            if snapshot.chapters_open {
                ChaptersSheet {}
            }
            if snapshot.importing {
                ImportOverlay {}
            }
            if let Some(toast) = snapshot.toast.clone() {
                ToastView { toast }
            }
        }
    }
}

fn view_key(view: &View) -> String {
    match view {
        View::Library => "library".into(),
        View::Favorites => "favorites".into(),
        View::Book(id) => format!("book-{id}"),
        View::Player => "player".into(),
    }
}

// ---------------------------------------------------------------------------
// Shared components
// ---------------------------------------------------------------------------

#[component]
fn Icon(name: &'static str, size: u32) -> Element {
    let content = match name {
        "play" => rsx! {
            path { d: "M8 5.2v13.6a.8.8 0 0 0 1.2.7l11-6.8a.8.8 0 0 0 0-1.4l-11-6.8A.8.8 0 0 0 8 5.2z", fill: "currentColor", stroke: "none" }
        },
        "pause" => rsx! {
            path { d: "M7 5h3.2v14H7zM13.8 5H17v14h-3.2z", fill: "currentColor", stroke: "none" }
        },
        "back" => rsx! {
            path { d: "M15 5l-7 7 7 7" }
        },
        "down" => rsx! {
            path { d: "M6 9l6 6 6-6" }
        },
        "plus" => rsx! {
            path { d: "M12 5v14M5 12h14" }
        },
        "heart" => rsx! {
            path { d: "M12 20s-7-4.35-7-10a4 4 0 0 1 7-2.65A4 4 0 0 1 19 10c0 5.65-7 10-7 10z" }
        },
        "heart_fill" => rsx! {
            path { d: "M12 20s-7-4.35-7-10a4 4 0 0 1 7-2.65A4 4 0 0 1 19 10c0 5.65-7 10-7 10z", fill: "currentColor" }
        },
        "edit" => rsx! {
            path { d: "M4 20h4l10.5-10.5a2.12 2.12 0 0 0-3-3L5 17v3zM13.5 7.5l3 3" }
        },
        "image" => rsx! {
            rect { x: "3", y: "4", width: "18", height: "16", rx: "3" }
            circle { cx: "8.5", cy: "9.5", r: "1.5" }
            path { d: "M4 17l5-5 4 4 3-3 4 4" }
        },
        "clock" => rsx! {
            circle { cx: "12", cy: "12", r: "8.5" }
            path { d: "M12 7.5V12l3 2" }
        },
        "list" => rsx! {
            path { d: "M8 6h12M8 12h12M8 18h12M4 6h.01M4 12h.01M4 18h.01" }
        },
        "x" => rsx! {
            path { d: "M6 6l12 12M18 6L6 18" }
        },
        "prev" => rsx! {
            path { d: "M6 5v14M18 6l-8 6 8 6V6z" }
        },
        "next" => rsx! {
            path { d: "M18 5v14M6 6l8 6-8 6V6z" }
        },
        "rewind15" => rsx! {
            path { d: "M5 12a7 7 0 1 0 2.05-4.95" }
            path { d: "M5 4v4h4" }
            text { x: "12", y: "15.2", text_anchor: "middle", font_size: "7", font_weight: "700", fill: "currentColor", stroke: "none", "15" }
        },
        "forward15" => rsx! {
            path { d: "M19 12a7 7 0 1 1-2.05-4.95" }
            path { d: "M19 4v4h-4" }
            text { x: "12", y: "15.2", text_anchor: "middle", font_size: "7", font_weight: "700", fill: "currentColor", stroke: "none", "15" }
        },
        "bluetooth" => rsx! {
            path { d: "M7 7l10 10-5 4V3l5 4L7 17" }
        },
        "headphones" => rsx! {
            path { d: "M4 14v-2a8 8 0 0 1 16 0v2" }
            path { d: "M4 14h3v5H6a2 2 0 0 1-2-2v-3zM20 14h-3v5h1a2 2 0 0 0 2-2v-3z" }
        },
        "speaker" => rsx! {
            path { d: "M4 10v4h3l4 4V6L7 10H4zM16 9a4 4 0 0 1 0 6M18.5 6.5a8 8 0 0 1 0 11" }
        },
        "airplay" => rsx! {
            path { d: "M5 17H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1h16a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1h-1" }
            path { d: "M12 15l5 6H7l5-6z" }
        },
        "check" => rsx! {
            path { d: "M5 12.5l4.5 4.5L19 7.5" }
        },
        "alert" => rsx! {
            circle { cx: "12", cy: "12", r: "8.5" }
            path { d: "M12 8v5M12 16h.01" }
        },
        "bolt" => rsx! {
            path { d: "M13 2L4.5 13.5H11L10 22l8.5-11.5H12L13 2z" }
        },
        _ => rsx! {},
    };
    rsx! {
        svg {
            class: "icon",
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.8",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            {content}
        }
    }
}

#[component]
fn BookCover(book: Book, class: &'static str) -> Element {
    let ctx = use_context::<Ctx>();
    let url = ctx.covers.read().get(&book.id).cloned();
    let tone = app::tone_class(&book.id);
    let initial = app::first_char(&book.title);
    let cls = format!("cover {tone} {class}");
    let inner = match url {
        Some(url) => rsx! {
            img { src: "{url}", alt: "《{book.title}》封面" }
        },
        None => rsx! {
            div { class: "cover-fallback",
                span { class: "cover-orb orb-one" }
                span { class: "cover-orb orb-two" }
                span { class: "cover-initial", "{initial}" }
                span { class: "cover-brand", "POREADER" }
            }
        },
    };
    rsx! {
        div { class: "{cls}", {inner} }
    }
}

// ---------------------------------------------------------------------------
// Library / favorites
// ---------------------------------------------------------------------------

#[component]
fn LibraryView(favorites_only: bool) -> Element {
    let ctx = use_context::<Ctx>();
    let library = ctx.library.read().clone();
    let state = ctx.state.read().clone();
    let ui = ctx.ui.read().clone();

    let mut books: Vec<Book> = library.sorted_books().into_iter().cloned().collect();
    if favorites_only {
        books.retain(|book| book.favorite);
    }

    let title = if favorites_only { "收藏" } else { "书架" };
    let subtitle = if favorites_only {
        "喜欢的故事，都在这里"
    } else {
        "把故事装进口袋，随时接着听"
    };
    let list_title = if favorites_only {
        "我的收藏"
    } else {
        "我的书架"
    };
    let count_label = format!("{} 本", books.len());
    let continue_book = if favorites_only {
        None
    } else {
        library.last_played().cloned()
    };
    let import_class = if ui.importing {
        "import-btn is-busy"
    } else {
        "import-btn"
    };

    let has_continue = continue_book.is_some();
    let hero = match continue_book.clone() {
        Some(book) => continue_card(ctx, book, &state),
        None if !favorites_only && books.is_empty() => empty_library(ctx),
        None => rsx! {},
    };

    let empty_books = books.is_empty();
    let body = if !empty_books {
        book_grid(ctx, books, &state)
    } else if favorites_only {
        empty_favorites()
    } else {
        rsx! {}
    };

    let show_shelf = if favorites_only {
        true
    } else {
        !empty_books || has_continue
    };

    rsx! {
        div { class: "page library-page",
            header { class: "page-header",
                div { class: "page-heading",
                    p { class: "eyebrow", "POREADER" }
                    h1 { "{title}" }
                    p { class: "page-subtitle", "{subtitle}" }
                }
                button {
                    class: "{import_class}",
                    disabled: ui.importing,
                    aria_label: "导入有声书文件夹",
                    onclick: move |_| app::start_import(&ctx),
                    Icon { name: "plus", size: 18 }
                    span { "导入" }
                }
            }
            {hero}
            if show_shelf {
                section { class: "shelf-section",
                    div { class: "section-head",
                        h2 { "{list_title}" }
                        span { class: "section-count", "{count_label}" }
                    }
                    {body}
                }
            }
            p { class: "format-hint", "支持 mp3 / m4a / m4b / aac / wav / flac 等格式 · 每个文件夹即一本书" }
        }
    }
}

fn empty_library(ctx: Ctx) -> Element {
    rsx! {
        section { class: "empty-hero",
            div { class: "empty-art",
                div { class: "empty-cover back-cover" }
                div { class: "empty-cover mid-cover" }
                div { class: "empty-cover front-cover",
                    Icon { name: "headphones", size: 44 }
                }
            }
            h2 { "让好故事，陪你走一段路" }
            p { class: "empty-desc", "把有声书文件夹导入书架，自动按集排序，记住每一次停下的位置。" }
            button { class: "empty-cta", onclick: move |_| app::start_import(&ctx),
                Icon { name: "plus", size: 18 }
                span { "导入有声书文件夹" }
            }
        }
    }
}

fn empty_favorites() -> Element {
    rsx! {
        div { class: "empty-simple",
            div { class: "empty-icon",
                Icon { name: "heart", size: 30 }
            }
            h3 { "还没有收藏的书籍" }
            p { "打开一本书的详情页，点亮那颗心，它就会出现在这里。" }
        }
    }
}

fn continue_card(ctx: Ctx, book: Book, state: &PlayerState) -> Element {
    let active = state.book_id == book.id && state.has_queue();
    let finished = if active {
        state.finished
    } else {
        book.finished
    };
    let chapter_count = book.chapters.len();
    let index = if chapter_count == 0 {
        0
    } else if active {
        state.index.min(chapter_count - 1)
    } else {
        book.last_chapter.min(chapter_count - 1)
    };
    let position = if active && !finished {
        state.position
    } else if finished {
        1.0
    } else {
        book.last_position
    };
    let duration = if active && !finished {
        state.duration
    } else {
        0.0
    };
    let pct = if finished {
        100.0
    } else if duration > 0.0 {
        (position / duration * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let pct_style = format!("width: {pct:.1}%");
    let kicker = if finished {
        "已听完"
    } else if active && state.is_playing() {
        "正在播放"
    } else {
        "继续收听"
    };
    let status = if finished {
        "已听完 · 点击重新播放".to_string()
    } else if active {
        let chapter = app::chapter_label(&book, index);
        format!(
            "第{}集 · {} · {}",
            index + 1,
            format_time(position),
            chapter
        )
    } else {
        format!("上次听到 · {}", app::chapter_label(&book, index))
    };
    let title = book.title.clone();

    rsx! {
        section { class: "continue-section",
            div { class: "section-kicker",
                span { class: "pulse-dot" }
                "{kicker}"
            }
            button { class: "continue-card", onclick: move |_| app::resume_last(&ctx),
                BookCover { book: book.clone(), class: "cover-continue" }
                div { class: "continue-info",
                    div { class: "continue-title", "{title}" }
                    div { class: "continue-status", "{status}" }
                    div { class: "continue-progress",
                        span { style: "{pct_style}" }
                    }
                }
                span { class: "continue-play",
                    Icon { name: "play", size: 24 }
                }
            }
        }
    }
}

fn book_grid(ctx: Ctx, books: Vec<Book>, state: &PlayerState) -> Element {
    let cards = books.into_iter().map(|book| {
        let open_id = book.id.clone();
        let is_current = state.book_id == book.id;
        let mut meta = format!("{} 集", book.chapters.len());
        if book.finished {
            meta.push_str(" · 已听完");
        } else if book.last_played_at > 0 {
            let idx = if book.chapters.is_empty() {
                0
            } else {
                book.last_chapter.min(book.chapters.len() - 1)
            };
            meta.push_str(&format!(" · 听到第{}集", idx + 1));
        }
        let now_badge = if is_current {
            let cls = if state.is_playing() {
                "now-badge"
            } else {
                "now-badge is-paused"
            };
            rsx! {
                span { class: "{cls}",
                    span { class: "eq eq-mini", i {}, i {}, i {} }
                }
            }
        } else {
            rsx! {}
        };
        let favorite_badge = if book.favorite {
            rsx! {
                span { class: "favorite-badge",
                    Icon { name: "heart_fill", size: 13 }
                }
            }
        } else {
            rsx! {}
        };
        let title = book.title.clone();
        let key = book.id.clone();
        rsx! {
            button {
                key: "{key}",
                class: "book-card",
                onclick: move |_| app::open_book(&ctx, open_id.clone()),
                div { class: "book-cover-wrap",
                    BookCover { book: book.clone(), class: "cover-card" }
                    {favorite_badge}
                    {now_badge}
                }
                div { class: "book-title", "{title}" }
                div { class: "book-meta", "{meta}" }
            }
        }
    });
    rsx! {
        div { class: "book-grid", {cards.into_iter()} }
    }
}

// ---------------------------------------------------------------------------
// Book detail
// ---------------------------------------------------------------------------

#[component]
fn BookView(book_id: String) -> Element {
    let ctx = use_context::<Ctx>();
    let book = ctx.library.read().find(&book_id).cloned();
    let state = ctx.state.read().clone();

    let Some(book) = book else {
        return rsx! {
            div { class: "page",
                header { class: "detail-header",
                    button { class: "icon-button", aria_label: "返回", onclick: move |_| app::go_back_from_book(&ctx),
                        Icon { name: "back", size: 22 }
                    }
                    span { class: "detail-header-title", "书籍详情" }
                    span { class: "header-spacer" }
                }
                div { class: "empty-simple",
                    h3 { "找不到这本书" }
                    p { "它可能已经被移走了。" }
                }
            }
        };
    };

    let active = state.book_id == book.id && state.has_queue();
    let chapter_count = book.chapters.len();
    let active_index = if chapter_count == 0 {
        0
    } else {
        state.index.min(chapter_count - 1)
    };
    let resume_index = if chapter_count == 0 {
        0
    } else {
        book.last_chapter.min(chapter_count - 1)
    };
    let tone = app::tone_class(&book.id);
    let hero_class = format!("book-hero {tone}");
    let meta_line = if book.finished {
        format!("共 {chapter_count} 集 · 已听完")
    } else if book.last_played_at > 0 {
        let index = if active { active_index } else { resume_index };
        let position = if active && !state.finished {
            state.position
        } else {
            book.last_position
        };
        format!(
            "共 {chapter_count} 集 · 上次听到 第{}集 {}",
            index + 1,
            format_time(position)
        )
    } else {
        format!("共 {chapter_count} 集 · 尚未开始")
    };
    let primary_label = if active && !state.finished {
        if state.is_playing() {
            "正在播放"
        } else {
            "继续播放"
        }
    } else if book.finished {
        "重新播放"
    } else if book.last_played_at > 0 {
        "继续播放"
    } else {
        "开始播放"
    };
    let primary_icon = if active && state.is_playing() {
        "headphones"
    } else {
        "play"
    };
    let favorite_label = if book.favorite { "已收藏" } else { "收藏" };
    let favorite_icon = if book.favorite { "heart_fill" } else { "heart" };
    let favorite_class = if book.favorite {
        "ghost-action is-active"
    } else {
        "ghost-action"
    };
    let handle_primary = book.id.clone();
    let favorite_id = book.id.clone();
    let rename_id = book.id.clone();
    let cover_id = book.id.clone();
    let title = book.title.clone();
    let chapters = chapter_list(ctx, &book, &state);

    rsx! {
        div { class: "page book-page",
            header { class: "detail-header",
                button { class: "icon-button", aria_label: "返回", onclick: move |_| app::go_back_from_book(&ctx),
                    Icon { name: "back", size: 22 }
                }
                span { class: "detail-header-title", "书籍详情" }
                span { class: "header-spacer" }
            }
            section { class: "{hero_class}",
                div { class: "book-hero-cover",
                    BookCover { book: book.clone(), class: "cover-detail" }
                }
                div { class: "book-hero-info",
                    p { class: "eyebrow", "有声书" }
                    h1 { class: "book-hero-title", "{title}" }
                    p { class: "book-hero-meta", "{meta_line}" }
                }
            }
            button { class: "primary-action", disabled: chapter_count == 0, onclick: move |_| app::book_primary(&ctx, handle_primary.clone()),
                span { class: "primary-icon",
                    Icon { name: primary_icon, size: 24 }
                }
                span { "{primary_label}" }
            }
            div { class: "ghost-actions",
                button { class: "{favorite_class}", onclick: move |_| app::toggle_favorite(&ctx, favorite_id.clone()),
                    Icon { name: favorite_icon, size: 20 }
                    span { "{favorite_label}" }
                }
                button { class: "ghost-action", onclick: move |_| app::open_rename(&ctx, rename_id.clone()),
                    Icon { name: "edit", size: 20 }
                    span { "改书名" }
                }
                button { class: "ghost-action", onclick: move |_| app::open_cover_modal(&ctx, cover_id.clone()),
                    Icon { name: "image", size: 20 }
                    span { "换封面" }
                }
            }
            section { class: "chapters-section",
                div { class: "section-head",
                    h2 { "选集" }
                    span { class: "section-count", "共 {chapter_count} 集" }
                }
                {chapters}
            }
        }
    }
}

fn chapter_list(ctx: Ctx, book: &Book, state: &PlayerState) -> Element {
    if book.chapters.is_empty() {
        return rsx! {
            div { class: "empty-simple",
                h3 { "没有找到音频章节" }
                p { "请重新导入包含音频文件的文件夹。" }
            }
        };
    }
    let active = state.book_id == book.id && state.has_queue();
    let chapters = book.chapters.iter().enumerate().map(|(index, chapter)| {
        let is_current = active && state.index == index;
        let row_class = if is_current {
            "chapter-row is-current"
        } else {
            "chapter-row"
        };
        let number = format!("{:02}", index + 1);
        let title = chapter.title.clone();
        let row_ctx = ctx;
        let click_book = book.id.clone();
        let row_index = index;
        let status_text = if state.finished {
            "已听完"
        } else if state.is_playing() {
            "正在播放"
        } else {
            "已暂停"
        };
        let pct = if is_current {
            if state.finished {
                100.0
            } else if state.duration > 0.0 {
                (state.position / state.duration * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            }
        } else {
            0.0
        };
        let pct_style = format!("width: {pct:.1}%");
        let trail = if is_current {
            if state.is_playing() {
                rsx! {
                    span { class: "eq eq-row", i {}, i {}, i {} }
                }
            } else {
                rsx! {
                    Icon { name: "play", size: 17 }
                }
            }
        } else {
            rsx! {
                Icon { name: "play", size: 17 }
            }
        };
        let position_text = format_time(state.position);
        let duration_text = format_time(state.duration);
        let sub = if is_current {
            rsx! {
                div { class: "chapter-now",
                    span { "{status_text}" }
                    span { " · " }
                    span { "{position_text}" }
                    if state.duration > 0.0 {
                        span { " / {duration_text}" }
                    }
                }
                div { class: "chapter-progress",
                    span { style: "{pct_style}" }
                }
            }
        } else {
            rsx! {}
        };
        rsx! {
            button {
                key: "{index}",
                class: "{row_class}",
                onclick: move |_| app::play_chapter(&row_ctx, click_book.clone(), row_index),
                span { class: "chapter-num", "{number}" }
                div { class: "chapter-main",
                    div { class: "chapter-name", "{title}" }
                    {sub}
                }
                span { class: "chapter-trail", {trail} }
            }
        }
    });
    rsx! {
        div { class: "chapter-list", {chapters.into_iter()} }
    }
}

// ---------------------------------------------------------------------------
// Full-screen player
// ---------------------------------------------------------------------------

#[component]
fn PlayerView() -> Element {
    let ctx = use_context::<Ctx>();
    let state = ctx.state.read().clone();
    let library = ctx.library.read().clone();
    let ui = ctx.ui.read().clone();

    if !state.has_queue() {
        return rsx! {
            div { class: "page player-page",
                header { class: "player-topbar",
                    button { class: "icon-button", aria_label: "返回", onclick: move |_| app::close_player(&ctx),
                        Icon { name: "down", size: 24 }
                    }
                    div { class: "player-topbar-title", "正在播放" }
                    span { class: "header-spacer" }
                }
                div { class: "empty-simple",
                    h3 { "还没有正在播放的内容" }
                    p { "回到书架，挑一本有声书开始收听吧。" }
                }
            }
        };
    }

    let book = library
        .find(&state.book_id)
        .cloned()
        .unwrap_or_else(|| Book {
            id: state.book_id.clone(),
            title: state.book_title.clone(),
            ..Default::default()
        });

    let duration = if state.duration.is_finite() && state.duration > 0.0 {
        state.duration
    } else {
        0.0
    };
    let position = ui.seeking.unwrap_or(state.position).max(0.0);
    let slider_value = if duration > 0.0 {
        position.min(duration)
    } else {
        0.0
    };
    let slider_max = if duration > 0.0 { duration } else { 1.0 };
    let frac = if duration > 0.0 {
        (slider_value / duration * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let slider_value_str = format!("{slider_value:.2}");
    let slider_max_str = format!("{slider_max:.2}");
    let slider_style = format!(
        "background: linear-gradient(90deg, #f4b45f 0%, #f4b45f {frac:.2}%, rgba(255,255,255,0.16) {frac:.2}%, rgba(255,255,255,0.16) 100%);"
    );
    let cur_time = format_time(slider_value);
    let total_time = format_time(duration);
    let tone = app::tone_class(&book.id);
    let art_class = format!("player-art {tone}");
    let title = if state.title.is_empty() {
        app::chapter_label(&book, state.index)
    } else {
        state.title.clone()
    };
    let total_chapters = if state.chapter_count > 0 {
        state.chapter_count
    } else {
        book.chapters.len()
    };
    let chapter_no = state.index + 1;
    let book_line = if state.book_title.is_empty() {
        format!("第 {chapter_no} 集 / 共 {total_chapters} 集")
    } else {
        format!(
            "《{}》 · 第 {} 集 / 共 {} 集",
            state.book_title, chapter_no, total_chapters
        )
    };
    let is_playing = state.is_playing();
    let play_icon = if is_playing { "pause" } else { "play" };
    let play_class = if is_playing {
        "play-btn is-playing"
    } else {
        "play-btn"
    };
    let can_next = total_chapters > 0 && chapter_no < total_chapters;
    let out_label = app::output_label(&state.output_type);
    let out_name = state.output_name.clone();
    let out_icon = app::output_icon(&state.output_type);
    let out_text = if out_name.is_empty() {
        out_label.to_string()
    } else {
        format!("{out_label} · {out_name}")
    };
    let playback_hint = if cfg!(target_os = "android") {
        "锁屏、通知与蓝牙耳机均可控制播放、切集和快进 15 秒"
    } else {
        "锁屏、控制中心与蓝牙耳机均可控制播放、切集和快进 15 秒"
    };
    let sleep_active = state.sleep_mode != "off";
    let sleep_text = match state.sleep_mode.as_str() {
        "minutes" => format!(
            "睡眠定时 · 剩余 {}",
            app::sleep_remaining_label(state.sleep_remaining)
        ),
        "chapterEnd" => "本集播完后停止".to_string(),
        _ => String::new(),
    };
    let sleep_chip_label = match state.sleep_mode.as_str() {
        "minutes" => format!("剩余 {}", app::sleep_remaining_label(state.sleep_remaining)),
        "chapterEnd" => "本集播完停止".to_string(),
        _ => "睡眠定时".to_string(),
    };
    let sleep_chip_class = if sleep_active {
        "tool-chip is-active"
    } else {
        "tool-chip"
    };
    let speed_text = app::speed_label(state.speed);
    let interrupted = state.interrupted;
    let chapters_open = ui.chapters_open;

    rsx! {
        div { class: "page player-page",
            header { class: "player-topbar",
                button { class: "icon-button", aria_label: "收起播放器", onclick: move |_| app::close_player(&ctx),
                    Icon { name: "down", size: 24 }
                }
                div { class: "player-topbar-title",
                    span { "正在播放" }
                    small { "POREADER" }
                }
                button { class: "icon-button", aria_label: "打开选集", onclick: move |_| app::toggle_chapters(&ctx),
                    Icon { name: "list", size: 23 }
                }
            }

            div { class: "{art_class}",
                div { class: "player-glow" }
                BookCover { book: book.clone(), class: "cover-player" }
            }

            section { class: "player-info",
                h1 { class: "player-title", "{title}" }
                p { class: "player-book", "{book_line}" }
            }

            div { class: "player-pills",
                span { class: "info-pill",
                    Icon { name: out_icon, size: 15 }
                    span { "{out_text}" }
                }
                if sleep_active {
                    button { class: "info-pill is-accent", onclick: move |_| app::open_sleep_modal(&ctx),
                        Icon { name: "clock", size: 15 }
                        span { "{sleep_text}" }
                    }
                }
            }
            if interrupted {
                div { class: "interrupt-banner",
                    Icon { name: "alert", size: 16 }
                    span { "音频被系统中断，播放已暂停。点按播放即可继续。" }
                }
            }

            section { class: "player-progress",
                input {
                    class: "slider",
                    r#type: "range",
                    min: "0",
                    max: "{slider_max_str}",
                    step: "0.1",
                    value: "{slider_value_str}",
                    style: "{slider_style}",
                    disabled: duration <= 0.0,
                    aria_label: "播放进度",
                    oninput: move |evt| {
                        if let Ok(value) = evt.value().parse::<f64>() {
                            app::set_seeking(&ctx, Some(value));
                        }
                    },
                    onchange: move |evt| {
                        if let Ok(value) = evt.value().parse::<f64>() {
                            app::commit_seek(&ctx, value);
                        }
                    }
                }
                div { class: "time-row",
                    span { "{cur_time}" }
                    span { "{total_time}" }
                }
            }

            div { class: "transport",
                button { class: "transport-btn", aria_label: "上一集", onclick: move |_| app::prev_chapter(&ctx),
                    Icon { name: "prev", size: 28 }
                }
                button { class: "transport-btn small", aria_label: "后退 15 秒", onclick: move |_| app::skip_by(&ctx, -15.0),
                    Icon { name: "rewind15", size: 30 }
                }
                button { class: "{play_class}", aria_label: "播放或暂停", onclick: move |_| app::toggle_play_pause(&ctx),
                    Icon { name: play_icon, size: 36 }
                }
                button { class: "transport-btn small", aria_label: "前进 15 秒", onclick: move |_| app::skip_by(&ctx, 15.0),
                    Icon { name: "forward15", size: 30 }
                }
                button { class: "transport-btn", aria_label: "下一集", disabled: !can_next, onclick: move |_| app::next_chapter(&ctx),
                    Icon { name: "next", size: 28 }
                }
            }

            div { class: "tools-row",
                button { class: "tool-chip", aria_label: "切换播放速度", onclick: move |_| app::cycle_speed(&ctx),
                    span { class: "speed-glyph", "{speed_text}" }
                    span { "倍速" }
                }
                button { class: "{sleep_chip_class}", aria_label: "睡眠定时", onclick: move |_| app::open_sleep_modal(&ctx),
                    Icon { name: "clock", size: 18 }
                    span { "{sleep_chip_label}" }
                }
                button { class: if chapters_open { "tool-chip is-active" } else { "tool-chip" }, aria_label: "打开选集", onclick: move |_| app::toggle_chapters(&ctx),
                    Icon { name: "list", size: 18 }
                    span { "选集" }
                }
            }

            p { class: "player-hint", "{playback_hint}" }
        }
    }
}

// ---------------------------------------------------------------------------
// Bottom dock
// ---------------------------------------------------------------------------

#[component]
fn MiniPlayer() -> Element {
    let ctx = use_context::<Ctx>();
    let state = ctx.state.read().clone();
    if !state.has_queue() {
        return rsx! {};
    }
    let library = ctx.library.read().clone();
    let book = library
        .find(&state.book_id)
        .cloned()
        .unwrap_or_else(|| Book {
            id: state.book_id.clone(),
            title: state.book_title.clone(),
            ..Default::default()
        });
    let title = if state.title.is_empty() {
        app::chapter_label(&book, state.index)
    } else {
        state.title.clone()
    };
    let book_title = if state.book_title.is_empty() {
        "正在播放".to_string()
    } else {
        state.book_title.clone()
    };
    let pct = if state.finished {
        100.0
    } else if state.duration > 0.0 {
        (state.position / state.duration * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let pct_style = format!("width: {pct:.1}%");
    let play_icon = if state.is_playing() { "pause" } else { "play" };

    rsx! {
        div { class: "mini-player",
            div { class: "mini-progress",
                span { style: "{pct_style}" }
            }
            button { class: "mini-main", aria_label: "打开播放器", onclick: move |_| app::open_player(&ctx),
                BookCover { book: book.clone(), class: "cover-mini" }
                div { class: "mini-text",
                    div { class: "mini-title", "{title}" }
                    div { class: "mini-book", "{book_title}" }
                }
            }
            button { class: "mini-toggle", aria_label: "播放或暂停", onclick: move |_| app::toggle_play_pause(&ctx),
                Icon { name: play_icon, size: 23 }
            }
        }
    }
}

#[component]
fn BottomNav() -> Element {
    let ctx = use_context::<Ctx>();
    let tab = ctx.ui.read().root_tab.clone();
    let library_class = if tab == View::Library {
        "nav-item is-active"
    } else {
        "nav-item"
    };
    let favorites_class = if tab == View::Favorites {
        "nav-item is-active"
    } else {
        "nav-item"
    };
    rsx! {
        nav { class: "bottom-nav",
            button { class: "{library_class}", onclick: move |_| app::switch_tab(&ctx, View::Library),
                Icon { name: "headphones", size: 23 }
                span { "书架" }
            }
            button { class: "{favorites_class}", onclick: move |_| app::switch_tab(&ctx, View::Favorites),
                Icon { name: "heart", size: 23 }
                span { "收藏" }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Overlays: modal sheets, chapters, toast, import spinner
// ---------------------------------------------------------------------------

#[component]
fn ModalLayer(modal: Modal) -> Element {
    let ctx = use_context::<Ctx>();
    // Rename edits are easy to lose with an accidental tap while the keyboard is up, so that
    // modal only closes through Cancel/Save. The other sheets are dismissible from the backdrop.
    let dismissible = !matches!(modal, Modal::Rename { .. });
    let backdrop = if dismissible {
        rsx! {
            button { class: "modal-backdrop", aria_label: "关闭弹窗", onclick: move |_| app::close_modal(&ctx) }
        }
    } else {
        rsx! {
            div { class: "modal-backdrop" }
        }
    };
    let content = match modal {
        Modal::Rename { book_id, text } => rsx! {
            RenameModal { book_id, initial: text }
        },
        Modal::Cover { book_id: _ } => cover_modal(ctx),
        Modal::Sleep => sleep_modal(ctx),
    };
    rsx! {
        div { class: "modal-layer",
            {backdrop}
            div { class: "modal-panel", {content} }
        }
    }
}

#[component]
fn RenameModal(book_id: String, initial: String) -> Element {
    let ctx = use_context::<Ctx>();
    // `value` only drives the save action; the input is deliberately uncontrolled while typing so
    // Chinese/emoji IME composition is not interrupted by a re-render.
    let mut value = use_signal(|| initial.clone());
    let initial_value = initial;
    let save_book_id = book_id;
    rsx! {
        div { class: "modal-handle" }
        h2 { class: "modal-title", "修改书名" }
        p { class: "modal-desc", "换一个更容易记住的名字" }
        input {
            class: "text-input",
            r#type: "text",
            value: "{initial_value}",
            maxlength: "60",
            placeholder: "输入书名",
            oninput: move |evt| value.set(evt.value())
        }
        div { class: "modal-actions",
            button { class: "btn btn-ghost", onclick: move |_| app::close_modal(&ctx), "取消" }
            button {
                class: "btn btn-primary",
                onclick: move |_| app::save_rename(&ctx, &save_book_id, &value.read()),
                "保存"
            }
        }
    }
}

fn cover_modal(ctx: Ctx) -> Element {
    rsx! {
        div { class: "modal-handle" }
        h2 { class: "modal-title", "更换封面" }
        p { class: "modal-desc", "选择一张图片，会自动裁切并压缩为封面" }
        div { class: "cover-options",
            button { class: "cover-option", onclick: move |_| app::choose_cover(&ctx, true),
                span { class: "cover-option-icon",
                    Icon { name: "image", size: 24 }
                }
                span { class: "cover-option-text",
                    strong { "从相册选择" }
                    small { "从照片图库中挑选一张图片" }
                }
                span { class: "cover-option-arrow", Icon { name: "back", size: 16 } }
            }
            button { class: "cover-option", onclick: move |_| app::choose_cover(&ctx, false),
                span { class: "cover-option-icon",
                    Icon { name: "plus", size: 24 }
                }
                span { class: "cover-option-text",
                    strong { "从文件选择" }
                    small { "从“文件”App 中选择图片" }
                }
                span { class: "cover-option-arrow", Icon { name: "back", size: 16 } }
            }
        }
        button { class: "btn btn-ghost btn-block", onclick: move |_| app::close_modal(&ctx), "取消" }
    }
}

fn sleep_modal(ctx: Ctx) -> Element {
    let state = ctx.state.read().clone();
    let active = state.sleep_mode != "off";
    let current_text = match state.sleep_mode.as_str() {
        "minutes" => format!("还剩 {}", app::sleep_remaining_label(state.sleep_remaining)),
        "chapterEnd" => "本集播完后停止".to_string(),
        _ => "未开启".to_string(),
    };
    let chapter_end_active = if state.sleep_mode == "chapterEnd" {
        "sleep-end is-active"
    } else {
        "sleep-end"
    };
    let presets = app::SLEEP_PRESETS.iter().map(|minutes| {
        let minutes = *minutes;
        let preset_ctx = ctx;
        rsx! {
            button { key: "{minutes}", class: "sleep-preset", onclick: move |_| app::set_sleep_minutes(&preset_ctx, minutes),
                span { class: "sleep-preset-num", "{minutes}" }
                span { class: "sleep-preset-unit", "分钟" }
            }
        }
    });
    rsx! {
        div { class: "modal-handle" }
        h2 { class: "modal-title", "睡眠定时" }
        p { class: "modal-desc", "到点自动暂停播放，伴你安心入睡" }
        div { class: if active { "sleep-current is-active" } else { "sleep-current" },
            Icon { name: "clock", size: 20 }
            div {
                span { "当前状态" }
                strong { "{current_text}" }
            }
            // Keep the cancel action right next to the active state so it is always visible
            // above the fold, regardless of sheet height on smaller phones.
            if active {
                button {
                    class: "sleep-clear",
                    onclick: move |_| app::cancel_sleep(&ctx),
                    "关闭定时"
                }
            }
        }
        div { class: "sleep-presets", {presets.into_iter()} }
        button { class: "{chapter_end_active}", onclick: move |_| app::set_sleep_chapter(&ctx),
            span { class: "sleep-end-icon",
                Icon { name: "list", size: 20 }
            }
            span { class: "sleep-end-text",
                strong { "本集播完后停止" }
                small { "播完当前这一集就暂停，适合睡前听一章" }
            }
        }
    }
}

#[component]
fn ChaptersSheet() -> Element {
    let ctx = use_context::<Ctx>();
    let state = ctx.state.read().clone();
    let library = ctx.library.read().clone();
    let book = library.find(&state.book_id).cloned();
    let content = match book {
        Some(book) => {
            let chapter_count = book.chapters.len();
            rsx! {
            div { class: "sheet-head",
                div {
                    p { class: "eyebrow", "PLAYLIST" }
                    h2 { "选集 · 共 {chapter_count} 集" }
                }
                button { class: "icon-button", aria_label: "关闭选集", onclick: move |_| app::close_chapters(&ctx),
                    Icon { name: "x", size: 22 }
                }
            }
            div { class: "sheet-body",
                {chapter_list(ctx, &book, &state)}
            }
            }
        }
        None => rsx! {
            div { class: "sheet-head",
                h2 { "选集" }
                button { class: "icon-button", aria_label: "关闭选集", onclick: move |_| app::close_chapters(&ctx),
                    Icon { name: "x", size: 22 }
                }
            }
            div { class: "sheet-body",
                p { class: "sheet-empty", "没有可以显示的章节" }
            }
        },
    };
    rsx! {
        div { class: "sheet-layer",
            button { class: "modal-backdrop", aria_label: "关闭选集", onclick: move |_| app::close_chapters(&ctx) }
            div { class: "sheet-panel", {content} }
        }
    }
}

#[component]
fn ImportOverlay() -> Element {
    rsx! {
        div { class: "import-overlay",
            div { class: "import-card",
                div { class: "spinner" }
                h3 { "正在导入有声书" }
                p { "正在整理音频文件与封面，请稍候…" }
            }
        }
    }
}

#[component]
fn ToastView(toast: Toast) -> Element {
    let ctx = use_context::<Ctx>();
    let kind_class = match toast.kind {
        ToastKind::Info => "toast is-info",
        ToastKind::Success => "toast is-success",
        ToastKind::Error => "toast is-error",
    };
    let icon = match toast.kind {
        ToastKind::Success => "check",
        ToastKind::Error => "alert",
        ToastKind::Info => "clock",
    };
    let toast_id = toast.id;
    let message = toast.message;
    rsx! {
        button { class: "{kind_class}", onclick: move |_| app::dismiss_toast(&ctx, toast_id),
            span { class: "toast-icon",
                Icon { name: icon, size: 17 }
            }
            span { class: "toast-text", "{message}" }
        }
    }
}
