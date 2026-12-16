use crate::*;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;

/// Expands common search terms into the words users may see in a setting.
/// These are query aliases only: every meaningful query token must still
/// match the row, so broad words do not make unrelated settings appear.
fn setting_search_aliases(token: &str) -> &'static [&'static str] {
    match token {
        "color" | "colour" => &["color", "colour"],
        "highlight" => &["selection", "highlight"],
        "selection" => &["highlight", "selection"],
        "loudness" | "normalize" | "normalise" | "normalization" | "normalisation" | "volume"
        | "leveling" | "level" => &[
            "replaygain",
            "replay gain",
            "volume leveling",
            "loudness normalization",
        ],
        "replaygain" => &["replay gain"],
        "replay" => &["replaygain", "replay gain"],
        "gain" | "gains" => &["replaygain", "replay gain", "equalizer"],
        "seamless" | "silence" | "gapless" | "gap" | "gaps" => &[
            "gapless",
            "gapless playback",
            "seamless",
            "silence between tracks",
        ],
        "autodj" | "auto-dj" | "dj" | "continuous" | "play" | "playback" => &[
            "auto dj",
            "autodj",
            "continuous play",
            "continuous playback",
        ],
        "directory" | "directories" | "folder" | "folders" => &[
            "folder",
            "folders",
            "directory",
            "directories",
            "library root",
        ],
        "scan" | "rescan" | "index" | "indexing" => {
            &["scan", "rescan", "index", "indexing", "library refresh"]
        }
        "cover" | "cover-art" | "album-art" | "artwork" => {
            &["cover", "cover art", "album art", "artwork"]
        }
        "movie" | "movies" => &["video", "videos", "movie", "movies"],
        "lyric" | "lyrics" | "lrc" => &["lyrics", "lyric", "lrc", "word-by-word"],
        "karaoke" | "word-sync" | "word-by-word" | "timed" => {
            &["word-by-word", "word sync", "timed lyrics", "karaoke"]
        }
        "a-b" | "a–b" | "ab" | "loop" | "loops" | "marker" | "markers" => {
            &["a-b", "a–b", "ab", "repeat markers", "loop section"]
        }
        "seekbar" | "seek-bar" | "progress" | "progress-bar" | "wavy" | "wave" | "snake" | "squiggly" => {
            &["seekbar", "seek bar", "progress bar", "wave", "wavy", "android"]
        }
        "mini" | "miniplayer" | "compact" | "floating" => {
            &["mini player", "compact", "floating", "always-on-top"]
        }
        "tray" | "minimize" | "notification" => {
            &["tray", "notification area", "minimize", "background"]
        }
        "immersive" | "fullscreen" | "backdrop" => {
            &["immersive", "backdrop", "blurred", "adaptive"]
        }
        "visualizer" | "visualiser" | "bars" | "spectrum" => &["visualizer", "bars", "animation"],
        "duplicate" | "duplicates" | "dupe" | "dupes" => {
            &["duplicate", "duplicates", "hide duplicates"]
        }
        "startup" | "launch" | "cold-start" => &["startup", "launch", "start on login"],
        "transparent" | "acrylic" | "mica" | "glass" => {
            &["transparent", "transparency", "acrylic", "mica", "glass"]
        }
        "backup" | "restore" | "export" | "import" => {
            &["backup", "restore", "export", "import", "library state"]
        }
        "update" | "updates" | "github" | "release" => {
            &["update", "updates", "github", "release", "version"]
        }
        _ => &[],
    }
}

fn normalize_search_text(text: &str) -> String {
    text.to_lowercase()
        .replace(['–', '—', '-', '_', '/', ':'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Matches a settings query case-insensitively, with punctuation-insensitive
/// normalization and synonym-aware AND tokens.
pub(crate) fn setting_matches_query(haystack: &str, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return false;
    }
    let h_raw = haystack.to_lowercase();
    let h_norm = normalize_search_text(haystack);
    let h_compact = h_norm.replace(' ', "");
    let tokens: Vec<_> = q.split_whitespace().collect();
    let meaningful: Vec<_> = tokens
        .iter()
        .copied()
        .filter(|token| {
            !matches!(
                *token,
                "a" | "all" | "an" | "and" | "by" | "for" | "in" | "of" | "the" | "to"
            )
        })
        .collect();
    let tokens = if meaningful.is_empty() {
        tokens
    } else {
        meaningful
    };
    tokens.into_iter().all(|token| {
        let token_norm = normalize_search_text(token);
        let token_compact = token_norm.replace(' ', "");
        h_raw.contains(token)
            || (!token_norm.is_empty() && h_norm.contains(&token_norm))
            || (token_compact.len() >= 2 && h_compact.contains(&token_compact))
            || setting_search_aliases(token)
                .iter()
                .any(|alias| h_raw.contains(alias) || h_norm.contains(alias))
            || setting_search_aliases(&token_compact)
                .iter()
                .any(|alias| h_raw.contains(alias) || h_norm.contains(alias))
    })
}

pub fn register(ui: &AppWindow, app: Rc<RefCell<App>>) {
    // Navigation.
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_set_view(move |view, search, group, playlist_id| {
                let mut app = a.borrow_mut();
                if view == "Search" && search.is_empty() {
                    app.ui.global::<State>().set_search_filter(ss("all"));
                }
                app.set_view(&view, &search, &group, &playlist_id);
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_go_back(move || a.borrow_mut().go_back());
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_go_forward(move || a.borrow_mut().go_forward());
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_window_resized(move |w, h| {
            let mut app = a.borrow_mut();
            let hwnd = app
                .ui
                .window()
                .window_handle()
                .window_handle()
                .ok()
                .and_then(|handle| match handle.as_raw() {
                    RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
                    _ => None,
                })
                .unwrap_or(0);
            if app.ui.global::<State>().get_mini_player_mode() {
                let _ = app.store.set_setting("mini-window-width", &w.to_string());
                let _ = app.store.set_setting("mini-window-height", &h.to_string());
                native_io::save_mini_window_placement(hwnd, &app.store);
            } else {
                let _ = app.store.set_setting("window-width", &w.to_string());
                let _ = app.store.set_setting("window-height", &h.to_string());
                native_io::save_window_placement(hwnd, &app.store);
            }
            if app.os_attached {
                use slint::winit_030::WinitWindowAccessor;
                app.ui.window().with_winit_window(|win| {
                    app.ui
                        .global::<State>()
                        .set_window_maximized(win.is_maximized());
                });
            }
            app.resize_video_host();
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_begin_search(move || a.borrow_mut().begin_search());
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_search(move |query, filter| {
            let mut app = a.borrow_mut();
            let filter = if matches!(filter.as_str(), "song" | "album" | "artist" | "playlist") {
                filter
            } else {
                "all".into()
            };
            app.ui.global::<State>().set_search_filter(ss(&filter));
            app.set_view("Search", &query, "", "");
            app.save_recent_search(&query);
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_search_page(move |kind, direction| {
                let mut app = a.borrow_mut();
                let state = app.ui.global::<State>();
                let (offset, total, page_size) = match kind.as_str() {
                    "song" => (
                        state.get_search_song_offset(),
                        state.get_search_song_count(),
                        40,
                    ),
                    "album" => (
                        state.get_search_album_offset(),
                        state.get_search_album_count(),
                        24,
                    ),
                    "artist" => (
                        state.get_search_artist_offset(),
                        state.get_search_artist_count(),
                        24,
                    ),
                    "playlist" => (
                        state.get_search_playlist_offset(),
                        state.get_search_playlist_count(),
                        20,
                    ),
                    _ => return,
                };
                let pages = (total.max(0) + page_size - 1) / page_size;
                let current_page = offset.max(0) / page_size;
                let next_page = (current_page + direction).clamp(0, pages.saturating_sub(1));
                let next_offset = next_page * page_size;
                match kind.as_str() {
                    "song" => state.set_search_song_offset(next_offset),
                    "album" => state.set_search_album_offset(next_offset),
                    "artist" => state.set_search_artist_offset(next_offset),
                    "playlist" => state.set_search_playlist_offset(next_offset),
                    _ => {}
                }
                drop(state);
                app.refresh_view();
            });
    }
    {
        ui.global::<Actions>()
            .on_setting_matches(|haystack, query| setting_matches_query(&haystack, &query));
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_search_input(move |query| {
            let mut app = a.borrow_mut();
            app.ui.global::<State>().set_view_search(ss(&query));
            let current = app.ui.global::<State>().get_view().to_string();
            if current == "Settings" {
                app.search_debounce = None;
                return;
            }
            if current != "Search" {
                let state = app.ui.global::<State>();
                state.set_search_filter(ss("all"));
                state.set_view(ss("Search"));
            }
            app.advance_query_generation();
            app.search_debounce = Some((
                Instant::now() + Duration::from_millis(150),
                query.to_string(),
            ));
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_save_recent_search(move |term| {
            a.borrow_mut().save_recent_search(&term);
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_clear_recent_searches(move || a.borrow_mut().clear_recent_searches());
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_remove_recent_search(move |term| a.borrow_mut().remove_recent_search(&term));
    }
}
