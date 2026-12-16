use crate::*;

const GAPLESS_EDGE_FADE_MS: u64 = 40;

thread_local! {
    static LAST_AUTO_DJ_REFILL_ATTEMPT: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

impl App {
    // ---- Startup (port of MainWindow.LibraryScan.StartStartupScanAsync) ---

    pub(crate) fn startup(&mut self) {
        self.started = true;
        LocalAppLog::shared().info(
            "startup",
            &format!(
                "Music Player starting (version {}, process {}, {} / {}).",
                env!("CARGO_PKG_VERSION"),
                std::process::id(),
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
        );
        music_player_core::clean_stale_temp_files(&tag_backups_dir());
        self.publish_settings_initial();
        self.load_roots();
        if self.current.is_none() {
            self.restore_session();
        }
        self.restore_view_context();
        self.refresh_view();
        self.publish_playback();
        self.publish_queue(true);
        self.publish_scan();
    }

    pub(crate) fn ensure_audio_engine_ready(&mut self) {
        if !self.deferred_audio_pending {
            return;
        }
        self.deferred_audio_pending = false;
        if let Some(handle) = self.vlc_prep.take() {
            let prepared = handle.join().ok().flatten();
            self.engine.attach_prepared_vlc(prepared);
        }
        let _ = self.engine.set_volume(self.volume);
        if let Err(error) = self.engine.set_replay_gain_mode(
            &self
                .settings
                .raw(music_player_core::settings::keys::REPLAY_GAIN_MODE)
                .unwrap_or_else(|| "Off".into()),
        ) {
            LocalAppLog::shared().warning(
                "audio-engine",
                &format!("Could not apply the saved ReplayGain mode: {error}"),
            );
        }
        let video_exts = self.all_video_extensions();
        self.engine.set_video_extensions(&video_exts);

        let selected_device = self
            .settings
            .raw(music_player_core::settings::keys::AUDIO_OUTPUT_DEVICE)
            .unwrap_or_default();
        if !selected_device.trim().is_empty() {
            let direct_sound =
                os_shell::direct_sound_device_id(&selected_device).unwrap_or_default();
            let _ = self.engine.set_audio_output_device(&direct_sound);
        }
        self.apply_equalizer();
    }

    pub(crate) fn cycle_repeat(&mut self) {
        self.cancel_crossfade();
        self.coordinator.queue_mut().cycle_repeat_mode();
        self.publish_playback();
        self.save_session();
    }

    pub(crate) fn toggle_mini_player(&mut self) {
        use slint::winit_030::{winit::window::WindowLevel, WinitWindowAccessor};

        let state = self.ui.global::<State>();
        let mini = !state.get_mini_player_mode();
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
        if mini {
            native_io::save_window_placement(hwnd, &self.store);
        } else {
            native_io::save_mini_window_placement(hwnd, &self.store);
        }
        if !mini {
            self.ui.set_full_player_enabled(true);
        }
        state.set_mini_player_mode(mini);
        drop(state);

        if mini {
            self.ui.window().with_winit_window(|window| {
                window.set_maximized(false);
            });
        }
        // Apply the matching native frame before restoring the saved client
        // rectangle, so Winit doesn't repaint once with the mini-player frame.
        self.sync_window_mode();
        let size = if mini {
            (
                self.settings
                    .int_or("mini-window-width", 296)
                    .clamp(280, 640) as u32,
                self.settings
                    .int_or("mini-window-height", 352)
                    .clamp(332, 720) as u32,
            )
        } else {
            (
                self.settings.int_or("window-width", 1120).clamp(720, 1920) as u32,
                self.settings.int_or("window-height", 700).clamp(500, 1200) as u32,
            )
        };
        self.ui
            .window()
            .set_size(slint::LogicalSize::new(size.0 as f32, size.1 as f32));
        if mini {
            native_io::restore_mini_window_placement(hwnd, &self.store);
        } else {
            let _ = native_io::restore_window_placement(hwnd, &self.store);
        }
        self.ui.window().with_winit_window(|window| {
            window.set_window_level(if mini {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            });
        });
        self.publish_appearance();

        slint::Timer::single_shot(Duration::from_millis(35), || {
            crate::with_app(|app| app.settle_mini_window_mode());
        });

        if !mini && !self.started {
            self.startup();
            self.complete_deferred_startup();
        }
    }

    pub(crate) fn complete_deferred_startup(&mut self) {
        self.ensure_audio_engine_ready();
        if let Some((track, pos_ms)) = self.pending_session_resume.take() {
            let still_current = self
                .current
                .as_ref()
                .map(|c| c.path.eq_ignore_ascii_case(&track.path))
                .unwrap_or(false);
            if still_current
                && !self.is_video_path(&track.path)
                && self.engine.play_track(&track.path).is_ok()
            {
                let _ = self.engine.pause();
                let _ = self.engine.seek(pos_ms);
            }
        }
        self.publish_eq_state(true);
        self.refresh_playlists();
        self.clear_stale_artwork();
        self.publish_about();
        self.publish_playback();
        self.publish_appearance();
        {
            let max_bytes = self.settings.tag_backup_max_mb() * 1024 * 1024;
            std::thread::spawn(move || {
                let removed = music_player_core::prune_backup_directory_to_bytes(
                    &tag_backups_dir(),
                    max_bytes,
                );
                if removed > 0 {
                    let _ = slint::invoke_from_event_loop(|| {
                        crate::with_app(|app| {
                            if app.ui.global::<State>().get_view() == "Settings" {
                                app.publish_settings();
                            }
                        });
                    });
                }
            });
        }
        if self.startup_scan_deferred {
            self.startup_scan_deferred = false;
            self.startup_scan();
            self.check_updates_if_enabled();
        }
    }

    /// Restores missing artwork cache files for indexed tracks without
    /// destructively nulling out database references. This eliminates the race
    /// condition where nulling database references causes background pruning to
    /// delete newly re-extracted artwork.
    pub(crate) fn clear_stale_artwork(&mut self) {
        let store = self.store.clone();
        let cache = artwork_cache_dir();
        let verify_embedded =
            self.settings.raw("artwork-embedded-verified-v1").as_deref() != Some("true");
        let (tx, rx) = mpsc::channel();
        self.artwork_repair_rx = Some(rx);
        let video_exts: HashSet<String> = self
            .all_video_extensions()
            .into_iter()
            .map(|e| e.to_ascii_lowercase())
            .collect();
        std::thread::spawn(move || {
            let _guard = music_player_core::ArtworkOperationGuard::new();
            let engine = music_player_core::HybridMetadataEngine::new();
            let mut repaired = 0usize;
            let is_video_ext = |p: &str| {
                Path::new(p)
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| {
                        let dotted = format!(".{}", e.to_ascii_lowercase());
                        video_exts.contains(&dotted)
                            || music_player_core::settings::is_video_extension_default(&dotted)
                    })
                    .unwrap_or(false)
            };

            // One-time cleanup: clear any track artwork_path entries that were
            // inherited from other tracks (e.g. "Unknown Album" / shared folders)
            // when the file itself embeds no artwork or embeds a different cover.
            // Preserve valid video thumbnails since video containers don't always carry tags.
            if verify_embedded {
                if let Ok(existing) = store.tracks_with_artwork() {
                    let mut to_clear: Vec<String> = Vec::new();
                    let mut to_fix: Vec<(String, String)> = Vec::new();
                    for (path, recorded) in existing {
                        if !Path::new(&path).is_file() {
                            continue;
                        }
                        if is_video_ext(&path) && Path::new(&recorded).is_file() {
                            continue;
                        }
                        if let Ok(tags) = engine.read_metadata(Path::new(&path), Some(&cache)) {
                            match tags.artwork_path {
                                None => {
                                    if !is_video_ext(&path) {
                                        to_clear.push(path);
                                    }
                                }
                                Some(real) if !real.eq_ignore_ascii_case(&recorded) => {
                                    to_fix.push((path, real));
                                }
                                _ => {}
                            }
                        }
                    }
                    if !to_clear.is_empty() {
                        if let Ok(cleared) = store.clear_track_artworks(&to_clear) {
                            repaired += cleared;
                        }
                    }
                    if !to_fix.is_empty() {
                        if let Ok(fixed) = store.set_track_artworks(&to_fix) {
                            repaired += fixed;
                        }
                    }
                }
                let _ = store.set_setting("artwork-embedded-verified-v1", "true");
            }

            let refs = match store.artwork_refs() {
                Ok(refs) => refs,
                Err(_) => {
                    let _ = tx.send(repaired);
                    if repaired > 0 {
                        let _ = slint::invoke_from_event_loop(|| {
                            crate::with_app(|app| {
                                app.poll_artwork_repair();
                            });
                        });
                    }
                    return;
                }
            };
            let missing: Vec<String> = refs
                .into_iter()
                .filter(|path| !Path::new(path).is_file())
                .collect();
            let mut repair_paths = Vec::new();
            if !missing.is_empty() {
                let affected = store.tracks_with_artwork_refs(&missing).unwrap_or_default();
                repair_paths.extend(affected);
            }
            if let Ok(paths) = store.tracks_missing_artwork() {
                repair_paths.extend(paths);
            }
            if repair_paths.is_empty() {
                let _ = tx.send(repaired);
                if repaired > 0 {
                    let _ = slint::invoke_from_event_loop(|| {
                        crate::with_app(|app| {
                            app.poll_artwork_repair();
                        });
                    });
                }
                return;
            }

            let mut seen = HashSet::new();
            repair_paths.retain(|path| seen.insert(path.to_lowercase()));
            let mut batch: Vec<(String, String)> = Vec::with_capacity(64);
            for path in repair_paths {
                if !Path::new(&path).is_file() {
                    continue;
                }
                let tags = engine
                    .read_metadata(Path::new(&path), Some(&cache))
                    .unwrap_or_default();
                let mut artwork = tags.artwork_path;
                if artwork.is_none() && is_video_ext(&path) {
                    artwork = crate::native_io::extract_video_thumbnail(Path::new(&path), &cache);
                }
                if let Some(artwork) = artwork {
                    batch.push((path, artwork));
                    if batch.len() >= 64 {
                        if let Ok(count) = store.set_track_artworks(&batch) {
                            repaired += count;
                        }
                        batch.clear();
                    }
                }
            }
            if !batch.is_empty() {
                if let Ok(count) = store.set_track_artworks(&batch) {
                    repaired += count;
                }
            }
            let _ = tx.send(repaired);
            let _ = slint::invoke_from_event_loop(|| {
                crate::with_app(|app| {
                    app.poll_artwork_repair();
                });
            });
        });
    }

    pub(crate) fn poll_artwork_repair(&mut self) {
        let Some(rx) = &self.artwork_repair_rx else {
            return;
        };
        let Ok(repaired) = rx.try_recv() else {
            return;
        };
        self.artwork_repair_rx = None;
        if repaired > 0 {
            LocalAppLog::shared().info(
                "artwork-cache",
                &format!(
                    "Re-extracted artwork for {} track{}",
                    repaired,
                    if repaired == 1 { "" } else { "s" }
                ),
            );
        }
        if let Some(current) = self.current.clone() {
            if let Ok(Some(track)) = self.store.get_track(&current.path) {
                if track.artwork_path != current.artwork_path {
                    self.update_current_track(&track);
                }
            }
        }
        // Cached Track rows still carry the old (missing) artwork paths; drop
        // them so the queue and every future view resolve the repaired rows.
        self.track_cache.clear();
        self.invalidate_view_caches();
        self.refresh_view();
        self.publish_queue(false);
    }

    /// Applies background-decoded artwork. Only the currently visible view is
    /// rebuilt, and only when at least one new image landed. Debounced without
    /// ever dropping pending frames so visible track covers always appear.
    pub(crate) fn poll_artwork_images(&mut self) {
        if self.last_artwork_refresh.elapsed() < Duration::from_millis(120) {
            if !self.artwork_refresh_pending {
                self.artwork_refresh_pending = true;
                Timer::single_shot(Duration::from_millis(120), || {
                    crate::with_app(|app| {
                        app.artwork_refresh_pending = false;
                        app.poll_artwork_images();
                    });
                });
            }
            return;
        }
        let available = native_io::poll_artwork_images();
        if available.is_empty() {
            return;
        }
        self.last_artwork_refresh = Instant::now();
        self.invalidate_view_caches();
        self.publish_queue(false);
        self.refresh_view();
    }

    #[cfg(windows)]
    pub(crate) fn sync_titlebar_theme(
        &self,
        hwnd: isize,
        light: bool,
        custom_color: Option<(u8, u8, u8)>,
    ) {
        #[repr(C)]
        struct DwmMargins {
            cx_left_width: i32,
            cx_right_width: i32,
            cy_top_height: i32,
            cy_bottom_height: i32,
        }
        #[link(name = "dwmapi")]
        extern "system" {
            fn DwmExtendFrameIntoClientArea(hwnd: isize, p_mar_inset: *const DwmMargins) -> i32;
        }

        let dark_mode: u32 = if custom_color.is_some() || !light {
            1
        } else {
            0
        };
        let transparent_backdrop = self
            .settings
            .bool_or(music_player_core::settings::keys::TRANSPARENT_WINDOW, false)
            && !self.ui.global::<State>().get_immersive_player_open();
        let caption_color: u32 = if transparent_backdrop {
            // DWMWA_COLOR_NONE omits Windows 11's extra solid caption fill so
            // Desktop Acrylic renders seamlessly across titlebar and client area.
            0xFFFFFFFE
        } else if let Some((r, g, b)) = custom_color {
            ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
        } else if light {
            0x00E6EAE7
        } else {
            0x00090A09
        };
        const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
        const DWMWCP_ROUND: u32 = 2;
        const DWMWA_TEXT_COLOR: u32 = 36;
        const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
        const DWMSBT_NONE: u32 = 1;
        const DWMSBT_TRANSIENTWINDOW: u32 = 3; // Win11 Desktop Acrylic blur
        let text_color: u32 = if dark_mode == 1 {
            0x00F6F8F7
        } else {
            0x00191D19
        };
        let backdrop_type: u32 = if transparent_backdrop {
            DWMSBT_TRANSIENTWINDOW
        } else {
            DWMSBT_NONE
        };
        let margins = if transparent_backdrop {
            DwmMargins {
                cx_left_width: -1,
                cx_right_width: -1,
                cy_top_height: -1,
                cy_bottom_height: -1,
            }
        } else {
            DwmMargins {
                cx_left_width: 0,
                cx_right_width: 0,
                cy_top_height: 0,
                cy_bottom_height: 0,
            }
        };
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &DWMWCP_ROUND as *const u32 as *const std::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_mode as *const u32 as *const std::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &backdrop_type as *const u32 as *const std::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_CAPTION_COLOR,
                &caption_color as *const u32 as *const std::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_TEXT_COLOR,
                &text_color as *const u32 as *const std::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }

    #[cfg(not(windows))]
    pub(crate) fn sync_titlebar_theme(
        &self,
        _hwnd: isize,
        _light: bool,
        _custom_color: Option<(u8, u8, u8)>,
    ) {
    }

    // ---- The 250 ms clock (port of MainWindow.Playback.Clock_Tick) ---------

    pub(crate) fn tick(&mut self) {
        // Startup runs from the first clock tick, after the window has painted.
        // Doing it before `ui.run()` blocked the first frame behind artwork
        // decoding and library queries.
        if !self.started && !self.ui.global::<State>().get_mini_player_mode() {
            self.started = true;
            self.startup();
        }
        self.attach_os();
        if self
            .sleep_deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.sleep_deadline = None;
            self.sleep_end_of_track = false;
            self.cancel_crossfade();
            let current = self.current.clone();
            let result = self.coordinator.pause(current.as_ref());
            self.apply_result(result);
            let _ = self.engine.pause();
            let _ = self.engine.take_end_reached();
            let state = self.ui.global::<State>();
            state.set_sleep_timer_choice(ss("Off"));
            state.set_sleep_timer_remaining(ss(""));
            self.publish_playback();
            self.show_notice(
                "Sleep timer paused playback.",
                NoticeSeverity::Informational,
            );
        } else if let Some(deadline) = self.sleep_deadline {
            let secs = deadline.saturating_duration_since(Instant::now()).as_secs();
            let label = if secs >= 60 {
                format!("{}m", (secs + 59) / 60)
            } else {
                format!("{secs}s")
            };
            let state = self.ui.global::<State>();
            if state.get_sleep_timer_remaining().as_str() != label {
                state.set_sleep_timer_remaining(ss(label));
            }
        } else if self.sleep_end_of_track {
            let state = self.ui.global::<State>();
            if state.get_sleep_timer_remaining().as_str() != "End" {
                state.set_sleep_timer_remaining(ss("End"));
            }
        } else {
            let state = self.ui.global::<State>();
            if !state.get_sleep_timer_remaining().is_empty() {
                state.set_sleep_timer_remaining(ss(""));
            }
        }

        if self.ui.global::<State>().get_view() == "Home" {
            let state = self.ui.global::<State>();
            let greeting = Self::home_greeting();
            if state.get_home_greeting() != greeting {
                state.set_home_greeting(ss(greeting));
            }
        }

        // Search debouncing (150 ms).
        if let Some((when, query)) = self.search_debounce.clone() {
            if Instant::now() >= when {
                self.search_debounce = None;
                if self.ui.global::<State>().get_view().as_str() == "Search" {
                    self.set_view("Search", &query, "", "");
                }
            }
        }

        // Scan outcome dismissal after 8s (matching C# MainWindow.WebUi.Events.cs).
        if let Some(t) = self.scan_outcome_time {
            if t.elapsed() >= Duration::from_secs(8) {
                self.scan_outcome_time = None;
                self.ui.global::<State>().set_scan_outcome(ss(""));
                self.ui.global::<State>().set_scan_details_open(false);
            }
        }

        // Secondary-instance activation files.
        let activations = os::poll_activations();
        if !activations.is_empty() {
            let _ = self.ui.show();
            if let Ok(handle) = self.ui.window().window_handle().window_handle() {
                if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                    os::restore_window(win32.hwnd.get());
                }
            }
        }
        for payload in activations {
            if payload.verb == "addtoqueue" {
                self.add_external_files_to_queue(&payload.paths);
            } else if payload.verb == "createplaylist" {
                self.create_playlist_with_external_files(&payload.paths);
            } else {
                self.play_external_files(&payload.paths);
            }
        }
        if self.crossfade_in_progress {
            self.poll_crossfade();
        } else {
            self.engine.reconcile_start_volume();
        }
        let mut position = self.engine.position_ms().max(0);
        let duration = self.engine.duration_ms().max(0);

        // A–B repeat: seek back to A once position reaches B.
        if self.engine.is_playing() {
            if let (Some(a), Some(b)) = (
                self.coordinator.queue().repeat_a_ms(),
                self.coordinator.queue().repeat_b_ms(),
            ) {
                if position >= b {
                    let _ = self.engine.seek(a);
                    position = self.engine.position_ms().max(0);
                }
            }
        }

        // A track counts as a play once half of it has been heard (silent background update).
        if let Some(track) = self.current.clone() {
            let before = self.listening.heard_milliseconds();
            let counted = self.listening.observe(
                true,
                self.engine.is_playing(),
                position as i64,
                duration as i64,
            );
            self.pending_listening_ms +=
                self.listening.heard_milliseconds().saturating_sub(before) as u64;
            if self.pending_listening_ms >= 15_000 {
                self.persist_listening_time();
            }
            if counted {
                let _ = self.store.record_play(&track.path);
                self.invalidate_view_caches();
                if self.ui.global::<State>().get_view() == "Listening Stats" {
                    self.publish_listening_profile();
                }
            }
        }

        // Native end-of-track event (port of Playback_TrackEnded).
        if self.engine.take_end_reached() {
            if self.sleep_end_of_track {
                self.sleep_end_of_track = false;
                self.cancel_crossfade();
                let current = self.current.clone();
                let result = self.coordinator.pause(current.as_ref());
                self.apply_result(result);
                let _ = self.engine.pause();
                let state = self.ui.global::<State>();
                state.set_sleep_timer_choice(ss("Off"));
                state.set_sleep_timer_remaining(ss(""));
                self.publish_playback();
                self.show_notice(
                    "Sleep timer paused playback at end of track.",
                    NoticeSeverity::Informational,
                );
                return;
            }
            let repeat_video = self.engine.is_video_mode()
                && self
                    .video_host
                    .as_ref()
                    .map(|h| h.repeat_current)
                    .unwrap_or(false);
            if repeat_video {
                if let Some(track) = self.current.clone() {
                    if self.engine.play_track(&track.path).is_ok() {
                        self.listening.reset_for_track();
                    }
                }
            } else {
                self.advance_queue(true);
            }
        }
        if self.engine.take_encountered_error() {
            if let Some(track) = self.current.clone() {
                self.handle_playback_failure(&track);
            }
        }

        let crossfade_ms = self.coordinator.crossfade_ms();
        let gapless_playback = self
            .settings
            .bool_or(music_player_core::settings::keys::GAPLESS_PLAYBACK, true);
        let transition_ms = if crossfade_ms > 0 {
            crossfade_ms
        } else if gapless_playback && self.engine.supports_gapless_transition() {
            GAPLESS_EDGE_FADE_MS
        } else {
            0
        };
        let gapless_transition = crossfade_ms == 0 && gapless_playback;
        let autoplay = self
            .settings
            .bool_or(music_player_core::settings::keys::AUTOPLAY_SIMILAR, true);

        // Refill while a few songs are still queued, rather than waiting for
        // the final track to approach its end. Throttle failed lookups so the
        // playback clock never repeats the library query every 250 ms.
        let upcoming_count = self
            .coordinator
            .queue()
            .current_index()
            .map(|index| {
                self.coordinator
                    .queue()
                    .entries()
                    .len()
                    .saturating_sub(index + 1)
            })
            .unwrap_or_else(|| self.coordinator.queue().entries().len());
        let refill_cooldown = if upcoming_count <= 2 {
            Duration::from_secs(8)
        } else {
            Duration::from_secs(20)
        };
        let refill_attempt_due = LAST_AUTO_DJ_REFILL_ATTEMPT.with(|last| {
            last.get()
                .is_none_or(|previous| previous.elapsed() >= refill_cooldown)
        });
        if upcoming_count <= 5
            && refill_attempt_due
            && self.engine.is_playing()
            && self.coordinator.queue().repeat_mode != RepeatMode::Track
            && self.coordinator.queue().repeat_a_ms().is_none()
            && autoplay
            && duration > 0
        {
            LAST_AUTO_DJ_REFILL_ATTEMPT.with(|last| last.set(Some(Instant::now())));
            if let Some(current) = self.current.clone() {
                let recommendations = self.smart_autoplay(&current, 10);
                if !recommendations.is_empty() {
                    self.coordinator
                        .queue_mut()
                        .append(&recommendations, Some(&current.path));
                    self.publish_queue(true);
                    self.prefetch_upcoming_tracks();
                }
            }
        }

        // Prepare a second decoder before the current track ends. When crossfade
        // is off, the short edge fade masks output-buffer and timer boundaries.
        if self.engine.is_playing()
            && !self.engine.is_video_mode()
            && self.coordinator.queue().repeat_mode != RepeatMode::Track
            && self.coordinator.queue().repeat_a_ms().is_none()
            && !self.crossfade_in_progress
            && !self
                .crossfade_failure_source
                .as_deref()
                .map(|p| {
                    self.current
                        .as_ref()
                        .map(|t| t.path.eq_ignore_ascii_case(p))
                        .unwrap_or(false)
                })
                .unwrap_or(false)
            && transition_ms > 0
            && duration > 0
            && duration.saturating_sub(position) <= transition_ms + 2000
        {
            if let Some(next) = self.coordinator.queue().next_index(true) {
                let next_path = self
                    .coordinator
                    .queue()
                    .entries()
                    .get(next)
                    .map(String::as_str)
                    .unwrap_or_default();
                let is_cue_chapter = self.current.as_ref().is_some_and(|track| {
                    music_player_core::cue::entry_identity(&track.path).is_some()
                }) || music_player_core::cue::entry_identity(next_path)
                    .is_some();
                if !self.is_video_path(next_path) && (!is_cue_chapter || gapless_transition) {
                    self.start_crossfade(next, transition_ms);
                }
            }
        }

        // Persist the queue/session every 5 s.
        if self.last_session_save.elapsed() >= Duration::from_secs(5) {
            self.save_session();
            self.last_session_save = Instant::now();
        }

        // Debounced volume persist (250 ms).
        if let Some(volume) = self.pending_volume {
            if self.last_vol_debounce.elapsed() >= Duration::from_millis(250) {
                self.settings.set_raw(
                    music_player_core::settings::keys::VOLUME,
                    &volume.to_string(),
                );
                self.persisted_volume = volume as i64;
                self.pending_volume = None;
            }
        }
        // Debounced equalizer persist (700 ms).
        if self.eq_dirty && self.last_vol_debounce.elapsed() >= Duration::from_millis(700) {
            self.settings
                .set_eq_state(&self.eq_preset, self.eq_bands, self.eq_preamp);
            self.eq_dirty = false;
        }

        self.publish_playback();
        self.update_lyrics_position(position);

        // WAL checkpoint when idle > 1 min (port of the same C# branch).
        if !self.engine.is_playing()
            && !self.scan.is_running()
            && self.last_wal.elapsed() >= Duration::from_secs(60)
        {
            self.last_wal = Instant::now();
            let _ = self.store.checkpoint_wal();
        }

        self.pump_watcher();
        self.poll_scan();
        self.poll_lyrics_search();
        self.poll_lyrics_retries();
        self.poll_update_check();
        self.poll_update_download();
        self.poll_artwork_repair();
        self.poll_artwork_images();
        self.poll_duplicate_load();
        self.poll_os_commands();
        if self.startup_scan_deferred
            && !self.library_restore_in_progress
            && !self.ui.global::<State>().get_mini_player_mode()
        {
            self.startup_scan_deferred = false;
            self.startup_scan();
            self.check_updates_if_enabled();
        }
    }

    /// Drains filesystem watcher events and debounced batch rescans immediately.
    pub(crate) fn pump_watcher(&mut self) {
        let mut removed_paths: Vec<PathBuf> = Vec::new();
        let mut rescan_paths: Vec<(PathBuf, bool)> = Vec::new();
        {
            let mut on_removed = |paths: &[PathBuf]| removed_paths.extend_from_slice(paths);
            let mut on_rescan = |paths: &[PathBuf], full: bool| {
                for path in paths {
                    rescan_paths.push((path.clone(), full));
                }
            };
            self.watcher
                .pump(Instant::now(), Some(&mut on_removed), Some(&mut on_rescan));
        }
        if !removed_paths.is_empty() {
            self.on_paths_removed(&removed_paths);
        }
        for (path, full) in rescan_paths {
            self.on_paths_rescan(&[path], full);
        }
    }

    /// Attaches SMTC/taskbar once the Slint window has a native handle. The
    /// handle only exists after the event loop has started.
    pub(crate) fn attach_os(&mut self) {
        if self.os_attached {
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
            });
        let Some(hwnd) = hwnd else {
            return;
        };

        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                LoadImageW, SendMessageW, SetClassLongPtrW, GCLP_HICON, GCLP_HICONSM, ICON_BIG,
                ICON_SMALL, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, WM_SETICON,
            };
            let hinstance = GetModuleHandleW(std::ptr::null());
            let icon_big = LoadImageW(
                hinstance,
                1 as *const u16,
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTSIZE | LR_SHARED,
            );
            let icon_small = LoadImageW(hinstance, 1 as *const u16, IMAGE_ICON, 16, 16, LR_SHARED);
            if icon_big != std::ptr::null_mut() {
                SendMessageW(hwnd as _, WM_SETICON, ICON_BIG as _, icon_big as isize);
                SetClassLongPtrW(hwnd as _, GCLP_HICON, icon_big as isize);
            }
            if icon_small != std::ptr::null_mut() {
                SendMessageW(hwnd as _, WM_SETICON, ICON_SMALL as _, icon_small as isize);
                SetClassLongPtrW(hwnd as _, GCLP_HICONSM, icon_small as isize);
            }
        }

        self.publish_appearance();

        let Some(os) = &self.os else {
            self.os_attached = true;
            return;
        };
        let smtc = os_shell::attach_main_window(hwnd, os.command_sender());
        if smtc {
            os.disable_media_key_hook();
        }
        self.os_attached = true;
    }

    /// Commands from the system tray / global media keys (Wave 5).
    pub(crate) fn poll_os_commands(&mut self) {
        let Some(os) = &self.os else { return };
        let mut commands = Vec::new();
        while let Some(command) = os.try_command() {
            commands.push(command);
        }
        for command in commands {
            match command {
                os::MediaCommand::Open | os::MediaCommand::UpdateAvailable => {
                    let update_available = command == os::MediaCommand::UpdateAvailable;
                    if self.ui.global::<State>().get_mini_player_mode() {
                        self.toggle_mini_player();
                    }
                    let _ = self.ui.show();
                    if let Ok(handle) = self.ui.window().window_handle().window_handle() {
                        if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                            os::restore_window(win32.hwnd.get());
                        }
                    }
                    if update_available {
                        self.open_modal("update");
                    }
                }
                os::MediaCommand::Previous => {
                    self.cancel_crossfade();
                    let position = self.engine.position_ms();
                    let current = self.current.clone();
                    let resolver = self.resolver();
                    let result = self
                        .coordinator
                        .previous(current.as_ref(), position, &resolver);
                    self.apply_result(result);
                }
                os::MediaCommand::PlayPause => {
                    if self.current.is_none() {
                        let paths = self.view_paths.clone();
                        if let Some(path) = paths.first() {
                            if let Some(track) = self.store.get_track(path).ok().flatten() {
                                self.coordinator.queue_mut().replace(paths, Some(0));
                                self.play_track(track, false, Some(0));
                            }
                        }
                    } else {
                        let current = self.current.clone();
                        let result = if self.engine.is_playing() {
                            self.cancel_crossfade();
                            self.coordinator.pause(current.as_ref())
                        } else {
                            self.coordinator.resume(current.as_ref())
                        };
                        self.apply_result(result);
                    }
                }
                os::MediaCommand::Play => {
                    if self.current.is_none() {
                        let paths = self.view_paths.clone();
                        if let Some(path) = paths.first() {
                            if let Some(track) = self.store.get_track(path).ok().flatten() {
                                self.coordinator.queue_mut().replace(paths, Some(0));
                                self.play_track(track, false, Some(0));
                            }
                        }
                    } else if !self.engine.is_playing() {
                        let current = self.current.clone();
                        let result = self.coordinator.resume(current.as_ref());
                        self.apply_result(result);
                    }
                }
                os::MediaCommand::Pause => {
                    if self.engine.is_playing() {
                        let current = self.current.clone();
                        self.cancel_crossfade();
                        let result = self.coordinator.pause(current.as_ref());
                        self.apply_result(result);
                    }
                }
                os::MediaCommand::Next => self.advance_queue(false),
                os::MediaCommand::Favorite => {
                    if let Some(track) = self.current.clone() {
                        let id = music_player_core::track_id_for_path(&track.path);
                        self.toggle_favorite(&id);
                    }
                }
                os::MediaCommand::CycleRepeat => self.cycle_repeat(),
                os::MediaCommand::Quit => {
                    self.allow_quit = true;
                    self.close_video_window(false);
                    self.flush_pending_persistence();
                    let _ = self.ui.hide();
                    let _ = slint::quit_event_loop();
                }
            }
        }
    }

    // ---- Settings / equalizer ----------------------------------------------

    pub(crate) fn set_setting(&mut self, name: &str, value: &str) {
        let value = match name {
            "replay-gain-mode" => match value.to_ascii_lowercase().as_str() {
                "off" => "Off",
                "track" => "Track",
                "album" => "Album",
                _ => {
                    self.show_notice(
                        "Choose Off, Track, or Album for ReplayGain.",
                        NoticeSeverity::Warning,
                    );
                    return;
                }
            },
            "seekbar-style" => match value.to_ascii_lowercase().as_str() {
                "standard" => "Standard",
                "wave" => "Wave",
                _ => {
                    self.show_notice(
                        "Choose Standard or Wave for the seek bar style.",
                        NoticeSeverity::Warning,
                    );
                    return;
                }
            },
            "show-ab-repeat" => match value.to_ascii_lowercase().as_str() {
                "true" => "true",
                "false" => "false",
                _ => {
                    self.show_notice(
                        "Choose whether the A–B repeat control is visible.",
                        NoticeSeverity::Warning,
                    );
                    return;
                }
            },
            "show-playback-visualizer" => match value.to_ascii_lowercase().as_str() {
                "true" => "true",
                "false" => "false",
                _ => return,
            },
            _ => value,
        };
        let lyrics_provider_changed =
            name == "lyrics-provider" && self.settings.raw(name).as_deref() != Some(value);
        let replay_gain_changed =
            name == "replay-gain-mode" && self.settings.raw(name).as_deref() != Some(value);
        let previous_replay_gain = replay_gain_changed.then(|| {
            self.settings
                .raw(music_player_core::settings::keys::REPLAY_GAIN_MODE)
                .unwrap_or_else(|| "Off".into())
        });
        if lyrics_provider_changed {
            self.lyrics_provider_generation = self.lyrics_provider_generation.wrapping_add(1);
            self.lyrics_cache.clear();
            self.lyrics_retry_schedule.clear();
        }
        let web_name = match name {
            "theme" => "theme",
            "accent-mode" => "accentMode",
            "immersive-v2-style" => "immersiveV2Style",
            "immersive-layout" => "immersiveLayout",
            "accent-manual" => "accentManual",
            "accent-color" => "accentColor",
            "solid-bg-color" => "solidBgColor",
            "selection-color-mode" => "selectionColorMode",
            "selection-color" => "selectionColor",
            "window-transparency" => "windowTransparency",
            "navigation-width" => "navigationWidth",
            "browse-width" => "browseWidth",
            "motion-style" => "motionStyle",
            "transparent-window" => "transparentWindow",
            "hide-exact-duplicates" => "hideDuplicates",
            "autoplay-similar" => "autoplaySimilar",
            "auto-open-side-panel" => "autoOpenPanel",
            "auto-load-lyrics" => "autoLoadLyrics",
            "lyrics-provider" => "lyricsProvider",
            "lyric-blur-scope" => "lyricBlurScope",
            "lyric-blur-mode" => "lyricBlurMode",
            "lyrics-style" => "lyricsStyle",
            "artist-display-mode" => "artistDisplayMode",
            "seek-from-lyrics" => "seekFromLyrics",
            "show-list-artwork" => "showArtwork",
            "show-list-artist" => "showArtist",
            "show-list-album" => "showAlbum",
            "show-list-added" => "showAdded",
            "show-list-year" => "showYear",
            "show-list-duration" => "showDuration",
            "show-list-favorite" => "showFavorite",
            "drop-queue-position" => "dropQueuePosition",
            "check-updates" => "checkUpdates",
            "minimize-to-tray" => "minimizeToTray",
            "right-panel-open" => "rightPanelOpen",
            "right-panel-width" => "rightPanelWidth",
            "tag-backup-max-mb" => "tagBackupMaxMb",
            _ => name,
        };
        let json_value = if matches!(value, "true" | "false") {
            json!(value == "true")
        } else if let Ok(n) = value.parse::<i64>() {
            json!(n)
        } else if let Ok(f) = value.parse::<f64>() {
            json!(f.round() as i64)
        } else {
            json!(value)
        };
        match web_name {
            "theme" | "accentMode" | "immersiveV2Style" | "immersiveLayout" | "accentManual"
            | "accentColor" | "solidBgColor" | "windowTransparency" | "selectionColorMode" | "selectionColor"
            | "navigationWidth" | "browseWidth" | "motionStyle" | "transparentWindow"
            | "hideDuplicates" | "autoplaySimilar" | "autoOpenPanel" | "autoLoadLyrics"
            | "lyricsProvider" | "lyricsStyle" | "lyricBlurScope" | "lyricBlurMode" | "artistDisplayMode" | "seekFromLyrics" | "showArtwork"
            | "showArtist" | "showAlbum" | "showAdded" | "showYear" | "showDuration"
            | "showFavorite" | "checkUpdates" | "minimizeToTray" | "rightPanelOpen"
            | "rightPanelWidth" | "tagBackupMaxMb" | "dropQueuePosition" => {
                if let Err(message) = self.settings.update_web_setting(web_name, &json_value) {
                    self.show_notice(message, NoticeSeverity::Warning);
                }
            }
            _ => self.settings.set_raw(name, value),
        }
        if matches!(name, "lyric-blur-scope" | "lyric-blur-mode") {
            self.publish_lyric_blur();
            return;
        }
        // Enabling transparent window from 0% opacity immediately reveals Acrylic blur.
        if name == "transparent-window"
            && value == "true"
            && self
                .settings
                .int_or(music_player_core::settings::keys::WINDOW_TRANSPARENCY, 0)
                == 0
        {
            self.settings
                .set_raw(music_player_core::settings::keys::WINDOW_TRANSPARENCY, "35");
        }
        if name == "tag-backup-max-mb" {
            let max_bytes = self.settings.tag_backup_max_mb() * 1024 * 1024;
            let _ =
                music_player_core::prune_backup_directory_to_bytes(&tag_backups_dir(), max_bytes);
        }
        if replay_gain_changed {
            self.cancel_crossfade();
            if let Err(error) = self.engine.set_replay_gain_mode(value) {
                if let Some(previous) = previous_replay_gain {
                    self.settings.set_raw(
                        music_player_core::settings::keys::REPLAY_GAIN_MODE,
                        &previous,
                    );
                }
                self.show_notice(
                    format!("Could not apply ReplayGain mode: {error}"),
                    NoticeSeverity::Warning,
                );
            } else {
                self.publish_playback();
            }
        }
        // Keep the live UI in sync with settings without waiting for restart.
        self.publish_settings();
        if name == "artist-display-mode" {
            self.group_view_cache.clear();
            self.track_view_cache.clear();
            self.refresh_view();
            return;
        }
        if lyrics_provider_changed && self.lyrics_session_provider.is_none() {
            if let Some(track) = self
                .current
                .clone()
                .filter(|track| !self.is_video_path(&track.path))
            {
                self.lyrics_in_flight.remove(&track.path.to_lowercase());
                self.load_lyrics(&track);
            }
            // Discarded in-flight results were fetched with the previous default.
            // Refill the upcoming queue using the newly selected provider.
            self.prefetch_upcoming_tracks();
        }
        if name == "check-updates" {
            self.check_updates_if_enabled();
        }
        if name == "auto-load-lyrics" && value == "true" {
            if let Some(track) = self.current.clone() {
                self.load_lyrics(&track);
            }
        }
        self.invalidate_view_caches();
        self.refresh_view();
        if name == "hide-exact-duplicates"
            && value == "true"
            && !self.duplicate_fingerprints_ready
        {
            self.start_duplicate_load();
        }
    }

    /// Port of `MainWindow.WindowsShell.CheckForUpdatesAsync(force: false)`.
    /// The GitHub request runs on a worker thread and is applied by `tick`.
    pub(crate) fn check_updates_if_enabled(&mut self) {
        self.check_updates(false);
    }

    pub(crate) fn check_updates_manual(&mut self) {
        self.check_updates(true);
    }

    pub(crate) fn check_updates(&mut self, force: bool) {
        use music_player_core::settings::keys as k;
        if !force && !self.settings.bool_or(k::CHECK_UPDATES, true) {
            return;
        }
        if self.update_rx.is_some() {
            self.update_check_manual |= force;
            return;
        }
        if !force && !self.update_check_due() {
            return;
        }
        let Some(version) = updates::ReleaseVersion::parse(updates::current_version()) else {
            LocalAppLog::shared()
                .warning("updates", "The installed version could not be determined.");
            return;
        };
        let channel = if version.is_prerelease() {
            "preview"
        } else {
            "stable"
        };
        let same_channel = self.settings.raw(k::UPDATE_RELEASE_CHANNEL).as_deref() == Some(channel);
        // Only reuse the cache when it belongs to this release channel.
        let cached = if same_channel && !force {
            updates::read_cached_release(
                self.settings.raw(k::UPDATE_RELEASE_TAG).as_deref(),
                self.settings.raw(k::UPDATE_RELEASE_URL).as_deref(),
            )
            .map(|mut release| {
                release.body = self
                    .settings
                    .raw(k::UPDATE_RELEASE_NOTES)
                    .unwrap_or_default();
                release.installer_url = self
                    .settings
                    .raw(k::UPDATE_RELEASE_INSTALLER_URL)
                    .filter(|url| updates::is_installer_url(url));
                release
            })
        } else {
            None
        };
        let etag = if same_channel && !force {
            self.settings.raw(k::UPDATE_ETAG)
        } else {
            None
        };
        let cached_for_request = cached.clone();
        let (sender, receiver) = mpsc::channel();
        self.update_rx = Some(receiver);
        self.update_check_manual = force;
        self.ui.global::<State>().set_update_checking(true);
        std::thread::spawn(move || {
            let result = updates::get_latest(
                version.is_prerelease(),
                etag.as_deref(),
                cached_for_request.as_ref(),
                same_channel,
            );
            let _ = sender.send(UpdateOutcome {
                channel: channel.to_string(),
                result,
            });
            let _ = slint::invoke_from_event_loop(|| {
                crate::with_app(|app| {
                    app.poll_update_check();
                });
            });
        });
    }

    pub(crate) fn update_check_due(&self) -> bool {
        use music_player_core::settings::keys as k;
        let Some(raw) = self.settings.raw(k::LAST_UPDATE_CHECK) else {
            return true;
        };
        let Ok(last) = chrono::DateTime::parse_from_rfc3339(raw.trim()) else {
            return true;
        };
        let elapsed = chrono::Utc::now().signed_duration_since(last.with_timezone(&chrono::Utc));
        elapsed >= chrono::Duration::hours(6)
    }

    pub(crate) fn poll_update_check(&mut self) {
        let Some(receiver) = self.update_rx.take() else {
            return;
        };
        let outcome = match receiver.try_recv() {
            Ok(outcome) => outcome,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.update_rx = Some(receiver);
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.ui.global::<State>().set_update_checking(false);
                self.update_check_manual = false;
                return;
            }
        };
        self.ui.global::<State>().set_update_checking(false);
        let manual = std::mem::take(&mut self.update_check_manual);
        use music_player_core::settings::keys as k;
        match outcome.result {
            Ok(check) => {
                // Only a completed response is recorded. An offline start must
                // not suppress the next attempt for six hours.
                let timestamp =
                    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
                self.settings.set_raw(k::LAST_UPDATE_CHECK, &timestamp);
                self.settings
                    .set_raw(k::UPDATE_ETAG, check.etag.as_deref().unwrap_or(""));
                let latest = check.release.clone();
                let tag = latest
                    .as_ref()
                    .map(|release| release.tag.clone())
                    .unwrap_or_default();
                let url = latest
                    .as_ref()
                    .map(|release| release.url.clone())
                    .unwrap_or_default();
                self.settings.set_raw(k::UPDATE_RELEASE_TAG, &tag);
                self.settings.set_raw(k::UPDATE_RELEASE_URL, &url);
                self.settings
                    .set_raw(k::UPDATE_RELEASE_CHANNEL, &outcome.channel);
                self.settings.set_raw(
                    k::UPDATE_RELEASE_NOTES,
                    latest
                        .as_ref()
                        .map(|release| release.body.as_str())
                        .unwrap_or_default(),
                );
                self.settings.set_raw(
                    k::UPDATE_RELEASE_INSTALLER_URL,
                    latest
                        .as_ref()
                        .and_then(|release| release.installer_url.as_deref())
                        .unwrap_or_default(),
                );
                if !check.releases.is_empty() {
                    let mut history = check.releases.clone();
                    if let Some(cached_history) = self
                        .settings
                        .raw(k::UPDATE_RELEASE_HISTORY)
                        .and_then(|json| serde_json::from_str::<Vec<updates::Release>>(&json).ok())
                    {
                        for cached in cached_history {
                            if !history
                                .iter()
                                .any(|release| release.tag.eq_ignore_ascii_case(&cached.tag))
                            {
                                history.push(cached);
                            }
                        }
                    }
                    history.sort_by(|left, right| {
                        let left = updates::ReleaseVersion::parse(&left.tag).unwrap_or_default();
                        let right = updates::ReleaseVersion::parse(&right.tag).unwrap_or_default();
                        right.cmp(&left)
                    });
                    history.truncate(10);
                    if let Ok(history) = serde_json::to_string(&history) {
                        self.settings.set_raw(k::UPDATE_RELEASE_HISTORY, &history);
                    }
                }
                self.publish_release_history();
                let state = self.ui.global::<State>();
                state.set_update_tag(ss(tag.clone()));
                state.set_update_notes(ss(latest
                    .as_ref()
                    .map(|release| release.body.as_str())
                    .unwrap_or_default()));
                state.set_update_installer_url(ss(latest
                    .as_ref()
                    .and_then(|release| release.installer_url.as_deref())
                    .unwrap_or_default()));
                state.set_update_download_status(ss(""));
                state.set_update_downloading(false);
                state.set_update_downloaded(false);
                self.update_downloaded_path = None;

                let installed = updates::ReleaseVersion::parse(updates::current_version());
                let is_newer = latest
                    .as_ref()
                    .and_then(|release| updates::ReleaseVersion::parse(&release.tag))
                    .zip(installed)
                    .is_some_and(|(available, installed)| available > installed);
                state.set_update_available(is_newer);
                if is_newer {
                    if manual {
                        self.settings.set_raw(k::UPDATE_NOTIFIED_TAG, &tag);
                        self.open_modal("update");
                    } else {
                        let previously_notified =
                            self.settings.raw(k::UPDATE_NOTIFIED_TAG).as_deref()
                                == Some(tag.as_str());
                        if !previously_notified {
                            let title = format!("Music Player {tag} is available");
                            let message = "Select this notification to review changes and install.";
                            let notified = self.os.as_ref().is_some_and(|os| {
                                os.notify(os::TrayNotification {
                                    title: title.clone(),
                                    message: message.to_owned(),
                                })
                            });
                            if !notified {
                                self.show_notice(
                                    format!("{title}. Open Settings → About to review it."),
                                    NoticeSeverity::Informational,
                                );
                            }
                            self.settings.set_raw(k::UPDATE_NOTIFIED_TAG, &tag);
                        }
                    }
                } else if manual {
                    match latest {
                        Some(_) => self.show_notice(
                            format!(
                                "Music Player is up to date ({}).",
                                updates::current_version()
                            ),
                            NoticeSeverity::Informational,
                        ),
                        None => self.show_notice(
                            "No published release was returned by GitHub.",
                            NoticeSeverity::Warning,
                        ),
                    }
                }
            }
            Err(error) => {
                let reason = match error.kind {
                    updates::UpdateErrorKind::RateLimited => {
                        "GitHub is limiting update checks right now."
                    }
                    updates::UpdateErrorKind::Timeout => "The GitHub update check timed out.",
                    updates::UpdateErrorKind::Network => "Could not reach GitHub.",
                    updates::UpdateErrorKind::InvalidData => {
                        "GitHub returned an update response Music Player could not read."
                    }
                };
                LocalAppLog::shared().warning("updates", &format!("{reason} {}", error.message));
                if manual {
                    self.show_notice(
                        format!("{reason} Try again when you are online."),
                        NoticeSeverity::Warning,
                    );
                }
            }
        }
    }

    pub(crate) fn open_update_download(&self) {
        let url = self
            .ui
            .global::<State>()
            .get_update_installer_url()
            .to_string();
        if updates::is_installer_url(&url) {
            native_io::open_url(&url);
        }
    }

    pub(crate) fn download_update(&mut self) {
        if self.update_download_rx.is_some() {
            return;
        }
        let state = self.ui.global::<State>();
        let url = state.get_update_installer_url().to_string();
        let tag = state.get_update_tag().to_string();
        if !updates::is_installer_url(&url) || updates::ReleaseVersion::parse(&tag).is_none() {
            state
                .set_update_download_status(ss("The installer is not available for this release."));
            return;
        }
        let safe_tag: String = tag
            .chars()
            .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '-'))
            .collect();
        let Some(base_dirs) = directories::BaseDirs::new() else {
            state.set_update_download_status(ss("Could not locate the local update folder."));
            return;
        };
        let destination = base_dirs
            .data_local_dir()
            .join("MusicPlayer")
            .join("Updates")
            .join(safe_tag)
            .join("MusicPlayer-Setup-x64.exe");
        let (sender, receiver) = mpsc::channel();
        self.update_download_rx = Some(receiver);
        self.update_downloaded_path = None;
        state.set_update_downloading(true);
        state.set_update_downloaded(false);
        state.set_update_download_status(ss("Starting download…"));
        std::thread::Builder::new()
            .name("music-player-update-download".into())
            .spawn(move || {
                let progress_tx = sender.clone();
                let result = updates::download_installer(&url, &destination, move |done, total| {
                    let _ = progress_tx.send(UpdateDownloadEvent::Progress(done, total));
                })
                .map(|()| destination)
                .map_err(|error| error.message);
                let _ = sender.send(UpdateDownloadEvent::Completed(result));
            })
            .ok();
    }

    pub(crate) fn poll_update_download(&mut self) {
        let Some(receiver) = self.update_download_rx.take() else {
            return;
        };
        loop {
            match receiver.try_recv() {
                Ok(UpdateDownloadEvent::Progress(done, total)) => {
                    let message = total
                        .filter(|total| *total > 0)
                        .map(|total| {
                            format!(
                                "Downloading update… {:.0}%",
                                done as f64 * 100.0 / total as f64
                            )
                        })
                        .unwrap_or_else(|| {
                            format!("Downloaded {:.1} MiB…", done as f64 / 1_048_576.0)
                        });
                    self.ui
                        .global::<State>()
                        .set_update_download_status(ss(message));
                }
                Ok(UpdateDownloadEvent::Completed(result)) => {
                    let state = self.ui.global::<State>();
                    state.set_update_downloading(false);
                    match result {
                        Ok(path) => {
                            self.update_downloaded_path = Some(path);
                            state.set_update_downloaded(true);
                            state.set_update_download_status(ss(
                                "Download complete. Choose Install update to continue.",
                            ));
                        }
                        Err(error) => {
                            state.set_update_downloaded(false);
                            state.set_update_download_status(ss(format!(
                                "Download failed: {error}"
                            )));
                            self.show_notice(
                                "The update download failed. Check your connection and try again.",
                                NoticeSeverity::Warning,
                            );
                        }
                    }
                    return;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.update_download_rx = Some(receiver);
                    return;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.ui.global::<State>().set_update_downloading(false);
                    self.ui.global::<State>().set_update_download_status(ss(
                        "The update download stopped unexpectedly. Please try again.",
                    ));
                    return;
                }
            }
        }
    }

    pub(crate) fn install_downloaded_update(&mut self) {
        let Some(path) = self.update_downloaded_path.as_ref() else {
            return;
        };
        let Some(base_dirs) = directories::BaseDirs::new() else {
            return;
        };
        let update_root = base_dirs
            .data_local_dir()
            .join("MusicPlayer")
            .join("Updates");
        if !path.starts_with(&update_root)
            || path.file_name().and_then(|name| name.to_str()) != Some("MusicPlayer-Setup-x64.exe")
            || !path.is_file()
        {
            self.show_notice(
                "The downloaded installer could not be verified.",
                NoticeSeverity::Warning,
            );
            return;
        }
        match std::process::Command::new(path).spawn() {
            Ok(_) => {
                self.allow_quit = true;
                self.close_video_window(false);
                self.flush_pending_persistence();
                let _ = self.ui.hide();
                let _ = slint::quit_event_loop();
            }
            Err(error) => {
                self.ui
                    .global::<State>()
                    .set_update_download_status(ss(format!(
                        "Could not start the installer: {error}"
                    )));
                self.show_notice(
                    "Could not start the update installer.",
                    NoticeSeverity::Warning,
                );
            }
        }
    }
}
