use crate::*;

impl App {
    pub(crate) fn smart_autoplay(&self, track: &Track, limit: usize) -> Vec<String> {
        let queue = self.coordinator.queue();
        let entries = queue.entries();
        let current = queue
            .current_index()
            .unwrap_or(entries.len().saturating_sub(1));
        let upcoming_start = current.saturating_add(1).min(entries.len());
        // Never duplicate upcoming songs. Relax the recent-history window only
        // when a small library has no other playable candidates.
        for recent in [20usize, 5, 0] {
            let recent_start = upcoming_start.saturating_sub(recent);
            let mut excluded = entries[recent_start..upcoming_start].to_vec();
            excluded.extend_from_slice(&entries[upcoming_start..]);
            let recommendations = self
                .store
                .smart_autoplay_tracks(&track.path, &track.genre, &track.artist, &excluded, limit)
                .unwrap_or_default();
            if !recommendations.is_empty() {
                return recommendations;
            }
        }
        // A one-song library can still continue instead of stopping forever.
        if upcoming_start == entries.len()
            && music_player_core::cue::playable_exists(&track.path)
            && limit > 0
        {
            vec![track.path.clone()]
        } else {
            Vec::new()
        }
    }

    // ---- Playback command surface (port of PlaybackService orchestration) --

    pub(crate) fn resolver(&self) -> impl Fn(&str) -> Option<Track> {
        let store = self.store.clone();
        move |path| store.get_track(path).ok().flatten()
    }

    pub(crate) fn track_by_id(&self, id: &str) -> Option<Track> {
        if let Some(current) = &self.current {
            if current.id() == id || current.path.eq_ignore_ascii_case(id) {
                return Some(current.clone());
            }
        }
        let path = self
            .id_to_path
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_string());
        if let Some(track) = self.track_cache.get(&path) {
            return Some(track.clone());
        }
        if let Ok(Some(track)) = self.store.get_track(&path) {
            return Some(track);
        }
        if let Some(track) = self.track_cache.get(id) {
            return Some(track.clone());
        }
        if let Some(track) = self.track_cache.values().find(|t| t.id() == id) {
            return Some(track.clone());
        }
        if let Some(q_path) = self
            .coordinator
            .queue()
            .entries()
            .iter()
            .find(|p| music_player_core::track_id_for_path(p) == id)
            .cloned()
        {
            if let Ok(Some(track)) = self.store.get_track(&q_path) {
                return Some(track);
            }
        }
        self.store.get_track(id).ok().flatten()
    }

    pub(crate) fn resolve_track(&mut self, path: &str) -> Option<Track> {
        if let Some(track) = self.track_cache.get(path) {
            return Some(track.clone());
        }
        if let Ok(Some(track)) = self.store.get_track(path) {
            self.track_cache.insert(path.to_string(), track.clone());
            Some(track)
        } else {
            None
        }
    }

    pub(crate) fn prefetch_upcoming_tracks(&mut self) {
        let entries = self.coordinator.queue().entries().to_vec();
        let current_index = self.coordinator.queue().current_index();
        let upcoming_start = current_index.map(|i| i + 1).unwrap_or(0);
        for path in entries.iter().skip(upcoming_start).take(10) {
            if !self.track_cache.contains_key(path) {
                if let Ok(Some(track)) = self.store.get_track(path) {
                    self.track_cache.insert(path.clone(), track);
                }
            }
        }

        // Pre-warm artwork palettes and blurred backdrops for upcoming tracks off the UI thread.
        let art_paths: Vec<PathBuf> = entries
            .iter()
            .skip(upcoming_start)
            .take(5)
            .filter_map(|p| {
                self.track_cache
                    .get(p)
                    .and_then(|t| t.artwork_path.as_deref())
                    .map(PathBuf::from)
            })
            .collect();
        if !art_paths.is_empty() {
            use music_player_core::settings::keys as k;
            let accent_mode = self
                .settings
                .raw(k::ACCENT_MODE)
                .unwrap_or_else(|| "Artwork".into());
            let needs_blur = accent_mode != "ArtworkV2"
                || self.settings.raw(k::IMMERSIVE_V2_STYLE).as_deref() == Some("Blurred");
            std::thread::spawn(move || {
                for art in art_paths {
                    crate::native_io::prewarm_artwork_assets(&art, &accent_mode, needs_blur);
                }
            });
        }

        // Preload upcoming lyrics (next 5 tracks in queue) asynchronously on a background worker.
        use music_player_core::settings::keys as k;
        let auto_load = self.settings.bool_or(k::AUTO_LOAD_LYRICS, true);
        let profile = self.active_lyrics_provider();
        let prefer_word_timing = self.active_lyrics_style() == "Word by word";
        let provider_generation = self.lyrics_provider_generation;
        let session_only = self.lyrics_session_provider.is_some();
        let should_fetch_online = auto_load || session_only;
        let now = Instant::now();
        let mut to_prefetch = Vec::new();
        for path in entries.iter().skip(upcoming_start).take(5) {
            if self.is_video_path(path) {
                continue;
            }
            let cache_ttl = self.lyrics_cache.get(path).map(|(_, matched, _)| {
                if matched.as_ref().is_some_and(|matched| matched.timed) {
                    Duration::from_secs(30 * 60)
                } else {
                    Duration::from_secs(5 * 60)
                }
            });
            if cache_ttl.is_some_and(|ttl| {
                self.lyrics_cache
                    .get(path)
                    .is_some_and(|(cached_at, matched, _)| {
                        let needs_word_timing = prefer_word_timing
                            && matched.as_ref().is_some_and(|matched| {
                                matched.timed
                                    && !music_player_core::lyrics::providers::has_word_timing(
                                        &matched.raw,
                                    )
                            });
                        !needs_word_timing && now.duration_since(*cached_at) < ttl
                    })
            }) {
                continue;
            }
            self.lyrics_cache.remove(path);
            let key = path.to_lowercase();
            if self.lyrics_in_flight.contains(&key) {
                continue;
            }
            let track = self
                .track_cache
                .get(path)
                .cloned()
                .or_else(|| self.store.get_track(path).ok().flatten());
            if let Some(track) = track {
                self.lyrics_in_flight.insert(key);
                to_prefetch.push(track);
            }
        }
        if !to_prefetch.is_empty() {
            let tx = self.prefetch_lyrics_tx.clone();
            let store = self.store.clone();
            std::thread::spawn(move || {
                let engine = HybridMetadataEngine::new();
                let mut client = if should_fetch_online {
                    Some(music_player_core::lyrics::LrclibSearchClient::new())
                } else {
                    None
                };
                for track in to_prefetch {
                    if let Ok(Some(cached)) = store.cached_lyrics(&track.path) {
                        let cached_has_word_timing =
                            music_player_core::lyrics::providers::has_word_timing(&cached.raw);
                        if !session_only
                            && (cached.pinned
                                || (cached.timed
                                    && (!prefer_word_timing || cached_has_word_timing)))
                        {
                            let matched = if cached.raw.trim().is_empty() {
                                None
                            } else {
                                Some(music_player_core::lyrics::LyricsMatch {
                                    source: cached.source,
                                    raw: cached.raw,
                                    timed: cached.timed,
                                    score: 1.0,
                                    result: music_player_core::lyrics::LyricsSearchResult::default(
                                    ),
                                })
                            };
                            let _ = tx.send((
                                track.path.clone(),
                                provider_generation,
                                Ok(matched),
                                true,
                                session_only,
                            ));
                            continue;
                        }
                    }
                    let sidecar_raw = read_sidecar(&track.path);
                    let sidecar_timed = sidecar_raw
                        .as_deref()
                        .map(|s| !music_player_core::lyrics::parse_lyrics(s).lines.is_empty())
                        .unwrap_or(false);
                    let sidecar_has_word_timing = sidecar_raw
                        .as_deref()
                        .is_some_and(music_player_core::lyrics::providers::has_word_timing);
                    if sidecar_timed && (!prefer_word_timing || sidecar_has_word_timing) {
                        let raw = sidecar_raw.unwrap();
                        let _ = tx.send((
                            track.path.clone(),
                            provider_generation,
                            Ok(Some(music_player_core::lyrics::LyricsMatch {
                                source: "sidecar".into(),
                                raw,
                                timed: true,
                                score: 1.0,
                                result: music_player_core::lyrics::LyricsSearchResult::default(),
                            })),
                            true,
                            session_only,
                        ));
                        continue;
                    }
                    let embedded_raw = engine
                        .read_metadata(Path::new(&track.path), None)
                        .ok()
                        .and_then(|t| t.lyrics)
                        .filter(|l| !l.trim().is_empty());
                    let embedded_timed = embedded_raw
                        .as_deref()
                        .map(|s| !music_player_core::lyrics::parse_lyrics(s).lines.is_empty())
                        .unwrap_or(false);
                    let local = if embedded_timed {
                        embedded_raw.map(|r| (r, true))
                    } else if let Some(s) = sidecar_raw {
                        Some((s, sidecar_timed))
                    } else {
                        embedded_raw.map(|r| (r, false))
                    };
                    if let Some((raw, timed)) = local {
                        let m = music_player_core::lyrics::LyricsMatch {
                            source: "local".into(),
                            raw,
                            timed,
                            score: 1.0,
                            result: music_player_core::lyrics::LyricsSearchResult::default(),
                        };
                        let local_has_word_timing =
                            music_player_core::lyrics::providers::has_word_timing(&m.raw);
                        if timed && !session_only && (!prefer_word_timing || local_has_word_timing)
                        {
                            let _ = tx.send((
                                track.path.clone(),
                                provider_generation,
                                Ok(Some(m)),
                                true,
                                session_only,
                            ));
                            continue;
                        }
                        if !should_fetch_online {
                            let _ = tx.send((
                                track.path.clone(),
                                provider_generation,
                                Ok(Some(m)),
                                true,
                                session_only,
                            ));
                            continue;
                        }
                        // Untimed local lyrics exist, check LRCLIB for timed lyrics if auto-load is on
                        let lookup = client.as_mut().map_or(Ok(None), |client| {
                            music_player_core::lyrics::providers::search_with_timing_preference(
                                client,
                                &track,
                                &profile,
                                prefer_word_timing,
                            )
                        });
                        match lookup {
                            Ok(Some(online)) if session_only || online.timed => {
                                let use_local = timed
                                    && prefer_word_timing
                                    && !session_only
                                    && !local_has_word_timing
                                    && !music_player_core::lyrics::providers::has_word_timing(
                                        &online.raw,
                                    );
                                let _ = tx.send((
                                    track.path.clone(),
                                    provider_generation,
                                    Ok(Some(if use_local { m } else { online })),
                                    use_local,
                                    session_only,
                                ));
                            }
                            Ok(_) => {
                                let _ = tx.send((
                                    track.path.clone(),
                                    provider_generation,
                                    Ok(None),
                                    false,
                                    session_only,
                                ));
                            }
                            Err(error) => {
                                music_player_core::LocalAppLog::shared().warning(
                                    "lyrics-prefetch",
                                    &format!(
                                        "Could not improve local lyrics for '{}' via {} ({}): {}",
                                        track.title, profile, track.path, error
                                    ),
                                );
                                let _ = tx.send((
                                    track.path.clone(),
                                    provider_generation,
                                    Err(error),
                                    false,
                                    session_only,
                                ));
                            }
                        }
                        continue;
                    }
                    let matched = client.as_mut().map_or(Ok(None), |client| {
                        music_player_core::lyrics::providers::search_with_timing_preference(
                            client,
                            &track,
                            &profile,
                            prefer_word_timing,
                        )
                    });
                    let _ = tx.send((
                        track.path.clone(),
                        provider_generation,
                        matched,
                        false,
                        session_only,
                    ));
                }
                let _ = slint::invoke_from_event_loop(|| {
                    crate::with_app(|app| {
                        app.poll_lyrics_search();
                    });
                });
            });
        }
    }

    pub(crate) fn toggle_play_pause(&mut self) {
        if self.current.is_none() {
            let paths = self.view_paths.clone();
            if let Some(path) = paths.first() {
                if let Some(track) = self.store.get_track(path).ok().flatten() {
                    self.coordinator.queue_mut().replace(paths, Some(0));
                    self.play_track(track, false, Some(0));
                }
            }
            return;
        }
        self.cancel_crossfade();
        let is_playing = self.engine.is_playing();
        let position = self.engine.position_ms();
        let duration = self.engine.duration_ms();
        let has_ended = duration > 0 && position >= duration;
        let current = self.current.clone();
        let resolver = self.resolver();
        let result = if is_playing {
            self.coordinator.pause(current.as_ref())
        } else if has_ended || (duration > 0 && position + 250 >= duration) {
            let index = self.coordinator.queue().current_index();
            self.coordinator
                .start_track(current.as_ref().unwrap(), false, index, &[], &resolver)
        } else {
            self.coordinator.resume(current.as_ref())
        };
        self.apply_result(result);
    }

    pub(crate) fn previous_track(&mut self) {
        self.cancel_crossfade();
        let position = self.engine.position_ms();
        let current = self.current.clone();
        let resolver = self.resolver();
        let result = self
            .coordinator
            .previous(current.as_ref(), position, &resolver);
        self.apply_result(result);
    }

    pub(crate) fn set_volume(&mut self, value: u32) {
        self.volume = value.clamp(0, 100);
        if self.volume > 0 {
            self.unmuted_volume = None;
        }
        let vol = self.volume;
        let _ = self.engine.set_volume(vol);
        self.pending_volume = Some(self.volume);
        self.last_vol_debounce = Instant::now();
        self.publish_playback();
    }

    pub(crate) fn play_track(&mut self, track: Track, reset_queue: bool, index: Option<usize>) {
        self.cancel_crossfade();
        let resolver = self.resolver();
        let result =
            self.coordinator
                .start_track(&track, reset_queue, index, &self.view_paths, &resolver);
        self.apply_result(result);
    }

    pub(crate) fn apply_result(&mut self, result: PlaybackCommandResult) {
        use music_player_core::audio::coordinator::PlaybackCommandKind as K;
        match result.kind {
            K::NoChange => {}
            K::TrackStarted => {
                self.ensure_audio_engine_ready();
                let Some(path) = result.track_path.clone() else {
                    return;
                };
                self.crossfade_timer.stop();
                self.crossfade_target_path = None;
                self.crossfade_in_progress = false;
                self.crossfade_failure_source = None;
                self.crossfade_source_index = None;
                if self.availability.mark_available(&path) {
                    self.refresh_view();
                }
                let is_video = self.is_video_path(&path);
                let mut waiting_for_video_hwnd = false;
                if is_video {
                    let resolved = self
                        .resolve_track(&path)
                        .unwrap_or_else(|| Track::unavailable_placeholder(&path));
                    let surface = self.ensure_video_window(&resolved);
                    if surface != 0 {
                        self.engine.set_video_surface_handle(surface);
                    } else {
                        waiting_for_video_hwnd = true;
                        self.schedule_video_surface_attach(path.clone());
                    }
                } else {
                    self.close_video_window(false);
                }
                if !waiting_for_video_hwnd {
                    if let Err(err) = self.engine.play_track(&path) {
                        self.show_notice(
                            format!(
                                "Could not play {}. See Settings → Open log folder for details.",
                                file_name(&path)
                            ),
                            NoticeSeverity::Error,
                        );
                        let title = self
                            .resolve_track(&path)
                            .map(|track| track.title)
                            .unwrap_or_else(|| file_name(&path));
                        LocalAppLog::shared().error(
                            "playback",
                            &format!("Could not start '{title}' ({path})."),
                            Some(&err),
                        );
                        self.publish_playback();
                        return;
                    }
                    self.listening.reset_for_track();
                }
                if let Some(track) = self.resolve_track(&path) {
                    self.update_current_track(&track);
                    if is_video {
                        if let Some(ref host) = self.video_host {
                            host.set_track(&track, self.engine.video_rate());
                        }
                    }
                }
                self.prefetch_upcoming_tracks();
                if result.persist_session {
                    self.save_session();
                }
                if result.queue_changed {
                    self.publish_queue(true);
                } else {
                    self.publish_queue(false);
                }
                self.publish_playback();
            }
            K::Paused => {
                let _ = self.engine.pause();
                self.publish_playback();
            }
            K::Resumed => {
                self.ensure_audio_engine_ready();
                let current_is_video = self
                    .current
                    .as_ref()
                    .map(|t| self.is_video_path(&t.path))
                    .unwrap_or(false);
                if (self.engine.is_video_mode() || current_is_video) && self.video_host.is_none() {
                    if let Some(track) = self.current.clone() {
                        let surface = self.ensure_video_window(&track);
                        if surface != 0 {
                            self.engine.set_video_surface_handle(surface);
                            if self.engine.resume().is_err() {
                                let _ = self.engine.play_track(&track.path);
                            }
                        } else {
                            self.schedule_video_surface_attach(track.path.clone());
                        }
                    }
                } else {
                    let started = Instant::now();
                    match self.engine.resume() {
                        Ok(()) => LocalAppLog::shared().info(
                            "playback",
                            &format!(
                                "Resume command returned in {} ms (LibVLC loaded: {}).",
                                started.elapsed().as_millis(),
                                self.engine.vlc_is_available()
                            ),
                        ),
                        Err(error) => {
                            LocalAppLog::shared().error(
                                "playback",
                                "Could not resume playback.",
                                Some(&error),
                            );
                            self.show_notice("Could not resume playback.", NoticeSeverity::Error);
                        }
                    }
                }
                self.listening
                    .mark_resumed(self.engine.position_ms() as i64);
                self.publish_playback();
            }
            K::PositionReset => {
                let _ = self.engine.seek(0);
                self.publish_playback();
            }
            K::CrossfadeRequested => {
                if let Some(request) = result.crossfade {
                    let path = result.track_path.clone().unwrap_or_default();
                    self.crossfade_source_index = Some(request.source_index);
                    self.crossfade_in_progress = true;
                    self.crossfade_target_path = Some(path.clone());
                    let gapless = self.coordinator.crossfade_ms() == 0
                        && self
                            .settings
                            .bool_or(music_player_core::settings::keys::GAPLESS_PLAYBACK, true);
                    let outcome = if gapless {
                        self.engine
                            .start_gapless_transition(&path, request.duration_ms)
                    } else {
                        self.engine.start_crossfade(&path, request.duration_ms)
                    };
                    match outcome {
                        CrossfadeOutcome::InProgress => {
                            self.crossfade_timer.start(
                                TimerMode::Repeated,
                                Duration::from_millis(20),
                                || {
                                    crate::with_app(|app| {
                                        app.poll_crossfade();
                                    });
                                },
                            );
                            self.publish_playback();
                        }
                        other => {
                            self.finish_crossfade_outcome(other, &path);
                        }
                    }
                }
            }
            K::StopPlayback => {
                self.cancel_crossfade();
                self.close_video_window(false);
                let _ = self.engine.stop();
                if result.queue_changed {
                    self.publish_queue(true);
                }
                self.publish_playback();
            }
            K::TrackUnavailable => {
                let missing = result.track_path.clone();
                if let Some(path) = missing {
                    self.coordinator
                        .queue_mut()
                        .remove_paths(std::slice::from_ref(&path));
                    if !music_player_core::cue::playable_exists(&path) {
                        let removed = self.reconcile_missing(&path);
                        let name = file_name(&path);
                        let notice = if removed {
                            format!("File not found: {}. Its library, playlist and queue entries were removed.", name)
                        } else {
                            format!("The file location is unavailable: {}. Its library and playlist references were kept; reconnect the drive and rescan when it is available.", name)
                        };
                        self.show_notice(notice, NoticeSeverity::Warning);
                    } else if let Some(notice) = result.notice {
                        self.show_notice(notice.message, NoticeSeverity::Warning);
                    }
                } else if let Some(notice) = result.notice {
                    self.show_notice(notice.message, NoticeSeverity::Warning);
                }
                self.publish_queue(true);
            }
            K::AdvanceFallback => self.advance_queue(false),
        }
    }

    pub(crate) fn reconcile_missing(&mut self, path: &str) -> bool {
        let confirmed_missing = self.availability.mark_unavailable(path);
        if confirmed_missing {
            self.coordinator
                .queue_mut()
                .remove_paths(&[path.to_string()]);
        }
        // Both permanent removal and an offline drive change visible rows.
        self.track_cache.remove(path);
        if !confirmed_missing {
            self.refresh_index_visibility();
        }
        self.invalidate_duplicate_fingerprints();
        self.invalidate_view_caches();
        self.refresh_playlists();
        self.refresh_view();
        self.publish_about();
        confirmed_missing
    }

    pub(crate) fn handle_playback_failure(&mut self, track: &Track) {
        self.crossfade_in_progress = false;
        if !music_player_core::cue::playable_exists(&track.path) {
            let _ = self.engine.stop();
            let removed = self.reconcile_missing(&track.path);
            let name = file_name(&track.path);
            self.show_notice(
                if removed {
                    format!("File not found: {}. Its library, playlist and queue entries were removed.", name)
                } else {
                    format!("The file location is unavailable: {}. Its library and playlist references were kept; reconnect the drive and rescan when it is available.", name)
                },
                NoticeSeverity::Warning,
            );
        } else {
            self.show_notice(
                format!(
                    "Could not play {}. See Settings → Open log folder for details.",
                    track.title
                ),
                NoticeSeverity::Error,
            );
        }
    }

    pub(crate) fn poll_crossfade(&mut self) {
        let Some(outcome) = self.engine.poll_crossfade() else {
            // A stop or media replacement can discard the fade machine between ticks.
            // Only a live fade should keep the 20 ms polling timer running.
            if !self.engine.crossfade_active() {
                self.cancel_crossfade();
            }
            return;
        };
        let path = self.crossfade_target_path.clone().unwrap_or_default();
        self.finish_crossfade_outcome(outcome, &path);
    }

    fn finish_crossfade_outcome(&mut self, outcome: CrossfadeOutcome, path: &str) {
        self.crossfade_timer.stop();
        self.crossfade_target_path = None;
        let title = file_stem(path);
        match outcome {
            CrossfadeOutcome::InProgress => {}
            CrossfadeOutcome::Committed => {
                self.crossfade_in_progress = false;
                self.crossfade_source_index = None;
                self.crossfade_failure_source = None;
                self.listening.reset_for_track();
                if let Some(track) = self.resolve_track(path) {
                    self.update_current_track(&track);
                }
                self.prefetch_upcoming_tracks();
                self.save_session();
            }
            CrossfadeOutcome::Canceled => {
                self.cancel_crossfade();
            }
            CrossfadeOutcome::Rejected => {
                self.crossfade_in_progress = false;
                self.crossfade_source_index = None;
                let is_video = self.is_video_path(path);
                let mut waiting = false;
                if is_video {
                    let resolved = self
                        .resolve_track(path)
                        .unwrap_or_else(|| Track::unavailable_placeholder(path));
                    let surface = self.ensure_video_window(&resolved);
                    if surface != 0 {
                        self.engine.set_video_surface_handle(surface);
                    } else {
                        waiting = true;
                        self.schedule_video_surface_attach(path.to_string());
                    }
                } else {
                    self.close_video_window(false);
                }
                if !waiting {
                    if let Err(err) = self.engine.play_track(path) {
                        self.show_notice(
                            format!(
                                "Could not play {}. See Settings → Open log folder for details.",
                                title
                            ),
                            NoticeSeverity::Error,
                        );
                        LocalAppLog::shared().error(
                            "playback",
                            "crossfade fallback failed",
                            Some(&err),
                        );
                    } else if let Some(track) = self.resolve_track(path) {
                        self.update_current_track(&track);
                        self.listening.reset_for_track();
                        self.prefetch_upcoming_tracks();
                        self.save_session();
                    }
                } else if let Some(track) = self.resolve_track(path) {
                    self.update_current_track(&track);
                    self.prefetch_upcoming_tracks();
                    self.save_session();
                }
            }
            CrossfadeOutcome::Failed(message) => {
                self.crossfade_in_progress = false;
                self.crossfade_failure_source = self.current.as_ref().map(|t| t.path.clone());
                self.restore_crossfade_queue_index();
                self.show_notice(
                    format!(
                        "Could not start {} during crossfade. Playback will continue; see the local log for details.",
                        title
                    ),
                    NoticeSeverity::Error,
                );
                LocalAppLog::shared().error("playback", &message, None);
            }
        }
        self.publish_queue(true);
        self.publish_playback();
    }

    pub(crate) fn cancel_crossfade(&mut self) {
        self.crossfade_timer.stop();
        let target = self.crossfade_target_path.take();
        if !self.crossfade_in_progress {
            return;
        }
        if self.engine.has_committed_crossfade() {
            self.crossfade_in_progress = false;
            self.crossfade_source_index = None;
            self.crossfade_failure_source = None;
            self.listening.reset_for_track();
            if let Some(path) = target {
                if let Some(track) = self.resolve_track(&path) {
                    self.update_current_track(&track);
                }
                self.prefetch_upcoming_tracks();
            }
            return;
        }
        self.engine.cancel_crossfade();
        self.crossfade_in_progress = false;
        self.restore_crossfade_queue_index();
    }

    pub(crate) fn restore_crossfade_queue_index(&mut self) {
        let index = self
            .crossfade_source_index
            .filter(|i| *i < self.coordinator.queue().entries().len())
            .or_else(|| {
                self.current
                    .as_ref()
                    .and_then(|t| self.coordinator.queue().find_index(Some(&t.path)))
            });
        self.coordinator.queue_mut().set_current_index(index);
        self.crossfade_source_index = None;
    }

    pub(crate) fn start_crossfade(&mut self, target_index: usize, duration_ms: u64) {
        let resolver = self.resolver();
        let source = if self.crossfade_in_progress {
            self.crossfade_source_index
        } else {
            None
        };
        let result =
            self.coordinator
                .prepare_crossfade(target_index, duration_ms, source, &resolver);
        self.apply_result(result);
    }

    pub(crate) fn advance_queue(&mut self, automatic: bool) {
        let blocked = self
            .crossfade_failure_source
            .as_deref()
            .map(|p| {
                self.current
                    .as_ref()
                    .map(|t| t.path.eq_ignore_ascii_case(p))
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        let source = if self.crossfade_in_progress {
            self.crossfade_source_index
        } else {
            None
        };
        let autoplay = self
            .settings
            .bool_or(music_player_core::settings::keys::AUTOPLAY_SIMILAR, true);
        let fallback = if autoplay && self.coordinator.queue().entries().is_empty() {
            self.current
                .as_ref()
                .map(|t| self.smart_autoplay(t, 10))
                .filter(|v| !v.is_empty())
        } else {
            None
        };
        let resolver = self.resolver();
        let result = self
            .coordinator
            .advance_with_options(automatic, blocked, source, &resolver, fallback);
        if matches!(result.kind, PlaybackCommandKind::StopPlayback)
            && (automatic || self.coordinator.queue().current_index().is_none())
            && autoplay
        {
            if let Some(current) = self.current.clone() {
                let recommendations = self.smart_autoplay(&current, 10);
                if !recommendations.is_empty() {
                    self.coordinator
                        .queue_mut()
                        .append(&recommendations, Some(&current.path));
                    self.publish_queue(true);
                    self.prefetch_upcoming_tracks();
                    let resolver = self.resolver();
                    let result = self
                        .coordinator
                        .advance_with_options(true, false, None, &resolver, None);
                    self.apply_result(result);
                    return;
                }
            }
        }
        self.apply_result(result);
    }

    pub(crate) fn persist_listening_time(&mut self) {
        if self.pending_listening_ms > 0
            && self
                .store
                .add_listening_time(self.pending_listening_ms)
                .is_ok()
        {
            self.pending_listening_ms = 0;
        }
    }

    pub(crate) fn save_session(&mut self) {
        let scale = self.ui.window().scale_factor().max(1.0);
        let phys = self.ui.window().size();
        let log_w = (phys.width as f32 / scale).round() as u32;
        let log_h = (phys.height as f32 / scale).round() as u32;
        if (720..=2560).contains(&log_w) && (500..=1600).contains(&log_h) {
            let _ = self.store.set_setting("window-width", &log_w.to_string());
            let _ = self.store.set_setting("window-height", &log_h.to_string());
        }
        let session = PlaybackSession {
            track_path: self.current.as_ref().map(|t| t.path.clone()),
            position_ms: self.engine.position_ms(),
            queue: self.coordinator.queue().entries().to_vec(),
            shuffle: self.coordinator.queue().shuffle,
            repeat_mode: self.coordinator.queue().repeat_mode.as_str().to_string(),
            repeat_a_ms: self.coordinator.queue().repeat_a_ms(),
            repeat_b_ms: self.coordinator.queue().repeat_b_ms(),
            queue_index: self
                .coordinator
                .queue()
                .current_index()
                .map(|i| i as i32)
                .unwrap_or(-1),
        };
        let _ = self.store.save_session(&session);
    }

    pub(crate) fn restore_session(&mut self) {
        let Some(session) = self.store.load_session().ok().flatten() else {
            return;
        };

        let saved_queue = session.queue.clone();
        let saved_index = if session.queue_index >= 0 {
            Some(session.queue_index as usize)
        } else {
            None
        };
        let saved_current_path = session.track_path.clone();

        // Preserve the occurrence of the current track at the saved index so
        // duplicate queue entries restore to the intended position.
        let current_occurrence = saved_index
            .and_then(|idx| saved_queue.get(idx))
            .filter(|path| {
                saved_current_path
                    .as_deref()
                    .map(|c| c.eq_ignore_ascii_case(path))
                    .unwrap_or(false)
            })
            .map(|_| {
                let idx = saved_index.unwrap_or(0).min(saved_queue.len());
                saved_queue[..=idx]
                    .iter()
                    .filter(|p| {
                        saved_current_path
                            .as_deref()
                            .map(|c| c.eq_ignore_ascii_case(p))
                            .unwrap_or(false)
                    })
                    .count()
                    .saturating_sub(1)
            })
            .unwrap_or(0usize);

        let mut filtered_queue = Vec::with_capacity(saved_queue.len());
        for path in saved_queue {
            if music_player_core::cue::playable_exists(&path) {
                filtered_queue.push(path);
                continue;
            }
            let parent_exists = Path::new(&path)
                .parent()
                .map(|d| d.exists())
                .unwrap_or(false);
            if parent_exists {
                // File is missing from a reachable folder: treat as deleted.
                let _ = self.store.purge_deleted_tracks(std::slice::from_ref(&path));
            } else {
                // Parent is unreachable (e.g. removed drive/folder): keep the
                // entry so it can become available again.
                filtered_queue.push(path);
            }
        }

        let resolved_index = if let Some(ref current_path) = saved_current_path {
            if let Some(mut occ) = Some(current_occurrence) {
                let mut found = None;
                for (i, p) in filtered_queue.iter().enumerate() {
                    if p.eq_ignore_ascii_case(current_path) {
                        if occ == 0 {
                            found = Some(i);
                            break;
                        }
                        occ -= 1;
                    }
                }
                found.or_else(|| {
                    filtered_queue
                        .iter()
                        .position(|p| p.eq_ignore_ascii_case(current_path))
                })
            } else {
                filtered_queue
                    .iter()
                    .position(|p| p.eq_ignore_ascii_case(current_path))
            }
        } else {
            saved_index.filter(|i| *i < filtered_queue.len())
        };

        let fallback_idx = resolved_index.or_else(|| {
            if !filtered_queue.is_empty() {
                Some(0)
            } else {
                None
            }
        });
        let effective_path = saved_current_path
            .clone()
            .filter(|p| !p.trim().is_empty())
            .or_else(|| fallback_idx.and_then(|idx| filtered_queue.get(idx).cloned()));
        let resume_pos = if saved_current_path.as_ref() == effective_path.as_ref() {
            session.position_ms
        } else {
            0
        };

        self.coordinator
            .queue_mut()
            .replace(filtered_queue, fallback_idx);
        self.coordinator.queue_mut().set_shuffle(session.shuffle);
        self.coordinator
            .queue_mut()
            .set_repeat_mode(RepeatMode::from_str_lenient(&session.repeat_mode));
        self.coordinator
            .queue_mut()
            .set_ab_repeat_points(session.repeat_a_ms, session.repeat_b_ms);

        let current = effective_path
            .as_ref()
            .filter(|p| music_player_core::cue::playable_exists(p))
            .and_then(|p| {
                self.store.get_track(p).ok().flatten().or_else(|| {
                    let read = self.read_external_tracks(std::slice::from_ref(p));
                    read.into_iter().next()
                })
            });
        if let Some(track) = current {
            self.update_current_track(&track);
            self.listening.restore_paused(resume_pos as i64);
            self.pending_session_resume = Some((track, resume_pos));
        } else if let Some(ref path) = effective_path {
            // If the saved track is unavailable but still in the queue, keep
            // the coordinator/app current path aligned with the session.
            self.coordinator.set_current_track_path(Some(path.clone()));
        }
    }

    pub(crate) fn set_crossfade_label(&mut self, label: &str) {
        let seconds = match label {
            "2 s" | "2 seconds" => 2,
            "3 s" | "3 seconds" => 3,
            "5 s" | "5 seconds" => 5,
            "8 s" | "8 seconds" => 8,
            "10 s" | "10 seconds" => 10,
            _ => 0,
        };
        self.settings.set_raw(
            music_player_core::settings::keys::CROSSFADE_SECONDS,
            &seconds.to_string(),
        );
        self.coordinator.set_crossfade_ms(seconds * 1000);
        self.ui.global::<State>().set_crossfade_label(ss(label));
    }

    pub(crate) fn apply_equalizer(&mut self) {
        let preset = self.eq_preset.as_str();
        if preset == "Off" || preset.is_empty() {
            self.engine
                .apply_equalizer(None, None, NEUTRAL_EQUALIZER_PREAMP);
        } else if preset.eq_ignore_ascii_case("Custom")
            || self.settings.saved_eq_preset(preset).is_some()
        {
            self.engine
                .apply_equalizer(None, Some(self.eq_bands), self.eq_preamp);
        } else {
            self.engine
                .apply_equalizer(Some(preset), Some(self.eq_bands), self.eq_preamp);
        }
    }

    pub(crate) fn set_eq_preset(&mut self, name: &str) {
        let name = name.trim();
        if name == "Off" {
            // Bypass EQ effect on engine without erasing user's Custom sliders.
        } else if name.eq_ignore_ascii_case("Normal") {
            self.eq_bands = [0.0; 10];
            self.eq_preamp = NEUTRAL_EQUALIZER_PREAMP;
        } else if name.eq_ignore_ascii_case("Custom") {
            // Preserve current slider curves when switching explicitly to Custom.
        } else if let Some((bands, preamp)) = self.settings.saved_eq_preset(name) {
            self.eq_bands = bands;
            self.eq_preamp = preamp;
        } else if let Some((bands, preamp)) = self.engine.preset_curve(name) {
            self.eq_bands = bands;
            self.eq_preamp = preamp;
        }
        self.eq_preset = name.to_string();
        self.eq_dirty = false;
        self.settings
            .set_eq_state(name, self.eq_bands, self.eq_preamp);
        self.ui.global::<State>().set_eq_preset(ss(name));
        self.apply_equalizer();
        self.publish_eq_sliders();
    }

    pub(crate) fn set_eq_band(&mut self, index: usize, value: f32) {
        if index >= self.eq_bands.len() || !value.is_finite() {
            return;
        }
        let clamped = ((value * 10.0).round() / 10.0).clamp(-20.0, 20.0);
        self.eq_bands[index] = if clamped == 0.0 { 0.0 } else { clamped };
        if self.eq_preset != "Custom" {
            self.eq_preset = "Custom".into();
            self.ui.global::<State>().set_eq_preset(ss("Custom"));
        }
        self.eq_dirty = true;
        self.last_vol_debounce = Instant::now();
        self.apply_equalizer();
        use slint::Model;
        let bands = self.ui.global::<State>().get_eq_bands();
        if let Some(mut row) = bands.row_data(index) {
            row.value = self.eq_bands[index];
            bands.set_row_data(index, row);
        } else {
            self.publish_eq_sliders();
        }
    }

    pub(crate) fn set_eq_preamp(&mut self, value: f32) {
        if !value.is_finite() {
            return;
        }
        self.eq_preamp = value.clamp(-20.0, 20.0);
        if self.eq_preset != "Custom" {
            self.eq_preset = "Custom".into();
            self.ui.global::<State>().set_eq_preset(ss("Custom"));
        }
        self.eq_dirty = true;
        self.last_vol_debounce = Instant::now();
        self.apply_equalizer();
        self.ui.global::<State>().set_eq_preamp(self.eq_preamp);
    }

    pub(crate) fn clear_queue(&mut self) {
        self.coordinator.queue_mut().clear_upcoming();
        self.publish_queue(true);
        self.save_session();
    }

    pub(crate) fn read_external_tracks(&mut self, paths: &[String]) -> Vec<Track> {
        let mut tracks = Vec::new();
        for path in paths {
            let p = Path::new(path);
            if music_player_core::cue::is_sheet(p) {
                let enabled = self.extension_set();
                if let Ok(chapters) =
                    music_player_core::cue::catalog_tracks(p, &artwork_cache_dir(), |source| {
                        music_player_core::is_supported_audio(source)
                            && source.extension().is_some_and(|ext| {
                                enabled.contains(&format!(
                                    ".{}",
                                    ext.to_string_lossy().to_ascii_lowercase()
                                ))
                            })
                    })
                {
                    if self.store.upsert_tracks(&chapters).is_ok() {
                        tracks.extend(chapters);
                    }
                }
                continue;
            }
            if !music_player_core::is_supported_audio(p) && !self.is_video_path(path) {
                continue;
            }
            if let Ok(Some(existing)) = self.store.get_track(path) {
                if let Ok(meta) = std::fs::metadata(p) {
                    if existing.file_size == meta.len() {
                        tracks.push(existing);
                        continue;
                    }
                }
            }
            let extracted = self
                .metadata_engine
                .read_metadata(p, Some(&artwork_cache_dir()))
                .unwrap_or_default();
            let meta = std::fs::metadata(p).ok();
            let file_size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let modified = meta
                .and_then(|m| m.modified().ok())
                .map(chrono::DateTime::from)
                .unwrap_or_else(chrono::Utc::now);
            let title = extracted
                .title
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| file_stem(path));
            let track = Track {
                path: path.clone(),
                title,
                artist: extracted.artist.unwrap_or_default(),
                album: extracted.album.unwrap_or_default(),
                album_artist: extracted.album_artist.unwrap_or_default(),
                genre: extracted.genre.unwrap_or_default(),
                year: extracted.year,
                track_number: extracted.track_number,
                duration_ms: extracted.duration_ms,
                file_size,
                modified_utc: modified,
                added_utc: chrono::Utc::now(),
                artwork_path: extracted.artwork_path,
                has_lyrics: extracted.has_lyrics || read_sidecar(path).is_some(),
                rating: 0,
                favorite: false,
                play_count: 0,
                last_played_utc: None,
                unavailable: false,
            };
            let _ = self.store.upsert_tracks(&[track.clone()]);
            tracks.push(track);
        }
        tracks
    }

    pub(crate) fn ensure_external_parent_folders_tracked(&mut self, paths: &[String]) {
        let configured = self.settings.library_roots();
        let temp_dir = std::env::temp_dir()
            .to_string_lossy()
            .trim_end_matches(['/', '\\'])
            .to_lowercase();
        let mut new_roots = Vec::new();
        for raw in paths {
            let abs = music_player_core::normalize_windows_path(
                std::fs::canonicalize(Path::new(raw)).unwrap_or_else(|_| PathBuf::from(raw)),
            );
            if !abs.exists() {
                continue;
            }
            let Some(folder) = abs.parent() else {
                continue;
            };
            if !folder.is_dir() {
                continue;
            }
            let folder_str = folder.to_string_lossy().to_string();
            let folder_clean = folder_str.trim_end_matches(['/', '\\']).to_string();
            // Skip temporary directories and bare drive roots (e.g. "C:\").
            if folder_clean.to_lowercase().starts_with(&temp_dir)
                || (folder_clean.len() <= 3 && folder_clean.ends_with(':'))
            {
                continue;
            }
            let covered = configured.iter().any(|root| {
                let r = root.trim_end_matches(['/', '\\']);
                r.eq_ignore_ascii_case(&folder_clean)
                    || music_player_core::db::availability::is_within_root(root, &folder_clean)
            });
            if !covered
                && !new_roots
                    .iter()
                    .any(|n: &String| n.eq_ignore_ascii_case(&folder_clean))
            {
                new_roots.push(folder_clean);
            }
        }
        if !new_roots.is_empty() {
            let mut merged = configured;
            merged.extend(new_roots.iter().cloned());
            self.settings.set_library_roots(&merged);
            self.load_roots();
            self.start_scan(&new_roots, false);
        }
    }

    pub(crate) fn play_external_files(&mut self, paths: &[String]) {
        self.pending_session_resume = None;
        let tracks = self.read_external_tracks(paths);
        if tracks.is_empty() {
            self.show_notice(
                "No supported audio files could be opened.",
                NoticeSeverity::Warning,
            );
            return;
        }
        if !self.ui.global::<State>().get_mini_player_mode() {
            self.ensure_external_parent_folders_tracked(paths);
        }
        let opened_paths: Vec<String> = tracks.iter().map(|t| t.path.clone()).collect();
        let current_path = self.current.as_ref().map(|t| t.path.as_str());
        let existing_queue: Vec<String> = self.coordinator.queue().entries().to_vec();
        let current_idx = self
            .coordinator
            .queue()
            .current_index()
            .map(|i| i as i64)
            .unwrap_or(0);
        let new_queue = music_player_core::audio::queue::build_external_open_queue(
            &opened_paths,
            current_path,
            &existing_queue,
            current_idx,
        );
        self.coordinator.queue_mut().replace(new_queue, Some(0));
        self.play_track(tracks[0].clone(), false, Some(0));
        self.publish_queue(true);
        if tracks.len() > 1 {
            self.show_notice(
                format!("Playing {}; {} more selected tracks follow, then the previous track and queue.", tracks[0].title, tracks.len() - 1),
                NoticeSeverity::Informational,
            );
        }
    }

    pub(crate) fn add_external_files_to_queue(&mut self, paths: &[String]) {
        let tracks = self.read_external_tracks(paths);
        if tracks.is_empty() {
            self.show_notice(
                "No supported audio files could be added.",
                NoticeSeverity::Warning,
            );
            return;
        }
        self.ensure_external_parent_folders_tracked(paths);
        let track_paths: Vec<String> = tracks.iter().map(|t| t.path.clone()).collect();
        let retained = self.current.as_ref().map(|t| t.path.as_str());
        if self
            .settings
            .raw(music_player_core::settings::keys::DROP_QUEUE_POSITION)
            .as_deref()
            == Some("End of queue")
        {
            self.coordinator.queue_mut().append(&track_paths, retained);
        } else {
            self.coordinator
                .queue_mut()
                .insert_next_range(&track_paths, retained);
        }
        self.publish_queue(true);
        self.save_session();
        self.show_notice(
            format!(
                "Added {} {} to the queue.",
                tracks.len(),
                if tracks.len() == 1 { "track" } else { "tracks" }
            ),
            NoticeSeverity::Informational,
        );
    }

    pub(crate) fn create_playlist_with_external_files(&mut self, paths: &[String]) {
        let tracks = self.read_external_tracks(paths);
        if tracks.is_empty() {
            self.show_notice(
                "No supported audio files could be added to the playlist.",
                NoticeSeverity::Warning,
            );
            return;
        }
        self.ensure_external_parent_folders_tracked(paths);
        let track_paths: Vec<String> = tracks.iter().map(|t| t.path.clone()).collect();
        self.pending_external_playlist_paths = Some(track_paths);
        let state = self.ui.global::<State>();
        state.set_modal_text(ss(""));
        state.set_modal(ss("new-playlist"));
        state.set_modal_title(ss("Create playlist from files"));
    }

    /// Handles OS file/folder drops onto the window, filtering strictly for
    /// supported audio, enabled video extensions, and M3U/M3U8 playlists.
    pub(crate) fn handle_dropped_paths(&mut self, dropped: &[PathBuf], add_to_queue: bool) {
        if dropped.is_empty() {
            return;
        }
        let allowed_exts = self.extension_set();
        let mut media_paths = Vec::new();
        let mut playlist_paths = Vec::new();
        let mut seen = HashSet::new();

        fn collect(
            path: &Path,
            allowed_exts: &HashSet<String>,
            seen: &mut HashSet<String>,
            media_out: &mut Vec<String>,
            playlist_out: &mut Vec<String>,
            depth: usize,
        ) {
            if depth > 16 {
                return;
            }
            let clean = music_player_core::normalize_windows_path(path);
            if clean.is_dir() {
                if let Ok(entries) = std::fs::read_dir(&clean) {
                    let mut children: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
                    children.sort();
                    for child in children {
                        collect(
                            &child,
                            allowed_exts,
                            seen,
                            media_out,
                            playlist_out,
                            depth + 1,
                        );
                    }
                }
                return;
            }
            if !clean.is_file() {
                return;
            }
            let ext = clean
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| format!(".{}", e.to_ascii_lowercase()))
                .unwrap_or_default();
            let clean_str = clean.to_string_lossy().to_string();
            if !seen.insert(clean_str.to_lowercase()) {
                return;
            }
            if matches!(ext.as_str(), ".m3u" | ".m3u8") {
                playlist_out.push(clean_str);
            } else if allowed_exts.contains(&ext) || ext == ".cue" {
                media_out.push(clean_str);
            }
        }

        for item in dropped {
            collect(
                item,
                &allowed_exts,
                &mut seen,
                &mut media_paths,
                &mut playlist_paths,
                0,
            );
        }

        if !media_paths.is_empty() {
            if add_to_queue {
                self.add_external_files_to_queue(&media_paths);
            } else {
                self.play_external_files(&media_paths);
            }
            return;
        }
        if let Some(first_pl) = playlist_paths.first() {
            if let Ok(entries) = music_player_core::import_m3u8(Path::new(first_pl), |p| {
                let ext = Path::new(p)
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| format!(".{}", e.to_ascii_lowercase()))
                    .unwrap_or_default();
                allowed_exts.contains(&ext)
            }) {
                let valid: Vec<String> = entries
                    .into_iter()
                    .map(|p| music_player_core::normalize_windows_path_str(&p))
                    .filter(|p| Path::new(p).is_file())
                    .collect();
                if !valid.is_empty() {
                    if add_to_queue {
                        self.add_external_files_to_queue(&valid);
                    } else {
                        self.play_external_files(&valid);
                    }
                    return;
                }
            }
        }
        self.show_notice(
            "No supported audio or enabled video files were found in the dropped items.",
            NoticeSeverity::Warning,
        );
    }

    /// Flushes any debounced volume/equalizer writes, persists the session, and checkpoints SQLite WAL.
    pub(crate) fn flush_pending_persistence(&mut self) {
        if let Some(volume) = self.pending_volume.take() {
            self.settings.set_raw(
                music_player_core::settings::keys::VOLUME,
                &volume.to_string(),
            );
            self.persisted_volume = volume as i64;
        }
        if self.eq_dirty {
            self.settings
                .set_eq_state(&self.eq_preset, self.eq_bands, self.eq_preamp);
            self.eq_dirty = false;
        }
        self.save_session();
        let _ = self.store.checkpoint_wal();
    }
}
