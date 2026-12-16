use super::fmt_right_time;
use crate::*;

const LYRICS_CACHE_MAX_ENTRIES: usize = 4096;
const LYRICS_RETRY_MAX_ENTRIES: usize = 16384;


impl App {
    fn cache_lyrics_match(
        &mut self,
        path: &str,
        matched: Option<music_player_core::lyrics::LyricsMatch>,
        already_persisted: bool,
    ) {
        if self.lyrics_cache.len() >= LYRICS_CACHE_MAX_ENTRIES {
            self.lyrics_cache.clear();
        }
        self.lyrics_cache.insert(
            path.to_string(),
            (Instant::now(), matched, already_persisted),
        );
    }

    pub(crate) fn update_persisted_lyrics_status(&mut self, path: &str, has_lyrics: bool) {
        let current_status = self
            .store
            .get_track(path)
            .ok()
            .flatten()
            .map(|track| track.has_lyrics);
        if current_status == Some(has_lyrics) {
            return;
        }
        if let Err(error) = self.store.update_track_lyrics_status(path, has_lyrics) {
            music_player_core::LocalAppLog::shared().warning(
                "lyrics-library",
                &format!("Could not update the lyrics status for {path}: {error}"),
            );
            return;
        }

        for (cached_path, track) in &mut self.track_cache {
            if cached_path.eq_ignore_ascii_case(path) {
                track.has_lyrics = has_lyrics;
            }
        }
        if let Some(track) = self
            .current
            .as_mut()
            .filter(|track| track.path.eq_ignore_ascii_case(path))
        {
            track.has_lyrics = has_lyrics;
        }

        self.invalidate_view_caches();
        self.refresh_playlists();
        if self.ui.global::<State>().get_view() == "With Lyrics" {
            self.refresh_view();
        }
    }

    fn trim_lyrics_retry_schedule(&mut self) {
        if self.lyrics_retry_schedule.len() >= LYRICS_RETRY_MAX_ENTRIES {
            self.lyrics_retry_schedule.clear();
        }
    }


    pub(crate) fn should_embed_lyrics(&self) -> bool {
        self.settings
            .raw(music_player_core::settings::keys::LYRICS_STORAGE_MODE)
            .map(|v| !v.eq_ignore_ascii_case("sidecar"))
            .unwrap_or(true)
    }

    pub(crate) fn save_lyrics_for_path(
        &self,
        path: &str,
        text: &str,
        embed: bool,
    ) -> Result<bool, String> {
        if self.ui.global::<State>().get_clearing_saved_lyrics() {
            return Err("Wait for the current lyrics cleanup to finish.".into());
        }
        let mut fell_back = false;
        if embed {
            let max_bytes = self.settings.tag_backup_max_mb() * 1024 * 1024;
            if let Err(error) = TagEditor::new(tag_backups_dir())
                .with_max_total_bytes(max_bytes)
                .save(
                    path,
                    &TagEdit { lyrics: Some(text.to_string()), ..TagEdit::default() },
                )
            {
                LocalAppLog::shared().warning(
                    "lyrics-storage",
                    &format!("Could not embed lyrics in {path}: {error}. Trying a sidecar."),
                );
                fell_back = true;
            }
        }
        if !embed || fell_back {
            write_sidecar(path, text).map_err(|error| {
                LocalAppLog::shared().warning(
                    "lyrics-storage",
                    &format!("Could not save the lyric sidecar for {path}: {error}"),
                );
                error.to_string()
            })?;
        }
        if let Err(error) = self.store.cache_lyrics(
            path,
            &music_player_core::db::lyrics::CachedLyrics {
                raw: text.to_string(),
                source: "user".into(),
                timed: !music_player_core::lyrics::parse_lyrics(text).lines.is_empty(),
                pinned: true,
            },
        ) {
            LocalAppLog::shared().warning(
                "lyrics-storage",
                &format!("Saved lyrics for {path}, but could not refresh the library cache: {error}"),
            );
        }
        Ok(fell_back)
    }

    pub(crate) fn active_lyrics_provider(&self) -> String {
        self.lyrics_session_provider.clone().unwrap_or_else(|| {
            self.settings
                .raw(music_player_core::settings::keys::LYRICS_PROVIDER)
                .unwrap_or_else(|| "LRCLIB".into())
        })
    }

    pub(crate) fn active_lyrics_style(&self) -> String {
        self.lyrics_session_style.clone().unwrap_or_else(|| {
            self.settings
                .raw(music_player_core::settings::keys::LYRICS_STYLE)
                .unwrap_or_else(|| "Classic".into())
        })
    }

    pub(crate) fn clear_lyrics_session_overrides(&mut self) {
        let provider_changed = self.lyrics_session_provider.take().is_some();
        if provider_changed {
            self.lyrics_provider_generation = self.lyrics_provider_generation.wrapping_add(1);
            self.lyrics_cache.clear();
            self.lyrics_retry_schedule.clear();
            music_player_core::LocalAppLog::shared().info(
                "lyrics-provider",
                "Cleared the session provider override; the configured default is active again.",
            );
        }
        self.lyrics_session_style = None;
        self.lyrics_request_generation = self.lyrics_request_generation.wrapping_add(1);
        self.auto_lyrics_rx = None;
        let state = self.ui.global::<State>();
        state.set_lyrics_session_provider(ss(""));
        state.set_lyrics_session_style(ss(""));
        state.set_lyrics_searching(false);
        if provider_changed {
            self.prefetch_upcoming_tracks();
        }
    }

    pub(crate) fn select_lyrics_session_provider(&mut self, profile: &str) {
        if !music_player_core::lyrics::providers::PROVIDER_OPTIONS
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(profile))
        {
            return;
        }
        if self.lyrics_session_provider.as_deref() != Some(profile) {
            self.lyrics_provider_generation = self.lyrics_provider_generation.wrapping_add(1);
            self.lyrics_cache.clear();
            self.lyrics_retry_schedule.clear();
            music_player_core::LocalAppLog::shared().info(
                "lyrics-provider",
                &format!(
                    "Session provider changed to {profile}; current and upcoming tracks will use it."
                ),
            );
        }
        self.lyrics_session_provider = Some(profile.to_string());
        self.ui
            .global::<State>()
            .set_lyrics_session_provider(ss(profile));
        if let Some(track) = self.current.clone() {
            if !self.is_video_path(&track.path) {
                self.fetch_lyrics_for_provider(&track, profile, true);
            }
        }
        // The existing queue jobs were started with the previous provider. Their
        // generation is now stale, so immediately refill those upcoming entries
        // with the session-selected provider too.
        self.prefetch_upcoming_tracks();
    }

    pub(crate) fn select_lyrics_session_style(&mut self, style: &str) {
        if !matches!(style, "Classic" | "Word by word") {
            return;
        }
        self.lyrics_session_style = Some(style.to_string());
        let state = self.ui.global::<State>();
        state.set_lyrics_session_style(ss(style));
        let needs_word_timing = style == "Word by word"
            && !self
                .lyrics_doc
                .as_ref()
                .is_some_and(|document| document.has_word_timing());
        if needs_word_timing {
            if let Some(track) = self.current.clone() {
                self.load_lyrics(&track);
            }
            self.prefetch_upcoming_tracks();
        } else if self.engine.is_playing() {
            let position = self.engine.position_ms();
            self.update_lyrics_position(position);
        }
    }

    fn schedule_lyrics_retry(&mut self, path: &str, failed: bool) {
        let key = path.to_lowercase();
        let previous_attempts = self
            .lyrics_retry_schedule
            .get(&key)
            .map(|(_, attempts)| *attempts)
            .unwrap_or(0);
        let attempts = previous_attempts.saturating_add(1).min(5);
        let delay = if failed {
            match attempts {
                1 => Duration::from_secs(3),
                2 => Duration::from_secs(10),
                3 => Duration::from_secs(30),
                4 => Duration::from_secs(60),
                _ => Duration::from_secs(120),
            }
        } else {
            match attempts {
                // A miss can also mean the service was unavailable and its
                // provider adapter returned no match. Retry that case soon,
                // then back off to protect provider rate limits.
                1 => Duration::from_secs(10),
                2 => Duration::from_secs(30),
                3 => Duration::from_secs(60),
                4 => Duration::from_secs(180),
                _ => Duration::from_secs(300),
            }
        };
        self.trim_lyrics_retry_schedule();
        self.lyrics_retry_schedule
            .insert(key, (Instant::now() + delay, attempts));
    }

    pub(crate) fn poll_lyrics_retries(&mut self) {
        use music_player_core::settings::keys as k;
        let auto_load = self.settings.bool_or(k::AUTO_LOAD_LYRICS, true);
        let session_provider = self.lyrics_session_provider.is_some();
        if !auto_load && !session_provider {
            self.lyrics_retry_schedule.clear();
            return;
        }

        let now = Instant::now();
        let due: Vec<String> = self
            .lyrics_retry_schedule
            .iter()
            .filter_map(|(path, (deadline, _))| (*deadline <= now).then_some(path.clone()))
            .collect();
        if due.is_empty() {
            return;
        }

        let current_path = self.current.as_ref().map(|track| track.path.clone());
        let upcoming: Vec<String> = self
            .coordinator
            .queue()
            .entries()
            .iter()
            .skip(
                self.coordinator
                    .queue()
                    .current_index()
                    .map_or(0, |index| index.saturating_add(1)),
            )
            .take(5)
            .cloned()
            .collect();
        let mut retry_current = None;
        let mut retry_queue = false;

        for path in due {
            let matches_current = current_path
                .as_deref()
                .is_some_and(|current| current.eq_ignore_ascii_case(&path));
            if matches_current && !self.is_video_path(&path) {
                if self.auto_lyrics_rx.is_none() {
                    let attempts = self
                        .lyrics_retry_schedule
                        .get(&path)
                        .map(|(_, attempts)| *attempts)
                        .unwrap_or(1);
                    self.trim_lyrics_retry_schedule();
                    self.lyrics_retry_schedule.insert(
                        path.to_lowercase(),
                        (now + Duration::from_secs(3600), attempts),
                    );
                    if let Some(current_path) = current_path.as_ref() {
                        self.lyrics_cache.remove(current_path);
                    }
                    retry_current = current_path.clone();
                }
            } else if auto_load || session_provider {
                if let Some(queue_path) = upcoming
                    .iter()
                    .find(|queue_path| queue_path.eq_ignore_ascii_case(&path))
                    .filter(|queue_path| !self.is_video_path(queue_path))
                {
                    let attempts = self
                        .lyrics_retry_schedule
                        .get(&path)
                        .map(|(_, attempts)| *attempts)
                        .unwrap_or(1);
                    self.trim_lyrics_retry_schedule();
                    self.lyrics_retry_schedule.insert(
                        path.to_lowercase(),
                        (now + Duration::from_secs(3600), attempts),
                    );
                    self.lyrics_cache.remove(queue_path);
                    retry_queue = true;
                } else {
                    self.lyrics_retry_schedule.remove(&path.to_lowercase());
                }
            } else {
                self.lyrics_retry_schedule.remove(&path.to_lowercase());
            }
        }

        if let Some(path) = retry_current {
            if let Some(track) = self
                .current
                .as_ref()
                .filter(|track| track.path.eq_ignore_ascii_case(&path))
                .cloned()
            {
                LocalAppLog::shared().info(
                    "lyrics-retry",
                    &format!(
                        "Retrying lyrics lookup for '{}' after its backoff.",
                        track.title
                    ),
                );
                if let Some(profile) = self.lyrics_session_provider.clone() {
                    self.fetch_lyrics_for_provider(&track, &profile, true);
                } else {
                    self.load_lyrics(&track);
                    if self.lyrics_timed {
                        self.lyrics_retry_schedule.remove(&path.to_lowercase());
                    }
                }
            }
        }
        if retry_queue {
            LocalAppLog::shared().info(
                "lyrics-retry",
                "Retrying lyrics preloads for upcoming queue tracks after their backoff.",
            );
            self.prefetch_upcoming_tracks();
        }
    }

    fn fetch_lyrics_for_provider(&mut self, track: &Track, profile: &str, forced: bool) {
        self.lyrics_request_generation = self.lyrics_request_generation.wrapping_add(1);
        let generation = self.lyrics_request_generation;
        let track = track.clone();
        let path = track.path.clone();
        let profile = profile.to_string();
        let prefer_word_timing = self.active_lyrics_style() == "Word by word";
        let (tx, rx) = std::sync::mpsc::channel();
        self.auto_lyrics_rx = Some(rx);
        self.lyrics_in_flight.insert(track.path.to_lowercase());
        self.ui.global::<State>().set_lyrics_searching(true);
        std::thread::spawn(move || {
            let mut client = music_player_core::lyrics::LrclibSearchClient::new();
            let result = music_player_core::lyrics::providers::search_with_timing_preference(
                &mut client,
                &track,
                &profile,
                prefer_word_timing,
            );
            let completed_path = path.clone();
            let _ = tx.send((path, generation, forced, result));
            let _ = slint::invoke_from_event_loop(move || {
                crate::with_app(|app| {
                    app.lyrics_in_flight.remove(&completed_path.to_lowercase());
                    app.poll_lyrics_search();
                });
            });
        });
    }

    fn publish_lyrics_share_lines(&self) {
        let state = self.ui.global::<State>();
        state.set_lyrics_lines(ui_model(self.lyrics_display_lines.clone()).into());
        state.set_lyrics_share_count(
            self.lyrics_display_lines
                .iter()
                .filter(|line| line.selected)
                .count() as i32,
        );
    }

    pub(crate) fn toggle_lyrics_share_mode(&mut self) {
        self.lyrics_share_mode = !self.lyrics_share_mode;
        if !self.lyrics_share_mode {
            for line in &mut self.lyrics_display_lines {
                line.selected = false;
            }
        }
        self.ui
            .global::<State>()
            .set_lyrics_share_mode(self.lyrics_share_mode);
        self.publish_lyrics_share_lines();
    }

    pub(crate) fn toggle_lyrics_share_line(&mut self, index: usize) {
        if !self.lyrics_share_mode {
            return;
        }
        let Some(line) = self.lyrics_display_lines.get_mut(index) else {
            return;
        };
        line.selected = !line.selected;
        self.publish_lyrics_share_lines();
    }

    pub(crate) fn load_lyrics(&mut self, track: &Track) {
        self.lyrics_request_generation = self.lyrics_request_generation.wrapping_add(1);
        self.auto_lyrics_rx = None;
        self.lyrics_target = Some(track.path.clone());
        self.lyric_anchor = None;
        self.lyrics_doc = None;
        self.lyrics_raw = None;
        self.lyrics_timed = false;
        self.lyrics_display_lines.clear();
        self.lyrics_share_mode = false;
        let state = self.ui.global::<State>();
        state.set_lyrics_lines(ui_model(Vec::<LyricLineItem>::new()).into());
        state.set_lyrics_share_mode(false);
        state.set_lyrics_share_count(0);
        drop(state);

        if self.is_video_path(&track.path) {
            let state = self.ui.global::<State>();
            state.set_lyrics_source(ss("Video tracks do not use song lyrics."));
            state.set_lyrics_removed(false);
            state.set_lyrics_timed(false);
            state.set_lyrics_active_line(-1);
            state.set_lyrics_word_bytes(0);
            state.set_lyrics_scroll_paused(false);
            return;
        }

        // Explicit selections take precedence and need no metadata reads.
        let cached = self.store.cached_lyrics(&track.path).ok().flatten();
        let pinned = cached.as_ref().is_some_and(|entry| entry.pinned);
        let lyrics_removed = cached.as_ref().is_some_and(|entry| {
            entry.pinned && entry.source.eq_ignore_ascii_case("user") && entry.raw.trim().is_empty()
        });
        // Match LyricsFiles.cs: check sidecar and embedded; timed beats untimed!
        let sidecar = if pinned {
            None
        } else {
            read_sidecar(&track.path)
        };
        let sidecar_timed = sidecar
            .as_deref()
            .map(|s| !music_player_core::lyrics::parse_lyrics(s).lines.is_empty())
            .unwrap_or(false);
        let sidecar_censored = sidecar.as_deref()
            .is_some_and(music_player_core::lyrics::is_censored_lyrics);
        let embedded = if pinned || (sidecar_timed && !sidecar_censored) {
            None
        } else {
            self.metadata_engine
                .read_metadata(Path::new(&track.path), None)
                .ok()
                .and_then(|t| t.lyrics)
                .filter(|l| !l.trim().is_empty())
        };
        let embedded_timed = embedded
            .as_deref()
            .map(|s| !music_player_core::lyrics::parse_lyrics(s).lines.is_empty())
            .unwrap_or(false);

        let explicit_embedded = embedded.as_deref()
            .filter(|text| !music_player_core::lyrics::is_censored_lyrics(text));
        let (text, source) = if let Some(entry) = cached.as_ref().filter(|entry| entry.pinned) {
            (
                if entry.raw.trim().is_empty() {
                    None
                } else {
                    Some(entry.raw.clone())
                },
                entry.source.as_str(),
            )
        } else if sidecar_censored && explicit_embedded.is_some() {
            (explicit_embedded.map(str::to_owned), "embedded")
        } else if sidecar_timed {
            (sidecar, "sidecar")
        } else if embedded_timed {
            (embedded, "embedded")
        } else if let Some(entry) = cached.as_ref().filter(|entry| entry.timed) {
            (Some(entry.raw.clone()), entry.source.as_str())
        } else if sidecar.is_some() {
            (sidecar, "sidecar")
        } else if embedded.is_some() {
            (embedded, "embedded")
        } else if let Some(entry) = cached.as_ref().filter(|entry| !entry.raw.trim().is_empty()) {
            (Some(entry.raw.clone()), entry.source.as_str())
        } else {
            (None, "none")
        };
        let (text, source) = if !pinned && text.as_deref()
            .is_some_and(music_player_core::lyrics::is_censored_lyrics)
        {
            cached.as_ref().filter(|entry| {
                !entry.raw.trim().is_empty()
                    && !music_player_core::lyrics::is_censored_lyrics(&entry.raw)
            }).map_or((text, source), |entry| (Some(entry.raw.clone()), entry.source.as_str()))
        } else {
            (text, source)
        };
        let mut lines = Vec::new();
        let has_text = text.is_some();
        if let Some(ref text_val) = text {
            self.lyrics_raw = Some(text_val.clone());
            let doc = music_player_core::lyrics::parse_lyrics(text_val);
            self.lyrics_timed = !doc.lines.is_empty();
            for line in &doc.lines {
                lines.push(LyricLineItem {
                    text: ss(&line.text),
                    has_words: !line.words.is_empty(),
                    selected: false,
                    backing: ss(&line.backing),
                    translation: ss(&line.translation),
                    romanization: ss(&line.romanization),
                });
            }
            if !self.lyrics_timed {
                for plain in music_player_core::lyrics::display_plain_lyrics(text_val).lines() {
                    lines.push(LyricLineItem {
                        text: ss(plain),
                        ..Default::default()
                    });
                }
            }
            self.lyrics_doc = Some(doc);
        }
        let has_local_lyrics = !self
            .lyrics_doc
            .as_ref()
            .map(|d| d.lines.is_empty())
            .unwrap_or(true)
            || has_text;
        if track.has_lyrics != has_local_lyrics {
            self.update_persisted_lyrics_status(&track.path, has_local_lyrics);
        }
        let state = self.ui.global::<State>();
        self.lyrics_display_lines = lines.clone();
        state.set_lyrics_lines(ui_model(lines).into());
        state.set_has_lyrics(has_local_lyrics);
        state.set_lyrics_removed(lyrics_removed);
        state.set_lyrics_source(ss(source));
        state.set_lyrics_timed(self.lyrics_timed);
        state.set_lyrics_scroll_paused(false);
        state.set_lyrics_active_line(-1);
        state.set_lyrics_word_bytes(0);
        state.set_lyrics_scroll_nonce(state.get_lyrics_scroll_nonce() + 1);

        // A provider selected from the lyrics menu is a session override. Keep
        // local lyrics visible as a fallback while that provider is queried,
        // then let the selected result replace them when available.
        let prefer_word_timing = self.active_lyrics_style() == "Word by word";
        let has_word_timing = self
            .lyrics_doc
            .as_ref()
            .is_some_and(|document| document.has_word_timing());
        let needs_word_timing_upgrade = prefer_word_timing && self.lyrics_timed && !has_word_timing;

        // Removing lyrics is an explicit per-track choice. A session provider
        // must not silently undo it; the Find lyrics action can still bypass
        // this pin when the user asks to search again.
        if lyrics_removed || state.get_clearing_saved_lyrics() {
            state.set_lyrics_searching(false);
            return;
        }

        if self.lyrics_session_provider.is_some() {
            let now = Instant::now();
            if let Some((cached_at, cached_match, _)) = self.lyrics_cache.get(&track.path).cloned()
            {
                let ttl = if cached_match.as_ref().is_some_and(|matched| matched.timed) {
                    Duration::from_secs(30 * 60)
                } else {
                    Duration::from_secs(5 * 60)
                };
                let cached_has_word_timing = cached_match.as_ref().is_some_and(|matched| {
                    music_player_core::lyrics::providers::has_word_timing(&matched.raw)
                });
                let cached_needs_word_timing = prefer_word_timing
                    && cached_match
                        .as_ref()
                        .is_some_and(|matched| matched.timed && !cached_has_word_timing);
                if now.duration_since(cached_at) < ttl && !cached_needs_word_timing {
                    drop(state);
                    if let Some(matched) = cached_match {
                        self.apply_online_lyrics_match(&matched, &track.path, false);
                    } else {
                        self.ui.global::<State>().set_lyrics_searching(false);
                    }
                    return;
                }
            }
            let key = track.path.to_lowercase();
            if self.lyrics_in_flight.contains(&key) {
                state.set_lyrics_searching(true);
                return;
            }
            drop(state);
            if let Some(profile) = self.lyrics_session_provider.clone() {
                self.fetch_lyrics_for_provider(track, &profile, true);
            }
            return;
        }

        // Keep manual choices pinned. A censored automatic match can still be
        // upgraded even when it already has synchronized timestamps.
        let needs_explicit_upgrade = self.lyrics_raw.as_deref()
            .is_some_and(music_player_core::lyrics::is_censored_lyrics);
        if pinned || (self.lyrics_timed && !needs_word_timing_upgrade && !needs_explicit_upgrade) {
            state.set_lyrics_searching(false);
            return;
        }

        // Check if auto-load is enabled
        use music_player_core::settings::keys as k;
        if !self.settings.bool_or(k::AUTO_LOAD_LYRICS, true) {
            state.set_lyrics_searching(false);
            return;
        }

        // Check in-memory cache
        let now = Instant::now();
        if let Some((cached_at, cached_match, already_persisted)) =
            self.lyrics_cache.get(&track.path).cloned()
        {
            let duration = if cached_match.as_ref().map(|m| m.timed).unwrap_or(false) {
                std::time::Duration::from_secs(30 * 60)
            } else {
                std::time::Duration::from_secs(5 * 60)
            };
            let cached_has_word_timing = cached_match.as_ref().is_some_and(|matched| {
                music_player_core::lyrics::providers::has_word_timing(&matched.raw)
            });
            let cached_needs_word_timing = prefer_word_timing
                && cached_match
                    .as_ref()
                    .is_some_and(|matched| matched.timed && !cached_has_word_timing);
            if now.duration_since(cached_at) < duration && !cached_needs_word_timing {
                if let Some(matched) = cached_match {
                    if !has_local_lyrics || self.can_upgrade_lyrics(&matched) {
                        self.apply_online_lyrics_match(&matched, &track.path, !already_persisted);
                        if !already_persisted {
                            self.lyrics_cache
                                .insert(track.path.clone(), (cached_at, Some(matched), true));
                        }
                        return;
                    }
                    if needs_explicit_upgrade
                        && music_player_core::lyrics::is_censored_lyrics(&matched.raw)
                    {
                        state.set_lyrics_searching(false);
                        return;
                    }
                } else if !has_local_lyrics {
                    state.set_lyrics_searching(false);
                    return;
                }
            }
        }

        let key = track.path.to_lowercase();
        if self.lyrics_in_flight.contains(&key) && self.lyrics_session_provider.is_none() {
            // Prefetch already running for this track; poll_lyrics_search will apply it when done.
            state.set_lyrics_searching(true);
            return;
        }

        // Spawning background fetch for LRCLIB lyrics
        self.lyrics_in_flight.insert(key);
        state.set_lyrics_searching(true);
        let track_path = track.path.clone();
        let track = track.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.auto_lyrics_rx = Some(rx);

        let profile = self.active_lyrics_provider();
        let prefer_word_timing = self.active_lyrics_style() == "Word by word";
        let generation = self.lyrics_request_generation;
        let forced = self.lyrics_session_provider.is_some();
        std::thread::spawn(move || {
            let mut client = music_player_core::lyrics::LrclibSearchClient::new();
            let result = music_player_core::lyrics::providers::search_with_timing_preference(
                &mut client,
                &track,
                &profile,
                prefer_word_timing,
            );
            let completed_path = track_path.clone();
            let _ = tx.send((track_path, generation, forced, result));
            let _ = slint::invoke_from_event_loop(move || {
                crate::with_app(|app| {
                    app.lyrics_in_flight.remove(&completed_path.to_lowercase());
                    app.poll_lyrics_search();
                });
            });
        });
    }

    fn can_upgrade_lyrics(&self, matched: &music_player_core::lyrics::LyricsMatch) -> bool {
        use music_player_core::lyrics::{is_censored_lyrics, providers::has_word_timing};
        let Some(current) = self.lyrics_raw.as_deref() else {
            return true;
        };
        let current_censored = is_censored_lyrics(current);
        let incoming_censored = is_censored_lyrics(&matched.raw);
        if current_censored != incoming_censored {
            return current_censored;
        }
        (matched.timed && !self.lyrics_timed)
            || (self.active_lyrics_style() == "Word by word"
                && has_word_timing(&matched.raw)
                && !has_word_timing(current))
    }

    fn apply_online_lyrics_match(
        &mut self,
        matched: &music_player_core::lyrics::LyricsMatch,
        path: &str,
        persist: bool,
    ) {
        let doc = music_player_core::lyrics::parse_lyrics(&matched.raw);
        let word_timed = doc.lines.iter().any(|line| !line.words.is_empty());
        let timing = if word_timed {
            "word-synced"
        } else if matched.timed {
            "line-synced"
        } else {
            "plain"
        };
        music_player_core::LocalAppLog::shared().info(
            "lyrics-display",
            &format!(
                "Applied {} lyrics for {} ({timing}, {} line(s), persist={persist}).",
                matched.source,
                path,
                doc.lines.len()
            ),
        );
        self.lyrics_raw = Some(matched.raw.clone());
        self.lyrics_timed = matched.timed;
        let mut lines = Vec::new();
        for line in &doc.lines {
            lines.push(LyricLineItem {
                text: ss(&line.text),
                has_words: !line.words.is_empty(),
                selected: false,
                backing: ss(&line.backing),
                translation: ss(&line.translation),
                romanization: ss(&line.romanization),
            });
        }
        if !self.lyrics_timed {
            for plain in music_player_core::lyrics::display_plain_lyrics(&matched.raw).lines() {
                lines.push(LyricLineItem {
                    text: ss(plain),
                    ..Default::default()
                });
            }
        }
        self.lyrics_doc = Some(doc);
        let state = self.ui.global::<State>();
        self.lyrics_display_lines = lines.clone();
        state.set_lyrics_lines(ui_model(lines).into());
        state.set_has_lyrics(true);
        state.set_lyrics_removed(false);
        state.set_lyrics_source(ss(&matched.source));
        state.set_lyrics_timed(matched.timed);
        state.set_lyrics_searching(false);
        state.set_lyrics_scroll_paused(false);
        state.set_lyrics_active_line(-1);
        state.set_lyrics_word_bytes(0);
        state.set_lyrics_scroll_nonce(state.get_lyrics_scroll_nonce() + 1);
        drop(state);

        if persist {
            // Automatic results belong in the durable cache. Writing tags or sidecars
            // here can race with a later manual edit or removal of the same lyrics.
            let entry = music_player_core::db::lyrics::CachedLyrics {
                raw: matched.raw.clone(),
                source: matched.source.clone(),
                timed: matched.timed,
                pinned: false,
            };
            if let Err(error) = self.store.cache_lyrics(path, &entry) {
                music_player_core::LocalAppLog::shared().error(
                    "lyrics-library",
                    &format!("Could not save fetched lyrics for {path} to the library cache."),
                    Some(&error),
                );
                self.show_notice(
                    "Could not save fetched lyrics to the library cache.",
                    NoticeSeverity::Error,
                );
            } else {
                self.update_persisted_lyrics_status(path, true);
            }
        }

        let position_ms = self.engine.position_ms();
        if position_ms > 0 {
            self.update_lyrics_position(position_ms);
        }
    }

    pub(crate) fn update_lyrics_position(&mut self, position_ms: u64) {
        if !self.lyrics_timed {
            return;
        }
        let Some(doc) = &self.lyrics_doc else { return };
        // Interpolate coarse native time samples only while playback advances.
        let position_ms = if self.engine.is_playing() && self.active_lyrics_style() == "Word by word" {
            let now = Instant::now();
            let rate = self.engine.rate();
            let (sample, since, last) = self.lyric_anchor.get_or_insert((position_ms, now, position_ms));
            if *sample != position_ms {
                if position_ms < *sample || position_ms.abs_diff(*last) > 350 {
                    *last = position_ms;
                }
                *sample = position_ms;
                *since = now;
            }
            let elapsed = (since.elapsed().as_secs_f32() * 1000.0 * rate) as u64;
            *last = (*last).max(position_ms.saturating_add(elapsed.min(300)));
            *last
        } else {
            self.lyric_anchor = None;
            position_ms
        };
        let active = doc.active_index(position_ms);
        let state = self.ui.global::<State>();
        let word_bytes = if self.active_lyrics_style() == "Word by word" {
            let adjusted = doc.adjusted_position(position_ms);
            active.and_then(|i| doc.lines.get(i)).map_or(0, |line| {
                let leading = line
                    .words
                    .first()
                    .map_or(0, |word| word.text.len() - word.text.trim_start().len());
                let mut bytes = 0;
                for (index, word) in line.words.iter().enumerate() {
                    if adjusted < word.time_ms { break; }
                    let next = line.words.get(index + 1).map(|w| w.time_ms);
                    let end = word.end_ms.filter(|&end| end > word.time_ms)
                        .or_else(|| next.or(line.end_ms)
                            .or_else(|| active.and_then(|i| doc.lines.get(i + 1)).map(|l| l.time_ms))
                            .map(|end| end.min(word.time_ms.saturating_add(1200))))
                        .unwrap_or(word.time_ms)
                        .min(next.unwrap_or(u64::MAX));
                    if adjusted < end {
                        let body = word.text.trim_start();
                        let count = body.chars().count();
                        let shown = 1 + (u128::from(adjusted - word.time_ms) * count as u128
                            / u128::from(end - word.time_ms)) as usize;
                        bytes += word.text.len() - body.len()
                            + body.char_indices().nth(shown).map_or(body.len(), |(i, _)| i);
                        break;
                    }
                    bytes += word.text.len();
                }
                line.text.floor_char_boundary(bytes.saturating_sub(leading).min(line.text.len())) as i32
            })
        } else {
            0
        };
        let active = active.map_or(-1, |i| i as i32);
        if state.get_lyrics_word_bytes() != word_bytes {
            state.set_lyrics_word_bytes(word_bytes);
        }
        if state.get_lyrics_active_line() != active {
            state.set_lyrics_active_line(active);
        }
    }

    pub(crate) fn apply_seek_preview(&mut self, target_ms: u64, duration_ms: u64) {
        self.seek_preview_ms = Some(target_ms);
        let state = self.ui.global::<State>();
        let show_remaining = state.get_show_remaining_time();
        state.set_progress((target_ms as f32 / duration_ms as f32).clamp(0.0, 1.0));
        state.set_current_time(ss(fmt_time(target_ms)));
        state.set_total_time(ss(fmt_right_time(target_ms, duration_ms, show_remaining)));
    }

    pub(crate) fn poll_lyrics_search(&mut self) {
        if let Some(rx) = &self.lyrics_rx {
            if let Ok(result) = rx.try_recv() {
                self.lyrics_rx = None;
                let state = self.ui.global::<State>();
                state.set_lyrics_searching(false);
                if let Err(error) = &result {
                    music_player_core::LocalAppLog::shared().error(
                        "lyrics-search",
                        &format!(
                            "Manual lyrics lookup via {} failed.",
                            state.get_lyrics_search_provider()
                        ),
                        Some(error),
                    );
                }
                match result {
                    Ok(mut results) => {
                        results.retain(|r| {
                            r.synced_lyrics
                                .as_deref()
                                .map(|s| !s.trim().is_empty())
                                .unwrap_or(false)
                                || r.plain_lyrics
                                    .as_deref()
                                    .map(|s| !s.trim().is_empty())
                                    .unwrap_or(false)
                        });
                        results.sort_by(|a, b| {
                            let a_timed = a
                                .synced_lyrics
                                .as_deref()
                                .map(|s| {
                                    !music_player_core::lyrics::parse_lyrics(s.trim())
                                        .lines
                                        .is_empty()
                                })
                                .unwrap_or(false);
                            let b_timed = b
                                .synced_lyrics
                                .as_deref()
                                .map(|s| {
                                    !music_player_core::lyrics::parse_lyrics(s.trim())
                                        .lines
                                        .is_empty()
                                })
                                .unwrap_or(false);
                            b_timed.cmp(&a_timed)
                        });
                        state.set_lyrics_search_status(ss(if results.is_empty() {
                            "No lyrics returned after retries. Check your connection or adjust the title and artist."
                        } else {
                            ""
                        }));
                        if results.is_empty() {
                            music_player_core::LocalAppLog::shared().warning(
                                "lyrics-search",
                                &format!(
                                    "Manual lookup returned no results after retry via {}.",
                                    state.get_lyrics_search_provider()
                                ),
                            );
                        } else {
                            music_player_core::LocalAppLog::shared().info(
                                "lyrics-search",
                                &format!(
                                    "Manual lookup via {} returned {} candidate(s).",
                                    state.get_lyrics_search_provider(),
                                    results.len()
                                ),
                            );
                        }
                        let items: Vec<LyricResultItem> = results
                            .iter()
                            .map(|r| {
                                let artist = if r.artist_name.trim().is_empty() {
                                    "Unknown artist"
                                } else {
                                    r.artist_name.trim()
                                };
                                let duration_badge = if r.duration > 0.0 {
                                    format!(" · {}", fmt_time((r.duration * 1000.0) as u64))
                                } else {
                                    String::new()
                                };
                                let subtitle = match r.album_name.as_deref().map(str::trim) {
                                    Some(album) if !album.is_empty() => {
                                        format!("{} · {}{}", artist, album, duration_badge)
                                    }
                                    _ => format!("{}{}", artist, duration_badge),
                                };
                                let (is_timed, word_timed) = r
                                    .synced_lyrics
                                    .as_deref()
                                    .map(|s| {
                                        let document =
                                            music_player_core::lyrics::parse_lyrics(s.trim());
                                        (
                                            !document.lines.is_empty(),
                                            document
                                                .lines
                                                .iter()
                                                .any(|line| !line.words.is_empty()),
                                        )
                                    })
                                    .unwrap_or((false, false));
                                LyricResultItem {
                                    title: ss(if r.track_name.trim().is_empty() {
                                        "Untitled"
                                    } else {
                                        &r.track_name
                                    }),
                                    artist: ss(&subtitle),
                                    badge: ss(if is_timed { "Timed" } else { "Plain" }),
                                    timed: is_timed,
                                    word_timed,
                                    synced_id: ss(r.id.to_string()),
                                    plain_id: ss(r.id.to_string()),
                                }
                            })
                            .collect();
                        state.set_lyrics_results(ui_model(items).into());
                        self.lyrics_results = results;
                    }
                    Err(message) => state.set_lyrics_search_status(ss(message)),
                }
            } else if matches!(
                rx.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Disconnected)
            ) {
                self.lyrics_rx = None;
                let state = self.ui.global::<State>();
                state.set_lyrics_searching(false);
                state.set_lyrics_search_status(ss(
                    "Lyrics search stopped unexpectedly. Check the local log for details.",
                ));
                music_player_core::LocalAppLog::shared().error(
                    "lyrics-search",
                    "Manual lyrics search worker stopped before returning results.",
                    None,
                );
            }
        }

        while let Ok((path, generation, result, already_local, session_only)) =
            self.prefetch_lyrics_rx.try_recv()
        {
            if generation != self.lyrics_provider_generation {
                let is_current = self.lyrics_target.as_deref() == Some(&path);
                if !is_current {
                    self.lyrics_in_flight.remove(&path.to_lowercase());
                    // A provider change can invalidate a preload while it is
                    // running. Requeue this path under the active provider as
                    // soon as the stale request releases its in-flight slot.
                    self.prefetch_upcoming_tracks();
                } else if self.auto_lyrics_rx.is_none() {
                    // The track became current while its old-provider preload
                    // was running. No current-track request replaced it, so
                    // release the stale slot and fetch with the active profile.
                    self.lyrics_in_flight.remove(&path.to_lowercase());
                    if let Some(track) = self
                        .current
                        .as_ref()
                        .filter(|track| track.path.eq_ignore_ascii_case(&path))
                        .cloned()
                    {
                        if let Some(profile) = self.lyrics_session_provider.clone() {
                            self.fetch_lyrics_for_provider(&track, &profile, true);
                        } else {
                            self.load_lyrics(&track);
                        }
                    }
                }
                continue;
            }
            self.lyrics_in_flight.remove(&path.to_lowercase());
            let matched = match result {
                Ok(matched) => matched,
                Err(error) => {
                    self.schedule_lyrics_retry(&path, true);
                    music_player_core::LocalAppLog::shared().warning(
                        "lyrics-prefetch",
                        &format!(
                            "Lookup failed for {} using {}: {}",
                            path,
                            self.active_lyrics_provider(),
                            error
                        ),
                    );
                    if self.lyrics_target.as_deref() == Some(&path) {
                        self.ui.global::<State>().set_lyrics_searching(false);
                    }
                    continue;
                }
            };
            if matched.is_some() {
                self.lyrics_retry_schedule.remove(&path.to_lowercase());
            } else if !already_local
                && (session_only
                    || self
                        .settings
                        .bool_or(music_player_core::settings::keys::AUTO_LOAD_LYRICS, true))
            {
                self.schedule_lyrics_retry(&path, false);
            }
            self.cache_lyrics_match(&path, matched.clone(), already_local || session_only);
            let pinned = self
                .store
                .cached_lyrics(&path)
                .ok()
                .flatten()
                .is_some_and(|entry| entry.pinned);
            if !already_local && !session_only && !pinned {
                if let Some(matched) = matched.as_ref() {
                    let entry = music_player_core::db::lyrics::CachedLyrics {
                        raw: matched.raw.clone(),
                        source: matched.source.clone(),
                        timed: matched.timed,
                        pinned: false,
                    };
                    if let Err(error) = self.store.cache_lyrics(&path, &entry) {
                        music_player_core::LocalAppLog::shared().error(
                            "lyrics-prefetch",
                            &format!("Could not cache fetched lyrics for {path}."),
                            Some(&error),
                        );
                    } else {
                        self.update_persisted_lyrics_status(&path, true);
                    }
                }
            }
            if (self.lyrics_session_provider.is_none() || session_only)
                && self.lyrics_target.as_deref() == Some(&path)
                && (session_only || matched.as_ref().is_none_or(|m| self.can_upgrade_lyrics(m)))
                && (session_only || !pinned)
            {
                if let Some(m) = matched.as_ref() {
                    self.apply_online_lyrics_match(m, &path, false);
                    if !already_local && !session_only {
                        self.cache_lyrics_match(&path, Some(m.clone()), true);
                    }
                } else {
                    self.ui.global::<State>().set_lyrics_searching(false);
                }
            }
        }

        if let Some(rx) = &self.auto_lyrics_rx {
            if let Ok((path, generation, forced, result)) = rx.try_recv() {
                self.auto_lyrics_rx = None;
                self.lyrics_in_flight.remove(&path.to_lowercase());
                if generation != self.lyrics_request_generation
                    || self.lyrics_target.as_deref() != Some(&path)
                {
                    return;
                }
                if let Err(error) = &result {
                    music_player_core::LocalAppLog::shared().warning(
                        "lyrics-fetch",
                        &format!(
                            "Automatic lookup for {} using {} failed: {}",
                            path,
                            self.active_lyrics_provider(),
                            error
                        ),
                    );
                }
                let matched_opt = result.as_ref().ok().cloned().flatten();
                if matched_opt.is_some() {
                    self.lyrics_retry_schedule.remove(&path.to_lowercase());
                } else if result.is_err()
                    || forced
                    || self
                        .settings
                        .bool_or(music_player_core::settings::keys::AUTO_LOAD_LYRICS, true)
                {
                    self.schedule_lyrics_retry(&path, result.is_err());
                }
                if let Some(matched) = matched_opt.as_ref() {
                    self.cache_lyrics_match(&path, Some(matched.clone()), !forced);
                } else {
                    self.lyrics_cache.remove(&path);
                }

                let state = self.ui.global::<State>();
                state.set_lyrics_searching(false);
                if let Some(matched) = matched_opt {
                    let pinned = self
                        .store
                        .cached_lyrics(&path)
                        .ok()
                        .flatten()
                        .is_some_and(|entry| entry.pinned);
                    if forced || (!pinned && self.can_upgrade_lyrics(&matched)) {
                        self.apply_online_lyrics_match(&matched, &path, !forced && !pinned);
                    }
                } else if forced && !state.get_has_lyrics() {
                    state.set_lyrics_source(ss(format!(
                        "No lyrics found via {} or its fallback sources.",
                        self.active_lyrics_provider()
                    )));
                } else if !state.get_has_lyrics() {
                    state.set_has_lyrics(false);
                    state.set_lyrics_source(ss("none"));
                    music_player_core::LocalAppLog::shared().info(
                        "lyrics-fetch",
                        &format!(
                            "No lyrics were returned for {} via {} or its fallback sources; another lookup is scheduled.",
                            path,
                            self.active_lyrics_provider()
                        ),
                    );
                }
            } else if matches!(
                rx.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Disconnected)
            ) {
                let path = self.lyrics_target.clone();
                self.auto_lyrics_rx = None;
                if let Some(path) = path {
                    self.lyrics_in_flight.remove(&path.to_lowercase());
                    self.schedule_lyrics_retry(&path, true);
                    music_player_core::LocalAppLog::shared().error(
                        "lyrics-fetch",
                        &format!(
                            "Automatic lyrics worker stopped before returning results for {path}."
                        ),
                        None,
                    );
                }
                self.ui.global::<State>().set_lyrics_searching(false);
            }
        }
    }

}
