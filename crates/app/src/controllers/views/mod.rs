use crate::*;



mod appearance;
mod duplicates;
mod library;
mod lyrics;
mod playback_state;
mod settings_about;

impl App {
    // ---- Toasts (C# 4-second InfoBar notice) -------------------------------

    pub(crate) fn show_notice(&mut self, message: impl Into<String>, severity: NoticeSeverity) {
        let severity_text = match severity {
            NoticeSeverity::Informational => "Informational",
            NoticeSeverity::Warning => "Warning",
            NoticeSeverity::Error => "Error",
            NoticeSeverity::Success => "Success",
        };
        let state = self.ui.global::<State>();
        state.set_notice_message(ss(message));
        state.set_notice_severity(ss(severity_text));
        state.set_notice_visible(true);
        let weak = self.ui.as_weak();
        self.notice_timer
            .start(TimerMode::SingleShot, Duration::from_secs(4), move || {
                if let Some(ui) = weak.upgrade() {
                    ui.global::<State>().set_notice_visible(false);
                }
            });
    }

    // ---- Navigation ---------------------------------------------------------

    /// Restores the JSON `last-view-context` payload written by navigation
    /// (1:1 with `LibraryQueryService.RestoreContext`).
    pub(crate) fn restore_view_context(&mut self) {
        use music_player_core::settings::keys::LAST_VIEW_CONTEXT;

        const VIEWS: &[&str] = &[
            "Home",
            "Search",
            "Songs",
            "Albums",
            "Artists",
            "Genres",
            "Folders",
            "Favorites",
            "Most Played",
            "Recently Played",
            "Recently Added",
            "Playlists",
            "Playlist",
            "Album",
            "Artist",
            "Genre",
            "Folder",
            "With Lyrics",
            "Videos",
            "Queue",
            "Audio",
            "Settings",
            "Duplicates",
            "Listening Stats",
            "Lyrics",
            "Now Playing",
        ];

        let Some(serialized) = self.settings.raw(LAST_VIEW_CONTEXT) else {
            return;
        };
        if serialized.trim().is_empty() || serialized.len() > 8192 {
            return;
        }
        let Ok(payload) = serde_json::from_str::<serde_json::Value>(&serialized) else {
            LocalAppLog::shared().warning(
                "navigation",
                "The saved player view could not be restored; opening Home instead.",
            );
            return;
        };
        let Some(object) = payload.as_object() else {
            return;
        };
        let text = |key: &str| {
            object
                .get(key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let mut view = text("view");
        if view.is_empty() {
            return;
        }
        if !VIEWS.contains(&view.as_str()) {
            LocalAppLog::shared().warning(
                "navigation",
                "The saved player view is unknown; opening Home instead.",
            );
            view = "Home".into();
        }
        let mut search = text("search");
        let group_value = text("groupValue");
        let mut playlist_id = text("playlistId");

        if view == "Playlist"
            && (playlist_id.trim().is_empty()
                || !self
                    .playlists
                    .iter()
                    .any(|playlist| playlist.id == playlist_id))
        {
            view = "Playlists".into();
            playlist_id.clear();
        }
        if view == "Videos" && self.video_extensions().is_empty() {
            view = "Playlists".into();
        }
        if view != "Search" {
            search.clear();
        }

        let group_column = match view.as_str() {
            "Album" => "album",
            "Artist" => "artist",
            "Genre" => "genre",
            "Folder" => "folder",
            _ => "",
        };
        let state = self.ui.global::<State>();
        state.set_view(ss(&view));
        state.set_view_search(ss(&search));
        state.set_view_group_column(ss(group_column));
        state.set_view_group_value(ss(if group_column.is_empty() {
            ""
        } else {
            &group_value
        }));
        state.set_view_playlist_id(ss(&playlist_id));
        let (sort, descending) = if group_column.is_empty() {
            default_sort_for_view(&view)
        } else {
            detail_sort_for_column(group_column)
        };
        state.set_view_sort(ss(sort));
        state.set_view_descending(descending);
        drop(state);

        if view != text("view") {
            self.persist_view_context();
        }
    }

    /// Persists the full navigation context as JSON, matching the C# payload.
    pub(crate) fn persist_view_context(&self) {
        use music_player_core::settings::keys::LAST_VIEW_CONTEXT;

        let state = self.ui.global::<State>();
        let context = NavContext::snapshot(&state);
        drop(state);
        let nullable = |value: &str| {
            if value.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(value.to_string())
            }
        };
        let payload = json!({
            "view": context.view,
            "search": context.search,
            "groupColumn": nullable(&context.group_column),
            "groupValue": nullable(&context.group_value),
            "playlistId": nullable(&context.playlist_id),
        });
        self.settings
            .set_raw(LAST_VIEW_CONTEXT, &payload.to_string());
    }
}

pub(crate) fn fmt_right_time(position_ms: u64, duration_ms: u64, show_remaining: bool) -> String {
    if show_remaining && duration_ms > 0 {
        format!("-{}", fmt_time(duration_ms.saturating_sub(position_ms)))
    } else {
        fmt_time(duration_ms)
    }
}
