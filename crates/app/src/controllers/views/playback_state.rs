use super::fmt_right_time;
use crate::*;



impl App {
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

}
