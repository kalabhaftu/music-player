use super::query_dispatcher::*;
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

    pub(crate) fn publish_appearance(&self) {
        use music_player_core::settings::keys as k;
        let theme = self
            .settings
            .raw(k::THEME)
            .unwrap_or_else(|| "System".into());
        let light = match theme.as_str() {
            "Light" => true,
            "Dark" => false,
            _ => native_io::prefers_light_theme(),
        };
        let accent_mode = self
            .settings
            .raw(k::ACCENT_MODE)
            .unwrap_or_else(|| "Artwork".into());
        let is_v2 = accent_mode == "ArtworkV2";
        let transparent = self.settings.bool_or(k::TRANSPARENT_WINDOW, false);
        let immersive_v2_style = self
            .settings
            .raw(k::IMMERSIVE_V2_STYLE)
            .unwrap_or_else(|| "Adaptive".into());
        let manual = (!is_v2 || transparent) && self.settings.bool_or(k::ACCENT_MANUAL, false);
        let manual_hex = self
            .settings
            .raw(k::ACCENT_COLOR)
            .unwrap_or_else(|| "#b7ff2d".into());
        // Keep sampling the current cover while acrylic transparency is on so
        // artwork modes still provide a matching accent. Only apply the full
        // artwork palette to window surfaces when transparency is off.
        let artwork_palette = if accent_mode == "Artwork" || is_v2 {
            self.current
                .as_ref()
                .and_then(|track| track.artwork_path.as_deref())
                .and_then(|path| {
                    if is_v2 {
                        crate::native_io::extract_artwork_palette_v2(Path::new(path))
                    } else {
                        crate::native_io::extract_artwork_palette(Path::new(path))
                    }
                })
        } else {
            None
        };
        let native_accent = if light { "#548c00" } else { "#b7ff2d" };
        let accent_hex = if manual {
            manual_hex
        } else {
            artwork_palette
                .as_ref()
                .map(|palette| palette.accent.hex())
                .unwrap_or_else(|| native_accent.to_string())
        };
        let state = self.ui.global::<State>();
        state.set_theme(ss(theme));
        state.set_light_theme(light);
        state.set_accent_mode(ss(&accent_mode));
        state.set_immersive_v2_style(ss(&immersive_v2_style));
        state.set_immersive_layout(ss(self
            .settings
            .raw(k::IMMERSIVE_LAYOUT)
            .unwrap_or_else(|| "Classic".into())));
        state.set_accent_manual_enabled(manual);
        state.set_accent_manual(parse_hex_color(
            &self
                .settings
                .raw(k::ACCENT_COLOR)
                .unwrap_or_else(|| "#b7ff2d".into()),
        ));
        let apply_artwork_palette = !transparent && artwork_palette.is_some();
        state.set_artwork_palette(apply_artwork_palette);
        state.set_artwork_palette_v2(is_v2 && apply_artwork_palette);
        if let Some(palette) = artwork_palette.as_ref().filter(|_| apply_artwork_palette) {
            state.set_art_background(parse_hex_color(&palette.background.hex()));
            state.set_art_sidebar(parse_hex_color(&palette.sidebar.hex()));
            state.set_art_main(parse_hex_color(&palette.main.hex()));
            state.set_art_panel(parse_hex_color(&palette.panel.hex()));
            state.set_art_raised(parse_hex_color(&palette.raised.hex()));
            state.set_art_hover(parse_hex_color(&palette.hover.hex()));
            state.set_art_control(parse_hex_color(&palette.control.hex()));
            state.set_art_text(parse_hex_color(&palette.text_primary.hex()));
            state.set_art_text_secondary(parse_hex_color(&palette.text_secondary.hex()));
            state.set_art_text_muted(parse_hex_color(&palette.text_muted.hex()));
            state.set_art_is_light(is_v2 && palette.is_light);
        } else {
            state.set_art_is_light(false);
        }
        state.set_accent(parse_hex_color(&accent_hex));
        state.set_accent_ink(contrasting_ink(&accent_hex));
        let accent_preset = match accent_hex.to_ascii_lowercase().as_str() {
            "#59d7ff" => "Sky",
            "#a878ff" => "Violet",
            "#ff6e91" => "Rose",
            "#ffb04a" => "Amber",
            _ => "Lime",
        };
        state.set_accent_preset_name(ss(accent_preset));

        let immersive_open = self.ui.global::<State>().get_immersive_player_open();
        let custom_caption = if immersive_open {
            if !transparent && is_v2 && immersive_v2_style == "Adaptive" {
                artwork_palette
                    .as_ref()
                    .map(|p| (p.background.r, p.background.g, p.background.b))
                    .or(Some((0x10, 0x11, 0x0f)))
            } else {
                Some((0x10, 0x11, 0x0f))
            }
        } else if accent_mode == "Artwork" || is_v2 {
            artwork_palette
                .as_ref()
                .map(|p| (p.sidebar.r, p.sidebar.g, p.sidebar.b))
        } else {
            None
        };
        let effective_light = if is_v2 {
            artwork_palette
                .as_ref()
                .map(|p| p.is_light)
                .unwrap_or(light)
        } else {
            light
        };
        let hwnd = self
            .ui
            .window()
            .window_handle()
            .window_handle()
            .ok()
            .and_then(|handle| match handle.as_raw() {
                RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
                _ => None,
            });
        if let Some(hwnd) = hwnd {
            self.sync_titlebar_theme(hwnd, effective_light, custom_caption);
        }
    }

    /// Synchronizes window decorations and maximized state across normal,
    /// mini-player, and immersive modes.
    /// Native decorations are kept aligned with `AppWindow.no-frame`.
    pub(crate) fn sync_window_mode(&self) {
        use slint::winit_030::WinitWindowAccessor;
        if !self.ui.window().has_winit_window() {
            return;
        }
        let state = self.ui.global::<State>();
        let immersive_open = state.get_immersive_player_open();
        let fullscreen = state.get_immersive_fullscreen();
        let mini_player = state.get_mini_player_mode();

        self.ui.window().with_winit_window(|win| {
            if !fullscreen {
                win.set_decorations(!immersive_open && !mini_player);
            }
            state.set_window_maximized(win.is_maximized());
        });
        self.ui.window().request_redraw();
    }

    /// Reapplies the native frame after the mini-player changes window style.
    /// Unlike immersive transitions this must not nudge the restored size.
    pub(crate) fn settle_mini_window_mode(&self) {
        self.sync_window_mode();
        if self.ui.global::<State>().get_immersive_fullscreen() {
            return;
        }
        let hwnd = self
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
        native_io::refresh_window_frame(hwnd, false);
        self.ui.window().request_redraw();
    }

    /// Re-synchronizes Win32 non-client frame and OpenGL surface geometry after
    /// winit processes a decoration or fullscreen transition.
    pub(crate) fn settle_window_mode(&self) {
        self.sync_window_mode();
        if self.ui.global::<State>().get_immersive_fullscreen() {
            return;
        }
        let hwnd = self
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
        native_io::refresh_window_frame(hwnd, true);
        self.ui.window().request_redraw();
    }

    // ---- State publication --------------------------------------------------

    pub(crate) fn publish_playback(&mut self) {
        let position = self.engine.position_ms();
        let duration = self.engine.duration_ms();
        let playing = self.engine.is_playing();
        if let Some(os) = &self.os {
            os.set_status(os::TrayStatus {
                title: self
                    .current
                    .as_ref()
                    .map(|t| t.title.clone())
                    .unwrap_or_default(),
                artist: self
                    .current
                    .as_ref()
                    .map(|t| t.artist.clone())
                    .unwrap_or_default(),
                playing,
            });
        }
        os_shell::update_playback(
            self.current
                .as_ref()
                .map(|t| t.title.as_str())
                .unwrap_or(""),
            self.current
                .as_ref()
                .map(|t| t.artist.as_str())
                .unwrap_or(""),
            self.current
                .as_ref()
                .map(|t| t.album.as_str())
                .unwrap_or(""),
            self.current
                .as_ref()
                .and_then(|t| t.artwork_path.as_deref()),
            self.current.is_some() || !self.coordinator.queue().entries().is_empty(),
            self.current.is_some(),
            playing,
            position,
            duration,
            self.current.as_ref().is_some_and(|track| track.favorite),
            self.coordinator.queue().repeat_mode.as_str() != "Off",
        );
        let track_duration = self
            .current
            .as_ref()
            .map(|t| t.duration_ms as u64)
            .unwrap_or(0);
        let duration = if duration > 0 {
            duration
        } else {
            track_duration
        };
        let display_position = self.seek_preview_ms.unwrap_or(position).min(duration);
        let progress = if duration > 0 {
            (display_position as f32 / duration as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let state = self.ui.global::<State>();
        let show_remaining = state.get_show_remaining_time();
        state.set_is_playing(playing);
        state.set_progress(progress);
        state.set_current_time(ss(fmt_time(display_position)));
        state.set_total_time(ss(fmt_right_time(
            display_position,
            duration,
            show_remaining,
        )));
        state.set_has_track(self.current.is_some());
        state.set_crossfading(self.crossfade_in_progress);
        state.set_shuffle(self.coordinator.queue().shuffle);
        state.set_repeat_mode(ss(self.coordinator.queue().repeat_mode.as_str()));
        state.set_volume(self.volume as i32);
        if let Some(track) = &self.current {
            state.set_repeat_a(ss(self
                .coordinator
                .queue()
                .repeat_a_ms()
                .map(fmt_time)
                .unwrap_or_default()));
            state.set_repeat_b(ss(self
                .coordinator
                .queue()
                .repeat_b_ms()
                .map(fmt_time)
                .unwrap_or_default()));
            let _ = track;
        } else {
            state.set_repeat_a(ss(""));
            state.set_repeat_b(ss(""));
        }
        drop(state);
        self.sync_video_window();
    }

    pub(crate) fn update_current_track(&mut self, track: &Track) {
        self.seek_wheel_timer.stop();
        self.seek_preview_ms = None;
        let mut track = track.clone();

        // Verify artwork directly against this track's own embedded metadata
        // (and extract Windows video frame thumbnails for video tracks).
        let is_video = self.is_video_path(&track.path);
        let mut artwork_changed = false;
        if music_player_core::cue::playable_exists(&track.path) {
            let mut resolved_art = self
                .metadata_engine
                .read_metadata(Path::new(&track.path), Some(&artwork_cache_dir()))
                .ok()
                .and_then(|m| m.artwork_path);
            if resolved_art.is_none() && is_video {
                if let Some(existing) = track
                    .artwork_path
                    .as_deref()
                    .filter(|p| Path::new(p).is_file())
                {
                    resolved_art = Some(existing.to_string());
                } else {
                    resolved_art = native_io::extract_video_thumbnail(
                        Path::new(&track.path),
                        &artwork_cache_dir(),
                    );
                }
            }
            if resolved_art != track.artwork_path {
                let _ = self
                    .store
                    .set_track_artwork(&track.path, resolved_art.as_deref());
                track.artwork_path = resolved_art;
                if self.track_cache.len() >= 4_000 {
                    self.track_cache.clear();
                }
                self.track_cache.insert(track.path.clone(), track.clone());
                self.invalidate_view_caches();
                artwork_changed = true;
            }
        }

        self.current = Some(track.clone());
        self.id_to_path.insert(track.id(), track.path.clone());
        let state = self.ui.global::<State>();
        state.set_current_id(ss(track.id()));
        state.set_current_title(ss(&track.title));
        state.set_current_artist(ss(&track.artist));
        state.set_current_album(ss(&track.album));
        state.set_current_unavailable(track.unavailable);
        state.set_current_favorite(track.favorite);
        let (has_cover, cover) = track
            .artwork_path
            .as_deref()
            .and_then(|p| native_io::load_artwork_image(Path::new(p)))
            .map(|image| (true, image))
            .unwrap_or((false, Image::default()));
        state.set_current_cover(cover);
        let blurred = if state.get_immersive_player_open() {
            track
                .artwork_path
                .as_deref()
                .and_then(|p| native_io::load_blurred_backdrop(Path::new(p)))
                .unwrap_or_else(Image::default)
        } else {
            Image::default()
        };
        state.set_current_blurred_backdrop(blurred);
        let slot = gradient_slot(if track.album.is_empty() {
            &track.title
        } else {
            &track.album
        });
        state.set_current_has_cover(has_cover);
        state.set_current_initials(ss(initials(&track.title)));
        state.set_current_badge_bg(badge_color(slot));
        drop(state);
        self.publish_appearance();
        self.publish_info(&track);
        self.load_lyrics(&track);
        if artwork_changed {
            self.publish_queue(false);
            self.refresh_view();
        }
    }

    pub(crate) fn publish_info(&mut self, track: &Track) {
        let details = self
            .metadata_engine
            .inspect_file(Path::new(&track.path))
            .ok();
        let state = self.ui.global::<State>();
        state.set_info_album(ss(&track.album));
        state.set_info_album_artist(ss(&track.album_artist));
        state.set_info_year_genre(ss(format!(
            "{} · {}",
            if track.year > 0 {
                track.year.to_string()
            } else {
                "—".into()
            },
            if track.genre.is_empty() {
                "—".into()
            } else {
                track.genre.clone()
            }
        )));
        state.set_info_format(ss(details
            .as_ref()
            .map(|d| d.container.clone())
            .unwrap_or_else(|| {
                file_name(&track.path)
                    .rsplit('.')
                    .next()
                    .unwrap_or("")
                    .to_uppercase()
            })));
        state.set_info_status(ss(if self.engine.is_playing() {
            "Playing"
        } else {
            "Paused"
        }));
        state.set_info_quality(ss(details
            .as_ref()
            .map(|d| {
                format!(
                    "{} kbps · {} Hz · {} bit",
                    d.bitrate_kbps, d.sample_rate_hz, d.bits_per_sample
                )
            })
            .unwrap_or_default()));
        let clean_path = music_player_core::normalize_windows_path_str(&track.path);
        let folder_path = Path::new(&clean_path)
            .parent()
            .map(|p| music_player_core::normalize_windows_path_str(&p.to_string_lossy()))
            .unwrap_or_default();
        state.set_info_location(ss(clean_path));
        state.set_info_folder(ss(folder_path));
    }

    pub(crate) fn track_to_ui(
        &mut self,
        track: &Track,
        index: i32,
        playing_path: &str,
    ) -> TrackItem {
        self.id_to_path.insert(track.id(), track.path.clone());
        let seed = if !track.album.is_empty() {
            format!(
                "{}:{}",
                if track.album_artist.is_empty() {
                    &track.artist
                } else {
                    &track.album_artist
                },
                &track.album
            )
        } else if !track.artist.is_empty() {
            track.artist.clone()
        } else {
            track.title.clone()
        };
        let slot = gradient_slot(&seed);
        let mark_src = if !track.album.is_empty() {
            &track.album
        } else if !track.artist.is_empty() {
            &track.artist
        } else {
            &track.title
        };
        let added = chrono::DateTime::from_timestamp(track.added_utc.timestamp(), 0)
            .map(|dt| dt.timestamp() as u64)
            .unwrap_or(0);
        let (has_cover, cover) = track
            .artwork_path
            .as_deref()
            .and_then(|path| native_io::artwork_preview(Path::new(path)))
            .map(|image| (true, image))
            .unwrap_or((false, Image::default()));
        TrackItem {
            id: ss(track.id()),
            position: (index - 1).max(0),
            title: ss(&track.title),
            artist: ss(&track.artist),
            album: ss(&track.album),
            album_artist: ss(&track.album_artist),
            genre: ss(&track.genre),
            year: ss(if track.year > 0 {
                track.year.to_string()
            } else {
                String::new()
            }),
            duration: ss(fmt_time(track.duration_ms)),
            added: ss(fmt_added(added)),
            initials: ss(initials(mark_src)),
            badge_bg: badge_color(slot),
            has_cover,
            cover,
            is_favorite: track.favorite,
            rating: track.rating as i32,
            play_count: track.play_count as i32,
            is_playing: track.path.eq_ignore_ascii_case(playing_path),
            unavailable: track.unavailable,
        }
    }

    pub(crate) fn queue_item(
        &mut self,
        track: &Track,
        queue_index: usize,
        is_current: bool,
        playing_path: &str,
    ) -> QueueItem {
        self.id_to_path.insert(track.id(), track.path.clone());
        let seed = if !track.album.is_empty() {
            format!(
                "{}:{}",
                if track.album_artist.is_empty() {
                    &track.artist
                } else {
                    &track.album_artist
                },
                &track.album
            )
        } else if !track.artist.is_empty() {
            track.artist.clone()
        } else {
            track.title.clone()
        };
        let slot = gradient_slot(&seed);
        let mark_src = if !track.album.is_empty() {
            &track.album
        } else if !track.artist.is_empty() {
            &track.artist
        } else {
            &track.title
        };
        let (has_cover, cover) = track
            .artwork_path
            .as_deref()
            .and_then(|path| native_io::artwork_preview(Path::new(path)))
            .map(|image| (true, image))
            .unwrap_or((false, Image::default()));
        QueueItem {
            id: ss(track.id()),
            queue_index: queue_index as i32,
            title: ss(&track.title),
            artist: ss(&track.artist),
            duration: ss(fmt_time(track.duration_ms)),
            initials: ss(initials(mark_src)),
            badge_bg: badge_color(slot),
            has_cover,
            cover,
            is_current,
            unavailable: track.unavailable,
            is_playing: track.path.eq_ignore_ascii_case(playing_path),
        }
    }

    /// Placeholder DTO from the WebUI contract for paths whose library row is gone.
    pub(crate) fn placeholder_item(&mut self, path: &str, playing_path: &str) -> TrackItem {
        let id = music_player_core::track_id_for_path(path);
        self.id_to_path.insert(id.clone(), path.to_string());
        TrackItem {
            id: ss(&id),
            position: 0,
            title: ss(file_stem(path)),
            artist: ss("Unavailable"),
            album: ss(""),
            album_artist: ss(""),
            genre: ss(""),
            year: ss(""),
            duration: ss("0:00"),
            added: ss("Unavailable"),
            initials: ss(initials(&file_stem(path))),
            badge_bg: badge_color(3),
            has_cover: false,
            cover: Image::default(),
            is_favorite: false,
            rating: 0,
            play_count: 0,
            is_playing: path.eq_ignore_ascii_case(playing_path),
            unavailable: true,
        }
    }

    pub(crate) fn publish_queue(&mut self, force: bool) {
        let entries = self.coordinator.queue().entries().to_vec();
        let current_index = self.coordinator.queue().current_index();
        let start = current_index.unwrap_or(0);
        let full_queue_view = {
            let state = self.ui.global::<State>();
            state.get_view() == "Queue"
                || state.get_immersive_open() && state.get_immersive_kind() == "Queue"
        };
        let display_limit = if full_queue_view {
            self.queue_display_limit
        } else {
            30
        };
        let playing_path = self
            .current
            .as_ref()
            .map(|t| t.path.clone())
            .unwrap_or_default();
        let mut items = Vec::new();
        for (offset, path) in entries.iter().skip(start).take(display_limit).enumerate() {
            let is_current = current_index == Some(start + offset);
            let item = match self.resolve_track(path) {
                Some(track) => self.queue_item(&track, start + offset, is_current, &playing_path),
                None => {
                    let id = music_player_core::track_id_for_path(path);
                    self.id_to_path.insert(id.clone(), path.clone());
                    QueueItem {
                        id: ss(&id),
                        queue_index: (start + offset) as i32,
                        title: ss(file_stem(path)),
                        artist: ss("Unavailable"),
                        duration: ss("0:00"),
                        initials: ss(initials(&file_stem(path))),
                        badge_bg: badge_color(3),
                        has_cover: false,
                        cover: Image::default(),
                        is_current,
                        unavailable: true,
                        is_playing: false,
                    }
                }
            };
            items.push(item);
        }
        let upcoming_start = current_index.map(|i| i + 1).unwrap_or(0);
        let mut panel_items = Vec::new();
        for (offset, path) in entries.iter().skip(upcoming_start).take(30).enumerate() {
            let item = match self.resolve_track(path) {
                Some(track) => {
                    self.queue_item(&track, upcoming_start + offset, false, &playing_path)
                }
                None => {
                    let id = music_player_core::track_id_for_path(path);
                    self.id_to_path.insert(id.clone(), path.clone());
                    QueueItem {
                        id: ss(&id),
                        queue_index: (upcoming_start + offset) as i32,
                        title: ss(file_stem(path)),
                        artist: ss("Unavailable"),
                        duration: ss("0:00"),
                        initials: ss(initials(&file_stem(path))),
                        badge_bg: badge_color(3),
                        has_cover: false,
                        cover: Image::default(),
                        is_current: false,
                        unavailable: true,
                        is_playing: false,
                    }
                }
            };
            panel_items.push(item);
        }
        let panel_more = entries.len().saturating_sub(upcoming_start + 30);
        let view_more = if full_queue_view {
            entries.len().saturating_sub(start + display_limit)
        } else {
            0
        };
        let state = self.ui.global::<State>();
        state.set_queue_items(ui_model(items).into());
        state.set_panel_queue_items(ui_model(panel_items).into());
        let upcoming = entries.len().saturating_sub(upcoming_start);
        state.set_queue_count(upcoming as i32);
        state.set_queue_current_index(current_index.map(|index| index as i32).unwrap_or(-1));
        state.set_queue_more_count(view_more as i32);
        state.set_queue_panel_more_count(panel_more as i32);
        let _ = force;
    }

    pub(crate) fn publish_scan(&mut self) {
        let status = self.scan.get_status();
        let state = self.ui.global::<State>();
        state.set_scan_active(status.active);
        state.set_scan_paused(status.paused);
        state.set_scan_cancelling(status.cancelling);
        if status.active && !status.paused {
            if !self.scan_timer.running() {
                let ui_weak = self.ui.as_weak();
                self.scan_timer
                    .start(TimerMode::Repeated, Duration::from_millis(40), move || {
                        if let Some(ui) = ui_weak.upgrade() {
                            let state = ui.global::<State>();
                            if state.get_scan_active() && !state.get_scan_paused() {
                                let next = (state.get_scan_angle() + 9.6) % 360.0;
                                state.set_scan_angle(next);
                            }
                        }
                    });
            }
        } else if !status.active {
            self.scan_timer.stop();
            state.set_scan_angle(0.0);
        }
        if !status.active {
            let stats = self.store.get_library_stats().unwrap_or(LibraryStats {
                total_tracks: 0,
                total_bytes: 0,
            });
            state.set_library_tracks(stats.total_tracks as i32);
            state.set_indexed_library_size(ss(fmt_bytes(stats.total_bytes)));
        }
    }

    pub(crate) fn publish_folder_roots(&mut self, roots: &[String]) {
        let items: Vec<FolderRootItem> = roots
            .iter()
            .map(|r| {
                let trimmed = r.trim_end_matches(['\\', '/']);
                let name = Path::new(trimmed)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .filter(|name| !name.is_empty())
                    .unwrap_or(r);
                let lower_name = name.to_ascii_lowercase();
                let lower_path = r.to_ascii_lowercase();
                let icon = if lower_name.contains("download") || lower_path.contains("download") {
                    "download"
                } else if lower_name == "music" || lower_path.contains("music") {
                    "music"
                } else if Path::new(trimmed).parent().is_none() || trimmed.ends_with(':') {
                    "disc"
                } else {
                    "folder"
                };
                FolderRootItem {
                    name: ss(name),
                    path: ss(r),
                    icon: ss(icon),
                    track_count: self.store.count_tracks_under_root(r).unwrap_or(0) as i32,
                    is_available: Path::new(r).exists(),
                }
            })
            .collect();
        self.ui
            .global::<State>()
            .set_folder_roots(ui_model(items).into());
    }

    pub(crate) fn refresh_playlists(&mut self) {
        self.playlists = self.store.get_playlists().unwrap_or_default();
        let video_extensions = self.video_extensions();
        let smart_specs = [
            ("Most Played", "Songs played most often"),
            ("With Lyrics", "Songs with available lyrics"),
            ("Recently Played", "Your recent listening history"),
        ];
        let mut smart_cards: Vec<PlaylistCardItem> = smart_specs
            .iter()
            .map(|(view, description)| {
                let query = match *view {
                    "Most Played" => TrackQuery {
                        most_played: true,
                        sort: TrackSort::PlayCount,
                        descending: true,
                        page_size: 1,
                        ..TrackQuery::default()
                    },
                    "With Lyrics" => TrackQuery {
                        with_lyrics: true,
                        page_size: 1,
                        ..TrackQuery::default()
                    },
                    _ => TrackQuery {
                        recently_played: true,
                        sort: TrackSort::LastPlayed,
                        descending: true,
                        page_size: 1,
                        ..TrackQuery::default()
                    },
                };
                let count = self
                    .store
                    .query_track_page(&query)
                    .map(|(_, count)| count)
                    .unwrap_or(0);
                PlaylistCardItem {
                    id: ss(*view),
                    name: ss(*view),
                    track_count: count as i32,
                    is_smart: true,
                    gradient: 1,
                    initials: ss(""),
                    description: ss(*description),
                }
            })
            .collect();
        if !video_extensions.is_empty() {
            let count = self
                .store
                .query_track_page(&TrackQuery {
                    extension_filter: Some(video_extensions),
                    page_size: 1,
                    ..TrackQuery::default()
                })
                .map(|(_, count)| count)
                .unwrap_or(0);
            smart_cards.push(PlaylistCardItem {
                id: ss("Videos"),
                name: ss("Videos"),
                track_count: count as i32,
                is_smart: true,
                gradient: 1,
                initials: ss(""),
                description: ss("Video files only"),
            });
        }
        let mut cards = Vec::new();
        for p in &self.playlists {
            let slot = gradient_slot(&p.name);
            cards.push(PlaylistCardItem {
                id: ss(&p.id),
                name: ss(&p.name),
                track_count: p.track_count as i32,
                is_smart: false,
                gradient: slot,
                initials: initials(&p.name).into(),
                description: ss(""),
            });
        }
        let smart_ids: HashSet<_> = self
            .playlists
            .iter()
            .filter(|playlist| {
                self.store
                    .smart_playlist(&playlist.id)
                    .ok()
                    .flatten()
                    .is_some()
            })
            .map(|playlist| playlist.id.clone())
            .collect();
        smart_cards.extend(
            self.playlists
                .iter()
                .filter(|playlist| smart_ids.contains(&playlist.id))
                .map(|playlist| {
                    let total = self
                        .store
                        .get_playlist_entries_page(&playlist.id, None, 0, 1)
                        .map(|(_, total)| total)
                        .unwrap_or(0);
                    PlaylistCardItem {
                        id: ss(&playlist.id),
                        name: ss(&playlist.name),
                        track_count: total as i32,
                        is_smart: true,
                        gradient: 1,
                        initials: ss(""),
                        description: ss("Updates from your rules"),
                    }
                }),
        );
        let cards: Vec<_> = cards
            .into_iter()
            .filter(|card| !smart_ids.contains(card.id.as_str()))
            .collect();
        self.playlists
            .retain(|playlist| !smart_ids.contains(&playlist.id));
        let names: Vec<SharedString> = self.playlists.iter().map(|p| ss(&p.name)).collect();
        let state = self.ui.global::<State>();
        state.set_playlists(ui_model(cards.clone()).into());
        state.set_playlist_rows(ui_model(chunk_playlists(cards)).into());
        state.set_smart_playlists(ui_model(smart_cards).into());
        state.set_playlist_names(ui_model(names).into());
    }

    pub(crate) fn publish_settings_initial(&mut self) {
        self.publish_settings_inner(false);
    }

    pub(crate) fn publish_settings(&mut self) {
        self.publish_settings_inner(true);
    }

    fn publish_settings_inner(&mut self, refresh_devices: bool) {
        use music_player_core::settings::keys as k;
        let s = &self.settings;
        let state = self.ui.global::<State>();
        state.set_transparent_window(s.bool_or(k::TRANSPARENT_WINDOW, false));
        state.set_window_transparency(s.int_or(k::WINDOW_TRANSPARENCY, 0) as i32);
        state.set_mini_player_on_open(s.bool_or("mini-player-on-open", false));
        let (backup_count, backup_bytes) =
            music_player_core::backup_directory_stats(&tag_backups_dir());
        let backup_stats = if backup_count == 0 {
            "No backups stored".to_string()
        } else {
            format!(
                "{} file{} · {}",
                backup_count,
                if backup_count == 1 { "" } else { "s" },
                fmt_bytes(backup_bytes)
            )
        };
        state.set_tag_backup_stats(ss(backup_stats));
        state.set_tag_backup_max_mb_label(ss(format!("{} MB", s.tag_backup_max_mb())));
        drop(state);
        self.publish_appearance();
        let s = &self.settings;
        let state = self.ui.global::<State>();
        state.set_accent_color(ss(s
            .raw(k::ACCENT_COLOR)
            .unwrap_or_else(|| "#b7ff2d".into())));
        let selection_color = s
            .raw(k::SELECTION_COLOR)
            .unwrap_or_else(|| "#b7ff2d".into());
        state.set_selection_color(ss(selection_color.clone()));
        state.set_selection_color_value(parse_hex_color(&selection_color));
        state.set_selection_color_ink(contrasting_ink(&selection_color));
        state.set_selection_color_mode(ss(s
            .raw(k::SELECTION_COLOR_MODE)
            .unwrap_or_else(|| "Theme".into())));
        let library_stats = self.store.get_library_stats().unwrap_or(LibraryStats {
            total_tracks: 0,
            total_bytes: 0,
        });
        state.set_indexed_library_size(ss(fmt_bytes(library_stats.total_bytes)));
        state.set_motion_style(ss(s
            .raw(k::MOTION_STYLE)
            .unwrap_or_else(|| "Subtle".into())));
        state.set_hide_exact_duplicates(s.bool_or(k::HIDE_DUPLICATES, true));
        state.set_autoplay_similar(s.bool_or(k::AUTOPLAY_SIMILAR, true));
        state.set_auto_open_side_panel(s.bool_or(k::AUTO_OPEN_PANEL, true));
        state.set_auto_load_lyrics(s.bool_or(k::AUTO_LOAD_LYRICS, true));
        state.set_lyrics_provider(ss(s
            .raw("lyrics-provider")
            .unwrap_or_else(|| "LRCLIB".into())));
        state.set_lyrics_style(ss(s
            .raw("lyrics-style")
            .unwrap_or_else(|| "Classic".into())));
        state.set_seek_from_lyrics(s.bool_or(k::SEEK_FROM_LYRICS, true));
        state.set_lyrics_embed(self.should_embed_lyrics());
        state.set_show_remaining_time(s.bool_or(k::SHOW_REMAINING_TIME, false));
        state.set_show_list_artwork(s.bool_or(k::SHOW_ARTWORK, true));
        state.set_show_list_artist(s.bool_or(k::SHOW_ARTIST, true));
        state.set_show_list_album(s.bool_or(k::SHOW_ALBUM, true));
        state.set_show_list_added(s.bool_or(k::SHOW_ADDED, true));
        state.set_show_list_year(s.bool_or(k::SHOW_YEAR, false));
        state.set_show_list_duration(s.bool_or(k::SHOW_DURATION, true));
        state.set_show_list_favorite(s.bool_or(k::SHOW_FAVORITE, true));
        state.set_drop_queue_position(ss(s
            .raw(k::DROP_QUEUE_POSITION)
            .unwrap_or_else(|| "Play next".into())));
        state.set_check_updates(s.bool_or(k::CHECK_UPDATES, true));
        state.set_update_tag(ss(s.raw(k::UPDATE_RELEASE_TAG).unwrap_or_default()));
        state.set_update_available(
            s.raw(k::UPDATE_RELEASE_TAG)
                .and_then(|tag| updates::ReleaseVersion::parse(&tag))
                .zip(updates::ReleaseVersion::parse(updates::current_version()))
                .is_some_and(|(available, installed)| available > installed),
        );
        state.set_update_notes(ss(s.raw(k::UPDATE_RELEASE_NOTES).unwrap_or_default()));
        let cached_installer = s
            .raw(k::UPDATE_RELEASE_INSTALLER_URL)
            .filter(|url| updates::is_installer_url(url))
            .unwrap_or_default();
        state.set_update_installer_url(ss(cached_installer));
        state.set_minimize_to_tray(s.bool_or(k::MINIMIZE_TO_TRAY, true));
        state.set_navigation_width(s.int_or(k::NAVIGATION_WIDTH, 232) as i32);
        let navigation_mode = s.raw(k::NAVIGATION_MODE).unwrap_or_else(|| {
            if s.bool_or(k::SIDEBAR_COLLAPSED, false) {
                "Hidden".into()
            } else {
                "Expanded".into()
            }
        });
        state.set_navigation_collapsed(navigation_mode == "Hidden");
        state.set_navigation_icon_only(navigation_mode == "Icons");
        state.set_browse_width(s.int_or(k::BROWSE_WIDTH, 280) as i32);
        state.set_right_panel_width(s.int_or(k::RIGHT_PANEL_WIDTH, 294) as i32);
        state.set_right_panel_open(
            s.raw(k::RIGHT_PANEL_OPEN)
                .map(|v| v != "false")
                .unwrap_or(true),
        );
        state.set_crossfade_label(ss(crossfade_label(s.crossfade_seconds())));
        state.set_replay_gain_mode(ss(s
            .raw(k::REPLAY_GAIN_MODE)
            .unwrap_or_else(|| "Off".into())));
        state.set_gapless_playback(s.bool_or(k::GAPLESS_PLAYBACK, true));
        state.set_seekbar_style(ss(s
            .raw(k::SEEKBAR_STYLE)
            .filter(|value| matches!(value.as_str(), "Standard" | "Wave"))
            .unwrap_or_else(|| "Standard".into())));
        state.set_show_ab_repeat(
            s.raw(k::SHOW_AB_REPEAT)
                .and_then(|value| value.parse::<bool>().ok())
                .unwrap_or(true),
        );
        state.set_show_playback_visualizer(
            s.raw(k::SHOW_PLAYBACK_VISUALIZER)
                .and_then(|value| value.parse::<bool>().ok())
                .unwrap_or(true),
        );
        state.set_eq_preset(ss(s.eq_current()));
        state.set_recent_searches(
            ui_model(s.recent_searches().into_iter().map(ss).collect::<Vec<_>>()).into(),
        );
        self.publish_eq_state(refresh_devices);
        self.publish_exclusions();
        self.publish_navigation();
    }

    pub(crate) fn navigation_order(&self) -> Vec<String> {
        use music_player_core::settings::keys as k;
        let available = [
            "Home",
            "Search",
            "Favorites",
            "Songs",
            "Albums",
            "Artists",
            "Genres",
            "Recently Added",
            "Playlists",
            "Folders",
        ];
        let mut seen = HashSet::new();
        let mut order = vec!["Home".to_string()];
        for view in self.settings.string_list(k::NAVIGATION_ORDER) {
            if view != "Home" && available.contains(&view.as_str()) && seen.insert(view.clone()) {
                order.push(view);
            }
        }
        for view in available.iter().skip(1) {
            if seen.insert((*view).to_string()) {
                order.push((*view).to_string());
            }
        }
        order
    }

    pub(crate) fn publish_navigation(&self) {
        use music_player_core::settings::keys as k;
        let order = self.navigation_order();
        let hidden: HashSet<String> = self
            .settings
            .string_list(k::HIDDEN_PANELS)
            .into_iter()
            .collect();
        let visible: Vec<&str> = order
            .iter()
            .map(String::as_str)
            .filter(|view| !hidden.contains(*view))
            .collect();
        let group = |view: &str| match view {
            "Home" | "Search" | "Favorites" => (0, "DISCOVER"),
            "Songs" | "Albums" | "Artists" | "Genres" | "Recently Added" => (1, "YOUR LIBRARY"),
            _ => (2, "MANAGE"),
        };
        let mut nav_items = Vec::new();
        let mut seen_groups = HashSet::new();
        for view in visible.iter() {
            let (group_index, header) = group(view);
            let section_title = if seen_groups.insert(group_index) {
                header
            } else {
                ""
            };
            nav_items.push(NavEntry {
                view: ss(*view),
                label: ss(*view),
                section_title: ss(section_title),
            });
        }
        let nav_settings: Vec<NavSettingItem> = order
            .iter()
            .enumerate()
            .map(|(index, view)| NavSettingItem {
                view: ss(view),
                hidden: hidden.contains(view),
                can_move_up: index > 1,
                can_move_down: index > 0 && index + 1 < order.len(),
                always_visible: index == 0,
            })
            .collect();
        let state = self.ui.global::<State>();
        state.set_navigation_items(ui_model(nav_items).into());
        state.set_navigation_settings(ui_model(nav_settings).into());
    }

    pub(crate) fn publish_eq_sliders(&self) {
        let bands: Vec<EqBandItem> = EQUALIZER_BANDS
            .iter()
            .zip(self.eq_bands.iter())
            .map(|(f, value)| {
                let label = if *f >= 1000 {
                    format!("{}k", f / 1000)
                } else {
                    f.to_string()
                };
                EqBandItem {
                    label: ss(label),
                    value: *value,
                }
            })
            .collect();
        let state = self.ui.global::<State>();
        state.set_eq_preset(ss(&self.eq_preset));
        state.set_eq_bands(ui_model(bands).into());
        state.set_eq_preamp(self.eq_preamp);
    }

    pub(crate) fn publish_eq(&mut self) {
        self.publish_eq_state(true);
    }

    pub(crate) fn publish_eq_state(&mut self, refresh_devices: bool) {
        let mut presets: Vec<String> = vec!["Off".into(), "Custom".into(), "Normal".into()];
        for p in self.engine.built_in_preset_names() {
            if !presets
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&p))
            {
                presets.push(p);
            }
        }
        for p in self.settings.saved_eq_preset_names() {
            if !presets
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&p))
            {
                presets.push(p);
            }
        }
        let mut devices: Vec<String> = vec!["System default".into()];
        if refresh_devices {
            self.audio_devices = os_shell::audio_output_devices();
        }
        for device in &self.audio_devices {
            devices.push(device.name.clone());
        }
        let stored_id = self
            .settings
            .raw(music_player_core::settings::keys::AUDIO_OUTPUT_DEVICE)
            .unwrap_or_default();
        let mut selected_name = self
            .settings
            .raw(music_player_core::settings::keys::AUDIO_OUTPUT_NAME)
            .unwrap_or_else(|| "System default".into());
        if refresh_devices
            && !stored_id.trim().is_empty()
            && !self
                .audio_devices
                .iter()
                .any(|device| device.id.eq_ignore_ascii_case(&stored_id))
        {
            // The saved endpoint disappeared; fall back exactly like the
            // original AudioSettingsAsync path.
            self.settings
                .set_raw(music_player_core::settings::keys::AUDIO_OUTPUT_DEVICE, "");
            self.settings.set_raw(
                music_player_core::settings::keys::AUDIO_OUTPUT_NAME,
                "System default",
            );
            let _ = self.engine.set_audio_output_device("");
            selected_name = "System default".into();
        }
        self.publish_eq_sliders();
        let state = self.ui.global::<State>();
        state.set_eq_presets(ui_model(presets.into_iter().map(ss).collect::<Vec<_>>()).into());
        state.set_output_devices(ui_model(devices.into_iter().map(ss).collect::<Vec<_>>()).into());
        state.set_output_device(ss(selected_name));
    }

    pub(crate) fn publish_exclusions(&mut self) {
        let enabled = self.settings.extension_enabled();
        let kinds = self.settings.extension_types();
        let mut exts: Vec<String> = music_player_core::AUDIO_EXTENSIONS
            .iter()
            .map(|e| e.to_string())
            .collect();
        for ext in [".mp4", ".m4v", ".mkv", ".avi", ".mov", ".wmv", ".webm"] {
            if !exts.contains(&ext.to_string()) {
                exts.push(ext.to_string());
            }
        }
        for ext in enabled.keys() {
            if !exts.contains(ext) {
                exts.push(ext.clone());
            }
        }
        exts.sort();
        let items: Vec<ExtensionItem> = exts
            .into_iter()
            .map(|e| {
                let kind = kinds.get(&e).cloned().unwrap_or_else(|| {
                    if music_player_core::settings::is_video_extension_default(&e) {
                        "Video".into()
                    } else {
                        "Audio".into()
                    }
                });
                let is_video = kind.eq_ignore_ascii_case("Video");
                let is_enabled = *enabled.get(&e).unwrap_or(&(!is_video));
                ExtensionItem {
                    extension: ss(&e),
                    kind: ss(kind),
                    enabled: is_enabled,
                }
            })
            .collect();
        let mut audio_items = Vec::new();
        let mut video_items = Vec::new();
        for item in &items {
            if item.kind.eq_ignore_ascii_case("Video") {
                video_items.push(item.clone());
            } else {
                audio_items.push(item.clone());
            }
        }
        let audio_all = !audio_items.is_empty() && audio_items.iter().all(|i| i.enabled);
        let video_all = !video_items.is_empty() && video_items.iter().all(|i| i.enabled);
        let ignored: Vec<SharedString> = self
            .settings
            .ignored_directories()
            .into_iter()
            .map(ss)
            .collect();
        let state = self.ui.global::<State>();
        state.set_exclusion_extensions(ui_model(items).into());
        state.set_exclusion_audio_extensions(ui_model(audio_items).into());
        state.set_exclusion_video_extensions(ui_model(video_items).into());
        state.set_exclusion_audio_all_enabled(audio_all);
        state.set_exclusion_video_all_enabled(video_all);
        state.set_ignored_directories(ui_model(ignored).into());
    }

    pub(crate) fn publish_release_history(&self) {
        use music_player_core::settings::keys as k;
        let releases = self
            .settings
            .raw(k::UPDATE_RELEASE_HISTORY)
            .and_then(|json| serde_json::from_str::<Vec<updates::Release>>(&json).ok())
            .unwrap_or_default()
            .into_iter()
            .take(8)
            .map(|release| ReleaseItem {
                tag: ss(release.tag),
                prerelease: release.prerelease,
                url: ss(release.url),
            })
            .collect::<Vec<_>>();
        self.ui
            .global::<State>()
            .set_release_history(ui_model(releases).into());
    }

    pub(crate) fn publish_about(&mut self) {
        let stats = self.store.get_library_stats().unwrap_or(LibraryStats {
            total_tracks: 0,
            total_bytes: 0,
        });
        let rows = vec![
            DetailRowItem {
                label: ss("Version"),
                value: ss(env!("CARGO_PKG_VERSION")),
            },
            DetailRowItem {
                label: "Repository".into(),
                value: ss(updates::REPOSITORY_URL),
            },
            DetailRowItem {
                label: ss("Library"),
                value: ss(self.store.db_path().to_string_lossy()),
            },
            DetailRowItem {
                label: ss("Log folder"),
                value: ss(self.log_folder.to_string_lossy()),
            },
            DetailRowItem {
                label: ss("Indexed tracks"),
                value: ss(stats.total_tracks.to_string()),
            },
        ];
        let components = vec![
            AboutComponentItem {
                name: ss("Slint"),
                description: ss("Native desktop UI toolkit and renderer"),
                version: ss("1.18.1"),
                license: ss("GPL-3.0 / Royalty-Free"),
                source: ss("Slint"),
            },
            AboutComponentItem {
                name: ss("LibVLC"),
                description: ss(
                    "Local media playback engine and codecs included by the Windows package",
                ),
                version: ss("3.0.24"),
                license: ss(
                    "LGPL-2.1-or-later; bundled modules and plugins may carry additional notices",
                ),
                source: ss("VideoLAN VLC"),
            },
            AboutComponentItem {
                name: ss("Lofty"),
                description: ss("Audio metadata reading"),
                version: ss("0.25.5"),
                license: ss("MIT OR Apache-2.0"),
                source: ss("Serial-ATA/lofty-rs"),
            },
            AboutComponentItem {
                name: ss("SQLite"),
                description: ss("Local library database engine"),
                version: ss("Bundled"),
                license: ss("Public domain"),
                source: ss("sqlite.org"),
            },
        ];
        let state = self.ui.global::<State>();
        state.set_about_rows(ui_model(rows).into());
        state.set_about_components(ui_model(components).into());
        self.publish_release_history();
    }

    // ---- View data (port of MainWindow.WebUi.Data.cs query layer) -----------

    pub(crate) fn should_hide_duplicates(&self, view: &str) -> bool {
        let hide_dupes = self
            .settings
            .bool_or(music_player_core::settings::keys::HIDE_DUPLICATES, true);
        hide_dupes
            && matches!(
                view,
                "Songs"
                    | "Search"
                    | "Album"
                    | "Artist"
                    | "Genre"
                    | "Folder"
                    | "Favorites"
                    | "Most Played"
                    | "Recently Played"
                    | "Recently Added"
                    | "With Lyrics"
                    | "Videos"
            )
    }

    pub(crate) fn current_view_all_paths(&self, override_view: Option<&str>) -> Vec<String> {
        let state = self.ui.global::<State>();
        let view = override_view
            .map(|v| v.to_string())
            .unwrap_or_else(|| state.get_view().to_string());
        let search = state.get_view_search().to_string();
        let group_column = state.get_view_group_column().to_string();
        let group_value = state.get_view_group_value().to_string();
        let playlist_id = state.get_view_playlist_id().to_string();
        let sort_name = state.get_view_sort().to_string();
        let descending = state.get_view_descending();
        drop(state);

        if view == "Playlist" && !playlist_id.trim().is_empty() {
            if let Ok(Some(pl)) = self.store.get_playlist(&playlist_id) {
                return pl
                    .paths
                    .into_iter()
                    .filter(|p| music_player_core::cue::playable_exists(p))
                    .collect();
            }
            return Vec::new();
        }
        let video_extensions = self.video_extensions();
        let query = TrackQuery {
            favorites: view == "Favorites",
            most_played: view == "Most Played",
            recently_played: view == "Recently Played",
            with_lyrics: view == "With Lyrics",
            search: if view == "Search" && !search.trim().is_empty() {
                Some(search)
            } else {
                None
            },
            group_column: if matches!(view.as_str(), "Album" | "Artist" | "Genre" | "Folder") {
                Some(group_column)
            } else {
                None
            },
            group_value: if matches!(view.as_str(), "Album" | "Artist" | "Genre" | "Folder") {
                Some(group_value)
            } else {
                None
            },
            extension_filter: if view == "Videos" {
                Some(if video_extensions.is_empty() {
                    vec![".__no_video_files__".into()]
                } else {
                    video_extensions
                })
            } else {
                None
            },
            hide_duplicates: self.should_hide_duplicates(&view),
            sort: song_sort(
                if view == "Search" {
                    "Title"
                } else {
                    &sort_name
                },
                song_sort(&default_sort_for_view(&view).0, TrackSort::Title),
            ),
            descending: view != "Search" && descending,
            offset: 0,
            page_size: 100_000,
            ..TrackQuery::default()
        };
        let Ok((tracks, _)) = self.store.query_track_page(&query) else {
            return self.view_paths.clone();
        };
        tracks
            .into_iter()
            .filter(|t| music_player_core::cue::playable_exists(&t.path))
            .map(|t| t.path)
            .collect()
    }

    pub(crate) fn context_paths_for_track_play(&self, track: &Track) -> Vec<String> {
        let state = self.ui.global::<State>();
        let view = state.get_view().to_string();
        let group_column = state.get_view_group_column().to_string();
        let group_value = state.get_view_group_value().to_string();
        drop(state);

        let hide_dupes = self
            .settings
            .bool_or(music_player_core::settings::keys::HIDE_DUPLICATES, true);

        let query = if view.eq_ignore_ascii_case("Album")
            || group_column.eq_ignore_ascii_case("album")
        {
            let album = if !group_value.trim().is_empty() {
                group_value
            } else {
                track.album.clone()
            };
            if album.trim().is_empty() {
                None
            } else {
                Some(TrackQuery {
                    group_column: Some("album".into()),
                    group_value: Some(album),
                    sort: TrackSort::TrackNumber,
                    descending: false,
                    hide_duplicates: hide_dupes,
                    page_size: 10_000,
                    ..TrackQuery::default()
                })
            }
        } else if view.eq_ignore_ascii_case("Artist") || group_column.eq_ignore_ascii_case("artist")
        {
            let artist = if !group_value.trim().is_empty() {
                group_value
            } else {
                track.artist.clone()
            };
            if artist.trim().is_empty() {
                None
            } else {
                Some(TrackQuery {
                    group_column: Some("artist".into()),
                    group_value: Some(artist),
                    sort: TrackSort::PlayCount,
                    descending: true,
                    hide_duplicates: hide_dupes,
                    page_size: 10_000,
                    ..TrackQuery::default()
                })
            }
        } else if view.eq_ignore_ascii_case("Folder") || group_column.eq_ignore_ascii_case("folder")
        {
            let folder = if !group_value.trim().is_empty() {
                group_value
            } else {
                Path::new(&track.path)
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default()
            };
            if folder.trim().is_empty() {
                None
            } else {
                Some(TrackQuery {
                    group_column: Some("folder".into()),
                    group_value: Some(folder),
                    sort: TrackSort::Title,
                    descending: false,
                    hide_duplicates: hide_dupes,
                    page_size: 10_000,
                    ..TrackQuery::default()
                })
            }
        } else {
            None
        };

        let is_artist_ctx =
            view.eq_ignore_ascii_case("Artist") || group_column.eq_ignore_ascii_case("artist");
        let mut paths = if let Some(q) = query {
            self.store
                .query_track_page(&q)
                .map(|(mut tracks, _)| {
                    if is_artist_ctx {
                        let target_album = track.album.trim();
                        tracks.sort_by(|a, b| {
                            let a_same = !target_album.is_empty()
                                && a.album.eq_ignore_ascii_case(target_album);
                            let b_same = !target_album.is_empty()
                                && b.album.eq_ignore_ascii_case(target_album);
                            b_same
                                .cmp(&a_same)
                                .then_with(|| a.album.to_lowercase().cmp(&b.album.to_lowercase()))
                                .then_with(|| a.track_number.cmp(&b.track_number))
                                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                                .then_with(|| a.path.to_lowercase().cmp(&b.path.to_lowercase()))
                        });
                    }
                    tracks.into_iter().map(|t| t.path).collect()
                })
                .unwrap_or_else(|_| self.current_view_all_paths(None))
        } else {
            self.current_view_all_paths(None)
        };
        if !paths.iter().any(|p| p.eq_ignore_ascii_case(&track.path)) {
            paths.insert(0, track.path.clone());
        }
        paths
    }

    pub(crate) fn publish_listening_profile(&mut self) {
        self.persist_listening_time();
        let state = self.ui.global::<State>();
        state.set_stats_loading(true);
        state.set_stats_error(ss(""));
        let generation = self.query_generation;
        let store = self.store.clone();
        std::thread::spawn(move || {
            let profile = store.listening_profile().map_err(|error| error.to_string());
            let _ = slint::invoke_from_event_loop(move || {
                crate::with_app(|app| {
                    let state = app.ui.global::<State>();
                    if app.query_generation != generation || state.get_view() != "Listening Stats" {
                        return;
                    }
                    state.set_stats_loading(false);
                    let profile = match profile {
                        Ok(profile) => profile,
                        Err(_) => {
                            state.set_stats_error(ss("Could not load listening statistics."));
                            return;
                        }
                    };
                    let minutes = profile.heard_ms / 60_000;
                    let duration = if minutes >= 60 {
                        format!("{} hr {} min", minutes / 60, minutes % 60)
                    } else {
                        format!("{minutes} min")
                    };
                    let ranks = |rows: Vec<(String, u64)>| {
                        let max_plays = rows
                            .iter()
                            .map(|(_, plays)| *plays)
                            .max()
                            .unwrap_or(1)
                            .max(1) as f32;
                        ui_model(
                            rows.into_iter()
                                .map(|(label, plays)| ListeningRankItem {
                                    label: ss(label),
                                    plays: ss(plays.to_string()),
                                    share: plays as f32 / max_plays,
                                })
                                .collect(),
                        )
                    };
                    let top_tracks = ui_model(
                        profile
                            .top_tracks
                            .into_iter()
                            .map(|track| {
                                let id = music_player_core::track_id_for_path(&track.path);
                                app.id_to_path.insert(id.clone(), track.path.clone());
                                let seed = if !track.album.is_empty() {
                                    &track.album
                                } else if !track.artist.is_empty() {
                                    &track.artist
                                } else {
                                    &track.title
                                };
                                let (has_cover, cover) = track
                                    .artwork_path
                                    .as_deref()
                                    .and_then(|path| native_io::artwork_preview(Path::new(path)))
                                    .map(|image| (true, image))
                                    .unwrap_or((false, Image::default()));
                                ListeningTrackItem {
                                    id: ss(id),
                                    title: ss(&track.title),
                                    artist: ss(&track.artist),
                                    album: ss(&track.album),
                                    plays: ss(track.plays.to_string()),
                                    initials: ss(initials(&track.title)),
                                    gradient: gradient_slot(seed) as i32,
                                    has_cover,
                                    cover,
                                }
                            })
                            .collect::<Vec<_>>(),
                    );
                    let mut recent = Vec::<ListeningHistoryItem>::new();
                    let mut recent_details = Vec::<ListeningHistoryItem>::new();
                    let mut recent_indices = HashMap::<String, usize>::new();
                    for entry in profile.recent_plays {
                        let path_key = entry.path.to_lowercase();
                        let id = music_player_core::track_id_for_path(&entry.path);
                        app.id_to_path.insert(id.clone(), entry.path.clone());
                        let timestamp = chrono::DateTime::parse_from_rfc3339(&entry.played_utc)
                            .map(|date| {
                                date.with_timezone(&chrono::Local)
                                    .format("%b %e, %Y · %H:%M")
                                    .to_string()
                            })
                            .unwrap_or(entry.played_utc);
                        let (has_cover, cover) = entry
                            .artwork_path
                            .as_deref()
                            .and_then(|path| native_io::artwork_preview(Path::new(path)))
                            .map(|image| (true, image))
                            .unwrap_or((false, Image::default()));
                        let item = ListeningHistoryItem {
                            id: ss(id),
                            title: ss(&entry.title),
                            artist: ss(&entry.artist),
                            timestamp: ss(timestamp),
                            plays: ss("1"),
                            initials: ss(initials(&entry.title)),
                            gradient: gradient_slot(&entry.title) as i32,
                            has_cover,
                            cover,
                        };
                        recent_details.push(item.clone());
                        if let Some(index) = recent_indices.get(&path_key).copied() {
                            let plays = recent[index].plays.parse::<u64>().unwrap_or(1) + 1;
                            recent[index].plays = ss(plays.to_string());
                        } else {
                            recent_indices.insert(path_key, recent.len());
                            recent.push(item);
                        }
                    }
                    state.set_stats_total_plays(ss(profile.total_plays.to_string()));
                    state.set_stats_listening_time(ss(duration));
                    state.set_stats_tracks_played(ss(profile.tracks_played.to_string()));
                    state.set_stats_tracks(top_tracks.into());
                    state.set_stats_artists(ranks(profile.top_artists).into());
                    state.set_stats_genres(ranks(profile.top_genres).into());
                    state.set_stats_history(ui_model(recent).into());
                    state.set_stats_history_details(ui_model(recent_details).into());
                });
            });
        });
    }

    pub(crate) fn clear_track_rows(&mut self) {
        self.view_paths.clear();
        let state = self.ui.global::<State>();
        state.set_tracks(ui_model(Vec::<TrackItem>::new()).into());
        state.set_tracks_total(0);
        state.set_can_load_more(false);
    }

    pub(crate) fn refresh_view(&mut self) {
        self.advance_query_generation();
        let ui = self.ui.clone_strong();
        let state = ui.global::<State>();
        let view = state.get_view().to_string();
        let search = state.get_view_search().to_string();
        let group_column = state.get_view_group_column().to_string();
        let group_value = state.get_view_group_value().to_string();
        let playlist_id = state.get_view_playlist_id().to_string();
        let sort_name = state.get_view_sort().to_string();
        let descending = state.get_view_descending();
        if view != "Search" {
            state.set_search_results_query(ss(""));
        } else if search != state.get_search_results_query().as_str() {
            self.tracks_offset = 0;
            self.groups_offset = 0;
            self.clear_track_rows();
            state.set_search_song_count(0);
            state.set_search_album_count(0);
            state.set_search_artist_count(0);
            state.set_search_playlist_count(0);
            state.set_search_results_query(ss(&search));
            state.set_search_song_offset(0);
            state.set_search_album_offset(0);
            state.set_search_artist_offset(0);
            state.set_search_playlist_offset(0);
        }
        let search_song_offset = state.get_search_song_offset().max(0) as u32;
        if view == "Search" && search.trim().is_empty() {
            state.set_page_loading(false);
            return;
        }
        drop(state);

        let playing = self
            .current
            .as_ref()
            .map(|t| t.path.clone())
            .unwrap_or_default();
        if view == "Listening Stats" {
            self.publish_listening_profile();
            return;
        }
        if view == "Playlist" {
            self.publish_playlist(&playlist_id, &playing);
            self.ui
                .global::<State>()
                .set_has_roots(!self.settings.library_roots().is_empty());
            return;
        }
        // Only list views own `State.tracks`. Grid, chrome and immersive views
        // used to pay for a 200-row query (and its artwork decodes) on every
        // tab switch even though they never render the result.
        let track_view = matches!(
            view.as_str(),
            "Songs"
                | "Favorites"
                | "Most Played"
                | "Recently Played"
                | "Recently Added"
                | "With Lyrics"
                | "Videos"
                | "Search"
                | "Album"
                | "Artist"
                | "Genre"
                | "Folder"
        );
        if !track_view {
            let total_tracks = if view == "Home" {
                self.store
                    .get_library_stats()
                    .map(|stats| stats.total_tracks)
                    .unwrap_or(0)
            } else {
                0
            };
            if view == "Home" {
                self.publish_home(&playing);
            }
            if matches!(view.as_str(), "Albums" | "Artists" | "Genres" | "Folders") {
                self.publish_groups(&view, &search);
            }
            if view == "Duplicates" && !self.duplicate_fingerprints_ready {
                self.start_duplicate_load();
            }
            let state = self.ui.global::<State>();
            state.set_has_roots(!self.settings.library_roots().is_empty());
            state.set_library_empty(view == "Home" && total_tracks == 0);
            state.set_page_loading(false);
            return;
        }
        let cache_key = format!(
            "{}:{}:{}:{}:{}:{}:{}",
            view, search, group_column, group_value, sort_name, descending, self.tracks_offset
        );
        if view != "Search" {
            if let Some((epoch, cached_items, cached_paths, cached_id_map, cached_total)) =
                self.track_view_cache.get(&cache_key)
            {
                if *epoch == self.library_epoch {
                    self.view_paths = cached_paths.clone();
                    self.id_to_path = cached_id_map.clone();
                    if let Some(current) = &self.current {
                        self.id_to_path.insert(current.id(), current.path.clone());
                        self.id_to_path
                            .insert(current.path.clone(), current.path.clone());
                    }
                    let state = self.ui.global::<State>();
                    state.set_tracks(ui_model(cached_items.clone()).into());
                    state.set_tracks_total(*cached_total as i32);
                    state.set_can_load_more(
                        self.tracks_offset + TRACK_PAGE_SIZE < *cached_total as usize,
                    );
                    state.set_view_title(ss(&view));
                    state.set_view_subtitle(ss(format!(
                        "{} {}",
                        fmt_count(*cached_total as u32),
                        if view == "Videos" { "videos" } else { "tracks" }
                    )));
                    state.set_has_roots(!self.settings.library_roots().is_empty());
                    state.set_library_empty(*cached_total == 0);
                    state.set_page_loading(false);
                    if view == "Home" {
                        self.publish_home(&playing);
                    }
                    return;
                }
            }
        }
        let video_extensions = self.video_extensions();
        let query = TrackQuery {
            favorites: view == "Favorites",
            most_played: view == "Most Played",
            recently_played: view == "Recently Played",
            with_lyrics: view == "With Lyrics",
            search: if view == "Search" && !search.trim().is_empty() {
                Some(search.clone())
            } else {
                None
            },
            group_column: if matches!(view.as_str(), "Album" | "Artist" | "Genre" | "Folder") {
                Some(group_column.clone())
            } else {
                None
            },
            group_value: if matches!(view.as_str(), "Album" | "Artist" | "Genre" | "Folder") {
                Some(group_value.clone())
            } else {
                None
            },
            extension_filter: if view == "Videos" {
                Some(if video_extensions.is_empty() {
                    vec![".__no_video_files__".into()]
                } else {
                    video_extensions
                })
            } else {
                None
            },
            hide_duplicates: self.should_hide_duplicates(&view),
            sort: song_sort(
                if view == "Search" {
                    "Title"
                } else {
                    &sort_name
                },
                if view == "Search" {
                    TrackSort::Title
                } else {
                    song_sort(&default_sort_for_view(&view).0, TrackSort::Title)
                },
            ),
            descending: view != "Search" && descending,
            offset: if view == "Search" {
                search_song_offset
            } else {
                0
            },
            page_size: if view == "Search" {
                40
            } else {
                (self.tracks_offset + TRACK_PAGE_SIZE).min(u32::MAX as usize) as u32
            },
            ..TrackQuery::default()
        };
        let state = self.ui.global::<State>();
        state.set_page_loading(true);
        self.query_dispatcher.dispatch(QueryTask {
            generation: self.query_generation,
            epoch: self.library_epoch,
            payload: QueryPayload::TrackPage {
                query,
                view: view.clone(),
                cache_key,
            },
            store: self.store.clone(),
            ui_weak: self.ui.as_weak(),
        });
        if view == "Search" {
            self.publish_search_counts(&search);
        }

        // Home sections.
        if view == "Home" {
            self.publish_home(&playing);
        }
        if matches!(view.as_str(), "Albums" | "Artists" | "Genres" | "Folders") {
            self.publish_groups(&view, &search);
        }
        if view == "Playlist" {
            self.publish_playlist(&playlist_id, &playing);
        }
        if matches!(view.as_str(), "Album" | "Artist" | "Genre" | "Folder") {
            self.publish_detail_hero(&view, &group_value);
        }
        if view == "Duplicates" && !self.duplicate_fingerprints_ready {
            self.start_duplicate_load();
        }
    }

    pub(crate) fn publish_home(&mut self, playing: &str) {
        let greeting = match chrono::Local::now().hour() {
            5..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        };
        let hide_dupes = self
            .settings
            .bool_or(music_player_core::settings::keys::HIDE_DUPLICATES, true);
        let recent = self
            .store
            .query_track_page(&TrackQuery {
                recently_played: true,
                hide_duplicates: hide_dupes,
                sort: TrackSort::LastPlayed,
                descending: true,
                page_size: 8,
                ..TrackQuery::default()
            })
            .map(|(tracks, _)| tracks)
            .unwrap_or_default();
        let mut quick = self
            .store
            .query_track_page(&TrackQuery {
                favorites: true,
                hide_duplicates: hide_dupes,
                sort: TrackSort::Added,
                descending: true,
                page_size: 8,
                ..TrackQuery::default()
            })
            .map(|(tracks, _)| tracks)
            .unwrap_or_default();
        if quick.is_empty() {
            quick = recent.clone();
        }
        if quick.is_empty() {
            quick = self
                .store
                .query_track_page(&TrackQuery {
                    hide_duplicates: hide_dupes,
                    sort: TrackSort::Added,
                    descending: true,
                    page_size: 8,
                    ..TrackQuery::default()
                })
                .map(|(tracks, _)| tracks)
                .unwrap_or_default();
        }

        let total_tracks = self
            .store
            .get_library_stats()
            .map(|stats| stats.total_tracks)
            .unwrap_or(0);
        let subtitle = if !recent.is_empty() {
            "Pick up where you left off.".to_string()
        } else if total_tracks > 0 {
            format!("{} tracks in your local library", fmt_count(total_tracks))
        } else {
            "Your music library".to_string()
        };
        let quick_items: Vec<TrackItem> = quick
            .iter()
            .take(6)
            .enumerate()
            .map(|(i, track)| self.track_to_ui(track, i as i32 + 1, playing))
            .collect();
        let mut album_seen = HashSet::new();
        let recent_album_items: Vec<HomeCardItem> = recent
            .iter()
            .filter(|track| !track.album.trim().is_empty())
            .filter(|track| {
                album_seen.insert((
                    track.album.clone(),
                    if track.album_artist.trim().is_empty() {
                        track.artist.clone()
                    } else {
                        track.album_artist.clone()
                    },
                ))
            })
            .take(5)
            .map(|track| {
                let title = track.album.trim();
                let artist = if track.album_artist.trim().is_empty() {
                    &track.artist
                } else {
                    &track.album_artist
                };
                let subtitle = if track.year > 0 {
                    format!("{artist} • {}", track.year)
                } else {
                    artist.to_string()
                };
                self.home_track_card(track, title, &subtitle, "album", playing)
            })
            .collect();

        let playlists = self.store.get_playlists().unwrap_or_default();
        let mut library_cards: Vec<HomeCardItem> = Vec::new();
        let (library_title, library_view) = if !playlists.is_empty() {
            library_cards.extend(playlists.iter().take(5).map(|playlist| HomeCardItem {
                id: ss(&playlist.id),
                title: ss(&playlist.name),
                subtitle: ss(format!(
                    "{} song{}",
                    playlist.track_count,
                    if playlist.track_count == 1 { "" } else { "s" }
                )),
                kind: ss("playlist"),
                gradient: gradient_slot(&playlist.name),
                initials: ss(initials(&playlist.name)),
                has_cover: false,
                cover: Image::default(),
            }));
            ("Made from your library", "Playlists")
        } else {
            let (album_groups, _) = self
                .store
                .query_group_page("album", None, 0, 5, hide_dupes)
                .unwrap_or_default();
            if !album_groups.is_empty() {
                library_cards.extend(album_groups.iter().map(|group| self.home_group_card(group)));
                ("Made from your library", "Albums")
            } else if !recent.is_empty() {
                library_cards.extend(recent.iter().take(5).map(|track| {
                    self.home_track_card(track, &track.title, &track.artist, "track", playing)
                }));
                ("Recently played", "Recently Played")
            } else {
                ("Made from your library", "Playlists")
            }
        };

        let state = self.ui.global::<State>();
        state.set_home_greeting(ss(greeting));
        state.set_home_subtitle(ss(subtitle));
        state.set_home_quick_tracks(ui_model(quick_items.clone()).into());
        state.set_home_recent_albums(ui_model(recent_album_items.clone()).into());
        state.set_home_library_cards(ui_model(library_cards.clone()).into());
        state.set_home_quick_rows(ui_model(chunk_home_tracks(quick_items)).into());
        state.set_home_recent_album_rows(ui_model(chunk_home_cards(recent_album_items, 5)).into());
        state.set_home_library_card_rows(ui_model(chunk_home_cards(library_cards, 5)).into());
        state.set_home_library_title(ss(library_title));
        state.set_home_library_view(ss(library_view));
    }

    pub(crate) fn home_track_card(
        &mut self,
        track: &Track,
        title: &str,
        subtitle: &str,
        kind: &str,
        playing: &str,
    ) -> HomeCardItem {
        let item = self.track_to_ui(track, 0, playing);
        HomeCardItem {
            id: item.id,
            title: ss(title),
            subtitle: ss(subtitle),
            kind: ss(kind),
            gradient: gradient_slot(if track.album.is_empty() {
                title
            } else {
                &track.album
            }),
            initials: ss(initials(title)),
            has_cover: item.has_cover,
            cover: item.cover,
        }
    }

    pub(crate) fn home_group_card(&self, group: &music_player_core::LibraryGroup) -> HomeCardItem {
        let item = group_to_ui(group);
        HomeCardItem {
            id: ss(&group.name),
            title: item.name,
            subtitle: item.subtitle,
            kind: ss("album"),
            gradient: item.gradient,
            initials: item.initials,
            has_cover: item.has_cover,
            cover: item.cover,
        }
    }

    fn publish_release_categories(&self) {
        let state = self.ui.global::<State>();
        let matching = |category: &str| {
            self.group_items
                .iter()
                .filter(|item| item.release_category.as_str() == category)
                .cloned()
                .collect::<Vec<_>>()
        };
        state.set_release_albums(ui_model(matching("Albums")).into());
        state.set_release_eps(ui_model(matching("EPs")).into());
        state.set_release_singles(ui_model(matching("Singles")).into());
        state.set_release_unknown(ui_model(matching("Unknown")).into());
    }

    pub(crate) fn publish_groups(&mut self, view: &str, search: &str) {
        let hide_dupes = self
            .settings
            .bool_or(music_player_core::settings::keys::HIDE_DUPLICATES, true);
        let column = match view {
            "Albums" => "album",
            "Artists" => "artist",
            "Genres" => "genre",
            "Folders" => "folder",
            "Search" => "album",
            _ => "album",
        };
        let cache_key = format!("{}:{}:{}", view, search, hide_dupes);
        if self.groups_offset == 0 && view != "Search" {
            if let Some((epoch, cached_items, cached_total)) = self.group_view_cache.get(&cache_key)
            {
                if *epoch == self.library_epoch {
                    self.group_items = cached_items.clone();
                    self.group_total = *cached_total;
                    let rows = chunk_groups(self.group_items.clone());
                    let state = self.ui.global::<State>();
                    state.set_groups(ui_model(self.group_items.clone()).into());
                    state.set_group_rows(ui_model(rows).into());
                    state.set_groups_total(*cached_total as i32);
                    self.publish_release_categories();
                    return;
                }
            }
        }
        let state = self.ui.global::<State>();
        state.set_page_loading(true);
        self.query_dispatcher.dispatch(QueryTask {
            generation: self.query_generation,
            epoch: self.library_epoch,
            payload: QueryPayload::GroupPage {
                column: column.to_string(),
                search: if view == "Search" {
                    Some(search.to_string())
                } else {
                    None
                },
                offset: self.groups_offset as u32,
                limit: 60,
                hide_dupes,
                view: view.to_string(),
                cache_key,
            },
            store: self.store.clone(),
            ui_weak: self.ui.as_weak(),
        });
    }

    pub(crate) fn publish_search_counts(&mut self, search: &str) {
        let hide_dupes = self
            .settings
            .bool_or(music_player_core::settings::keys::HIDE_DUPLICATES, true);
        let state = self.ui.global::<State>();
        let album_offset = state.get_search_album_offset().max(0) as u32;
        let artist_offset = state.get_search_artist_offset().max(0) as u32;
        let mut playlist_offset = state.get_search_playlist_offset().max(0) as usize;
        drop(state);

        let matching_playlists: Vec<PlaylistCardItem> = if search.trim().is_empty() {
            Vec::new()
        } else {
            self.playlists
                .iter()
                .filter(|playlist| {
                    search
                        .split_whitespace()
                        .all(|term| playlist.name.to_lowercase().contains(&term.to_lowercase()))
                })
                .map(|playlist| PlaylistCardItem {
                    id: ss(&playlist.id),
                    name: ss(&playlist.name),
                    track_count: playlist.track_count as i32,
                    is_smart: false,
                    gradient: gradient_slot(&playlist.name),
                    initials: initials(&playlist.name).into(),
                    description: ss(""),
                })
                .collect()
        };
        let playlist_count = matching_playlists.len();
        let playlist_last_offset = if playlist_count > 0 {
            ((playlist_count - 1) / 20) * 20
        } else {
            0
        };
        if playlist_offset > playlist_last_offset {
            playlist_offset = playlist_last_offset;
            self.ui
                .global::<State>()
                .set_search_playlist_offset(playlist_offset as i32);
        }
        let search_playlists = matching_playlists
            .into_iter()
            .skip(playlist_offset)
            .take(20)
            .collect::<Vec<_>>();
        let state = self.ui.global::<State>();
        state.set_search_playlists(ui_model(search_playlists).into());
        state.set_search_playlist_count(playlist_count as i32);

        self.query_dispatcher.dispatch(QueryTask {
            generation: self.query_generation,
            epoch: self.library_epoch,
            payload: QueryPayload::SearchCounts {
                search: search.to_string(),
                album_offset,
                artist_offset,
                hide_dupes,
            },
            store: self.store.clone(),
            ui_weak: self.ui.as_weak(),
        });
    }

    pub(crate) fn publish_playlist(&mut self, playlist_id: &str, playing: &str) {
        let is_smart = self
            .store
            .smart_playlist(playlist_id)
            .ok()
            .flatten()
            .is_some();
        self.ui.global::<State>().set_playlist_is_smart(is_smart);
        self.id_to_path.clear();
        if let Some(current) = &self.current {
            self.id_to_path.insert(current.id(), current.path.clone());
            self.id_to_path
                .insert(current.path.clone(), current.path.clone());
        }
        let Some(playlist) = self.store.get_playlist(playlist_id).ok().flatten() else {
            let state = self.ui.global::<State>();
            state.set_playlist_name(ss("Playlist not found."));
            state.set_playlist_track_total(0);
            state.set_playlist_empty_message(ss("This playlist is empty."));
            state.set_tracks(ui_model(Vec::<TrackItem>::new()).into());
            state.set_tracks_total(0);
            state.set_can_load_more(false);
            state.set_page_loading(false);
            state.set_view_title(ss("Playlist not found."));
            state.set_view_subtitle(ss(""));
            return;
        };
        let search = self.ui.global::<State>().get_view_search().to_string();
        let offset = self.tracks_offset.min(u32::MAX as usize) as u32;
        let page_size = TRACK_PAGE_SIZE.min(u32::MAX as usize) as u32;
        let (entries, total) = self
            .store
            .get_playlist_entries_page(playlist_id, Some(&search), offset, page_size)
            .unwrap_or_default();
        let items: Vec<TrackItem> = entries
            .iter()
            .map(|entry| {
                let mut item = match &entry.track {
                    Some(track) => self.track_to_ui(track, entry.position as i32 + 1, playing),
                    None => self.placeholder_item(&entry.path, playing),
                };
                item.position = entry.position as i32;
                if let Some(track) = &entry.track {
                    self.track_cache.insert(entry.path.clone(), track.clone());
                }
                item
            })
            .collect();
        let state = self.ui.global::<State>();
        state.set_playlist_tracks(ui_model(items.clone()).into());
        state.set_playlist_name(ss(&playlist.name));
        state.set_playlist_track_total(total as i32);
        state.set_playlist_empty_message(ss(if total == 0 && !search.trim().is_empty() {
            "No tracks match this search. Try another title, artist, or album."
        } else if total == 0 {
            "This playlist is empty. Add tracks from your library to get started."
        } else {
            ""
        }));
        state.set_tracks(ui_model(items).into());
        state.set_tracks_total(total as i32);
        state.set_can_load_more(offset as usize + (page_size as usize) < total as usize);
        state.set_view_title(ss(&playlist.name));
        state.set_view_subtitle(ss(format!(
            "{} {}tracks",
            total,
            if search.trim().is_empty() {
                ""
            } else {
                "matching "
            }
        )));
        state.set_page_loading(false);
        self.view_paths = self
            .store
            .get_playlist_paths(playlist_id)
            .unwrap_or_default();
    }

    pub(crate) fn publish_detail_hero(&mut self, view: &str, value: &str) {
        let mut subtitle = String::new();
        let mut cover = Image::default();
        let mut has_cover = false;
        let column = match view {
            "Album" => "album",
            "Artist" => "artist",
            "Genre" => "genre",
            _ => "folder",
        };
        let group_title = if column == "folder" {
            let trimmed = value.trim_end_matches(['\\', '/']);
            Path::new(trimmed)
                .file_name()
                .and_then(|f| f.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(value)
                .to_string()
        } else {
            value.to_string()
        };
        let hide_dupes = self
            .settings
            .bool_or(music_player_core::settings::keys::HIDE_DUPLICATES, true);
        if let Ok((groups, _)) = self
            .store
            .query_group_page(column, Some(value), 0, 10, hide_dupes)
        {
            if let Some(g) = groups.iter().find(|g| g.name.eq_ignore_ascii_case(value)) {
                subtitle = if column == "folder" {
                    format!(
                        "{} · {} track{}",
                        value,
                        g.track_count,
                        if g.track_count == 1 { "" } else { "s" }
                    )
                } else {
                    format!(
                        "{} song{}",
                        g.track_count,
                        if g.track_count == 1 { "" } else { "s" }
                    )
                };
                if let Some(art) = &g.artwork_path {
                    if let Some(image) = native_io::load_artwork_image(Path::new(art)) {
                        cover = image;
                        has_cover = true;
                    }
                }
            } else if column == "folder" {
                subtitle = value.to_string();
            }
        }
        let mut albums = Vec::new();
        let mut albums_have_more = false;
        if column == "artist" {
            if let Ok((groups, total)) =
                self.store
                    .query_group_page("album", Some(value), 0, 30, hide_dupes)
            {
                albums = groups.iter().map(group_to_ui).collect();
                albums_have_more = total > albums.len() as i64;
            }
        }
        self.artist_album_items = albums.clone();
        let state = self.ui.global::<State>();
        state.set_view_group_title(ss(&group_title));
        state.set_hero_subtitle(ss(subtitle));
        state.set_hero_cover(cover);
        state.set_hero_has_cover(has_cover);
        state.set_artist_albums(ui_model(albums).into());
        state.set_artist_albums_have_more(albums_have_more);
    }

    pub(crate) fn load_more_artist_albums(&mut self) {
        let state = self.ui.global::<State>();
        let artist = state.get_view_group_value().to_string();
        if artist.is_empty() || !state.get_artist_albums_have_more() {
            return;
        }
        let offset = self.artist_album_items.len() as u32;
        let hide_dupes = self
            .settings
            .bool_or(music_player_core::settings::keys::HIDE_DUPLICATES, true);
        let Ok((groups, total)) =
            self.store
                .query_group_page("album", Some(&artist), offset, 30, hide_dupes)
        else {
            return;
        };
        self.artist_album_items
            .extend(groups.iter().map(group_to_ui));
        state.set_artist_albums(ui_model(self.artist_album_items.clone()).into());
        state.set_artist_albums_have_more(total > self.artist_album_items.len() as i64);
    }

    pub(crate) fn should_embed_lyrics(&self) -> bool {
        self.settings
            .raw(music_player_core::settings::keys::LYRICS_STORAGE_MODE)
            .map(|v| !v.eq_ignore_ascii_case("sidecar"))
            .unwrap_or(true)
    }

    pub(crate) fn save_lyrics_for_path(&self, path: &str, text: &str, embed: bool) -> bool {
        let cached = self
            .store
            .cache_lyrics(
                path,
                &music_player_core::db::lyrics::CachedLyrics {
                    raw: text.to_string(),
                    source: "user".into(),
                    timed: !music_player_core::lyrics::parse_lyrics(text)
                        .lines
                        .is_empty(),
                    pinned: true,
                },
            )
            .is_ok();
        let stored = if embed {
            let max_bytes = self.settings.tag_backup_max_mb() * 1024 * 1024;
            TagEditor::new(tag_backups_dir())
                .with_max_total_bytes(max_bytes)
                .save(
                    path,
                    &TagEdit {
                        lyrics: Some(text.to_string()),
                        ..TagEdit::default()
                    },
                )
                .is_ok()
        } else {
            false
        };
        let stored = stored || write_sidecar(path, text).is_ok();
        cached || stored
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
        let embedded = if pinned || sidecar_timed {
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

        let (text, source) = if let Some(entry) = cached.as_ref().filter(|entry| entry.pinned) {
            (
                if entry.raw.trim().is_empty() {
                    None
                } else {
                    Some(entry.raw.clone())
                },
                entry.source.as_str(),
            )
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
        if lyrics_removed {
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

        // Preserve explicitly chosen lyrics (including an explicit removal).
        // Timed local or cached lyrics also avoid an unnecessary online lookup.
        if pinned || (self.lyrics_timed && !needs_word_timing_upgrade) {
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
                    if !has_local_lyrics || matched.timed {
                        self.apply_online_lyrics_match(&matched, &track.path, !already_persisted);
                        if !already_persisted {
                            self.lyrics_cache
                                .insert(track.path.clone(), (cached_at, Some(matched), true));
                        }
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
        state.set_lyrics_active_line(-1);
        state.set_lyrics_word_bytes(0);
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
        let active = doc.active_index(position_ms);
        let state = self.ui.global::<State>();
        let word_bytes = if self.active_lyrics_style() == "Word by word" {
            let adjusted = doc.adjusted_position(position_ms);
            active.and_then(|i| doc.lines.get(i)).map_or(0, |line| {
                let leading = line
                    .words
                    .first()
                    .map_or(0, |word| word.text.len() - word.text.trim_start().len());
                line.words
                    .iter()
                    .take_while(|word| word.time_ms <= adjusted)
                    .map(|word| word.text.len())
                    .sum::<usize>()
                    .saturating_sub(leading)
                    .min(line.text.len()) as i32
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
                && (session_only || !self.lyrics_timed)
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
                    if forced || (!self.lyrics_timed && !pinned) {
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

    // ---- Duplicates ---------------------------------------------------------

    pub(crate) fn start_duplicate_load(&mut self) {
        if self.duplicate_prepare_rx.is_some() {
            return;
        }
        if self.duplicate_fingerprints_ready {
            self.load_duplicates(&self.dup_sort.clone(), self.dup_desc, 0);
            return;
        }
        self.ui.global::<State>().set_duplicate_loading(true);
        let store = self.store.clone();
        let (tx, rx) = mpsc::channel();
        self.duplicate_prepare_rx = Some(rx);
        std::thread::spawn(move || {
            let result = store
                .prepare_duplicate_fingerprints()
                .map(|_| ())
                .map_err(|error| error.to_string());
            let _ = tx.send(result);
            let _ = slint::invoke_from_event_loop(|| {
                crate::with_app(|app| {
                    app.poll_duplicate_load();
                });
            });
        });
    }

    pub(crate) fn poll_duplicate_load(&mut self) {
        let Some(rx) = &self.duplicate_prepare_rx else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("duplicate scan stopped unexpectedly".into())
            }
        };
        self.duplicate_prepare_rx = None;
        self.ui.global::<State>().set_duplicate_loading(false);
        match result {
            Ok(()) => {
                self.duplicate_fingerprints_ready = true;
                let sort = self.dup_sort.clone();
                self.load_duplicates(&sort, self.dup_desc, 0);
            }
            Err(error) => {
                LocalAppLog::shared().error("duplicates", "fingerprint failed", Some(&error));
                self.show_notice(
                    "Duplicate groups could not be loaded.",
                    NoticeSeverity::Error,
                );
            }
        }
    }

    pub(crate) fn load_duplicates(&mut self, sort: &str, descending: bool, page: usize) {
        if !self.duplicate_fingerprints_ready && self.duplicate_prepare_rx.is_some() {
            return;
        }
        self.dup_sort = sort.to_string();
        self.dup_desc = descending;
        self.dup_page = page;
        let search = self.ui.global::<State>().get_view_search().to_string();
        let state = self.ui.global::<State>();
        state.set_duplicate_loading(true);

        self.query_dispatcher.dispatch(QueryTask {
            generation: self.query_generation,
            epoch: self.library_epoch,
            payload: QueryPayload::Duplicates {
                recordings: self.ui.global::<State>().get_duplicate_recordings_mode(),
                sort: sort.to_string(),
                descending,
                search,
                page,
                page_size: 100,
            },
            store: self.store.clone(),
            ui_weak: self.ui.as_weak(),
        });
    }

    pub(crate) fn on_query_completed(&mut self, generation: u64, epoch: u64, result: QueryResult) {
        if generation != self.query_generation || epoch != self.library_epoch {
            // Superseded by newer navigation or search, or invalidated by library scan
            return;
        }
        match result {
            QueryResult::TrackPage {
                view,
                cache_key,
                result,
            } => {
                if !self
                    .ui
                    .global::<State>()
                    .get_view()
                    .as_str()
                    .eq_ignore_ascii_case(&view)
                {
                    return;
                }
                let (query_offset, tracks, total) = match result {
                    Ok(page) => page,
                    Err(error) => {
                        self.ui.global::<State>().set_page_loading(false);
                        LocalAppLog::shared().error(
                            "library-query",
                            &format!("Could not load tracks for {view}."),
                            Some(&error),
                        );
                        self.show_notice("Could not refresh tracks.", NoticeSeverity::Warning);
                        return;
                    }
                };
                let playing = self
                    .current
                    .as_ref()
                    .map(|t| t.path.clone())
                    .unwrap_or_default();
                let items: Vec<TrackItem> = tracks
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        self.track_to_ui(t, (i + 1 + query_offset as usize) as i32, &playing)
                    })
                    .collect();
                self.view_paths = tracks.iter().map(|t| t.path.clone()).collect();
                self.id_to_path.clear();
                if let Some(current) = &self.current {
                    self.id_to_path.insert(current.id(), current.path.clone());
                    self.id_to_path
                        .insert(current.path.clone(), current.path.clone());
                }
                for t in &tracks {
                    self.id_to_path.insert(t.id(), t.path.clone());
                    self.id_to_path.insert(t.path.clone(), t.path.clone());
                    self.track_cache.insert(t.path.clone(), t.clone());
                }

                let state = self.ui.global::<State>();
                state.set_tracks(ui_model(items.clone()).into());
                state.set_tracks_total(total as i32);
                if view == "Search" {
                    state.set_search_song_count(total as i32);
                    state.set_search_song_offset(query_offset as i32);
                }
                state.set_can_load_more(
                    view != "Search" && self.tracks_offset + TRACK_PAGE_SIZE < total as usize,
                );
                state.set_view_title(ss(&view));
                state.set_view_subtitle(ss(format!(
                    "{} {}",
                    fmt_count(total as u32),
                    if view == "Videos" { "videos" } else { "tracks" }
                )));
                state.set_has_roots(!self.settings.library_roots().is_empty());
                state.set_library_empty(view == "Home" && total == 0);
                if view != "Search" {
                    state.set_page_loading(false);
                }

                if view != "Search" {
                    if self.track_view_cache.len() >= 32 { self.track_view_cache.clear(); }
                    self.track_view_cache.insert(
                        cache_key,
                        (
                            self.library_epoch,
                            items,
                            self.view_paths.clone(),
                            self.id_to_path.clone(),
                            total,
                        ),
                    );
                }
            }
            QueryResult::GroupPage {
                view,
                cache_key,
                groups,
                categories,
                total,
            } => {
                self.group_total = total;
                let items: Vec<GroupItem> = groups
                    .iter()
                    .enumerate()
                    .map(|(index, group)| {
                        let mut item = group_to_ui(group);
                        if let Some(category) = categories.get(index) {
                            item.release_category = ss(category);
                        }
                        item
                    })
                    .collect();
                if self.groups_offset == 0 {
                    self.group_items.clear();
                }
                self.group_items.extend(items);
                if self.groups_offset == 0 && view != "Search" {
                    if self.group_view_cache.len() >= 32 { self.group_view_cache.clear(); }
                    self.group_view_cache.insert(
                        cache_key,
                        (self.library_epoch, self.group_items.clone(), total),
                    );
                }
                let rows = chunk_groups(self.group_items.clone());
                let state = self.ui.global::<State>();
                state.set_groups(ui_model(self.group_items.clone()).into());
                state.set_group_rows(ui_model(rows).into());
                state.set_groups_total(total as i32);
                state.set_page_loading(false);
                self.publish_release_categories();
            }
            QueryResult::SearchCounts {
                album_groups,
                albums,
                artist_groups,
                artists,
            } => {
                let state = self.ui.global::<State>();
                state.set_search_albums(
                    ui_model(album_groups.iter().map(group_to_ui).collect::<Vec<_>>()).into(),
                );
                state.set_search_artists(
                    ui_model(artist_groups.iter().map(group_to_ui).collect::<Vec<_>>()).into(),
                );
                state.set_search_album_count(albums as i32);
                state.set_search_artist_count(artists as i32);
                state.set_page_loading(false);
            }
            QueryResult::Duplicates {
                groups,
                total,
                page,
                pages,
                sort,
                descending,
            } => {
                let playing = self
                    .current
                    .as_ref()
                    .map(|t| t.path.clone())
                    .unwrap_or_default();
                let items: Vec<DuplicateItem> = groups
                    .iter()
                    .map(|g| self.duplicate_to_ui(g, &playing))
                    .collect();
                let state = self.ui.global::<State>();
                state.set_duplicates(ui_model(items).into());
                state.set_duplicates_total(total as i32);
                state.set_duplicates_page(page as i32);
                state.set_duplicates_pages(pages as i32);
                state.set_duplicates_sort(ss(&sort));
                state.set_duplicates_descending(descending);
                state.set_duplicate_loading(false);
            }
        }
    }

    pub(crate) fn duplicate_to_ui(
        &mut self,
        group: &ExactDuplicateGroup,
        _playing: &str,
    ) -> DuplicateItem {
        let id = group.representative.id();
        self.id_to_path
            .insert(id.clone(), group.representative.path.clone());
        DuplicateItem {
            title: ss(&group.representative.title),
            artist: ss(&group.representative.artist),
            copies: group.copy_count as i32,
            locations: ss(format!("{} copies", group.copy_count)),
            first_id: ss(id),
        }
    }

    pub(crate) fn open_duplicate_files(&mut self, id: &str) {
        let Some(path) = self.id_to_path.get(id).cloned() else {
            return;
        };
        let recordings = self.ui.global::<State>().get_duplicate_recordings_mode();
        let store = self.store.clone();
        let generation = self.query_generation;
        std::thread::spawn(move || {
            let files = if recordings {
                store
                    .get_track(&path)
                    .ok()
                    .flatten()
                    .and_then(|track| store.get_recording_candidates(&track).ok())
            } else {
                store
                    .get_duplicate_groups(0, 10000)
                    .ok()
                    .and_then(|groups| {
                        groups
                            .into_iter()
                            .find(|group| group.representative.path == path)
                    })
                    .and_then(|group| store.get_duplicate_tracks(&group.sha256).ok())
            };
            let ranked = files.map(music_player_core::duplicates::review::review);
            let _ = slint::invoke_from_event_loop(move || {
                crate::with_app(|app| {
                    let state = app.ui.global::<State>();
                    if app.query_generation != generation
                        || state.get_view() != "Duplicates"
                        || state.get_duplicate_recordings_mode() != recordings
                    {
                        return;
                    }
                    let Some(ranked) = ranked else {
                        app.show_notice(
                            "Could not load the duplicate files.",
                            NoticeSeverity::Warning,
                        );
                        return;
                    };
                    let copies: Vec<_> = ranked
                        .into_iter()
                        .map(|copy| ReviewedCopyItem {
                            path: ss(copy.path),
                            details: ss(copy.details),
                        })
                        .collect();
                    state.set_duplicate_locations_total(copies.len() as i32);
                    state.set_duplicate_reviewed_copies(ui_model(copies).into());
                    app.open_modal("duplicate-locations");
                });
            });
        });
    }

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
