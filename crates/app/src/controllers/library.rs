use crate::*;

impl App {
    pub(crate) fn load_roots(&mut self) {
        let mut roots = self.settings.library_roots();
        let configured = self.settings.roots_configured();
        if !configured {
            roots = default_roots()
                .into_iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            self.settings.set_library_roots(&roots);
        }
        // A disconnected drive must not erase the saved folder preference.
        let before = roots.len();
        roots.retain(|r| !r.trim().is_empty());
        if roots.len() != before {
            self.settings.set_library_roots(&roots);
        }
        self.ui.global::<State>().set_has_roots(!roots.is_empty());
        self.reconfigure_watcher(&roots);
        self.publish_folder_roots(&roots);
    }

    pub(crate) fn reconfigure_watcher(&mut self, roots: &[String]) {
        let paths: Vec<PathBuf> = roots.iter().map(PathBuf::from).filter(|p| p.is_dir()).collect();
        let ignored: Vec<PathBuf> = self
            .settings
            .ignored_directories()
            .iter()
            .map(PathBuf::from)
            .collect();
        let extensions = self.extension_set();
        self.watcher.set_roots(&paths, &ignored, Some(&extensions));
    }

    pub(crate) fn extension_set(&self) -> HashSet<String> {
        let mut set: HashSet<String> = music_player_core::AUDIO_EXTENSIONS
            .iter()
            .map(|e| format!(".{e}"))
            .collect();
        let kinds = self.settings.extension_types();
        for (ext, enabled) in self.settings.extension_enabled() {
            let lower = ext.to_lowercase();
            let lower = if lower.starts_with('.') {
                lower
            } else {
                format!(".{lower}")
            };
            if enabled {
                set.insert(lower);
            } else {
                set.remove(&lower);
            }
        }
        // Video types and Video-classified custom types stay off by default unless explicitly enabled.
        for ext in self.all_video_extensions() {
            if self.settings.is_extension_enabled(&ext) {
                set.insert(ext);
            } else {
                set.remove(&ext);
            }
        }
        for (ext, kind) in kinds {
            let lower = ext.to_lowercase();
            if kind.eq_ignore_ascii_case("Video") && !self.settings.is_extension_enabled(&lower) {
                set.remove(&lower);
            }
        }
        set
    }

    pub(crate) fn video_extensions(&self) -> Vec<String> {
        let mut extensions = self.all_video_extensions();
        extensions.retain(|extension| self.settings.is_extension_enabled(extension));
        extensions
    }

    pub(crate) fn all_video_extensions(&self) -> Vec<String> {
        let defaults = [".mp4", ".m4v", ".mkv", ".avi", ".mov", ".wmv", ".webm"];
        let kinds = self.settings.extension_types();
        let mut extensions: Vec<String> = defaults.iter().map(|ext| (*ext).to_string()).collect();
        for ext in music_player_core::scanner::scan::VIDEO_EXTENSIONS {
            let dotted = format!(".{ext}");
            if !extensions.contains(&dotted) {
                extensions.push(dotted);
            }
        }
        extensions.extend(kinds.iter().filter_map(|(extension, kind)| {
            kind.eq_ignore_ascii_case("Video")
                .then(|| extension.to_ascii_lowercase())
        }));
        extensions.sort();
        extensions.dedup();
        extensions
    }

    pub(crate) fn is_video_path(&self, path: &str) -> bool {
        let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
            return false;
        };
        let dotted = format!(".{}", ext.to_ascii_lowercase());
        self.all_video_extensions().contains(&dotted)
    }

    pub(crate) fn refresh_index_visibility(&self) {
        self.probe_index(false);
    }

    pub(crate) fn probe_index(&self, offline_only: bool) {
        let availability = self.availability.clone();
        std::thread::spawn(move || {
            static PROBE: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _guard = if offline_only {
                let Ok(guard) = PROBE.try_lock() else { return };
                guard
            } else {
                PROBE.lock().unwrap_or_else(|e| e.into_inner())
            };
            let result = if offline_only { availability.refresh_offline_paths() } else { availability.refresh_visibility() };
            match result {
                Ok(0) => {}
                Ok(count) => {
                    LocalAppLog::shared().info("availability", &format!("Updated {count} availability flags"));
                    let _ = slint::invoke_from_event_loop(|| {
                        crate::with_app(|app| {
                            app.track_cache.clear();
                            app.invalidate_duplicate_fingerprints();
                            app.invalidate_view_caches();
                            app.refresh_playlists();
                            app.refresh_view();
                            app.publish_about();
                        });
                    });
                }
                Err(err) => LocalAppLog::shared().warning("availability", &err.to_string()),
            }
        });
    }

    pub(crate) fn startup_scan(&mut self) {
        let roots = self.settings.library_roots();
        self.refresh_index_visibility();
        if roots.is_empty() {
            return;
        }

        // Always initiate background directory discovery on every startup (force: false).
        // Uses fast file fingerprinting (size + mtime + artwork check) to skip unchanged files
        // without re-reading metadata. Newly added, modified, deleted, and renamed files
        // are detected in the background without blocking the UI. The 12-hour threshold
        // never suppresses discovery of new files.
        self.start_scan(&roots, false);
    }

    pub(crate) fn start_scan(&mut self, roots: &[String], force: bool) {
        if self.library_restore_in_progress {
            self.show_notice(
                "Wait for the library restore to finish before starting a scan.",
                NoticeSeverity::Warning,
            );
            return;
        }
        let paths: Vec<PathBuf> = roots.iter().map(PathBuf::from).collect();
        let ignored: Vec<PathBuf> = self
            .settings
            .ignored_directories()
            .iter()
            .map(PathBuf::from)
            .collect();
        let (tx, rx) = mpsc::channel();
        let extensions = self.extension_set();
        let started = self
            .scan
            .start(&paths, &ignored, force, Some(&extensions), Some(tx));
        if started {
            LocalAppLog::shared().info(
                "library-scan",
                &format!(
                    "Started {} scan for {} root(s), {} ignored folder(s), and {} enabled extension(s).",
                    if force { "forced" } else { "incremental" },
                    paths.len(),
                    ignored.len(),
                    extensions.len()
                ),
            );
            self.scan_progress_rx = Some(rx);
            self.settings.set_raw(
                music_player_core::settings::keys::LIBRARY_LAST_SCAN_UTC,
                &chrono::Utc::now().to_rfc3339(),
            );
            self.ui.global::<State>().set_scan_outcome(ss(""));
        } else {
            LocalAppLog::shared().info(
                "library-scan",
                "Ignored scan request because a scan is already running.",
            );
            self.show_notice("Scan is already running.", NoticeSeverity::Informational);
        }
        self.publish_scan();
    }

    pub(crate) fn poll_scan(&mut self) {
        let progress: Vec<ScanProgress> = match &self.scan_progress_rx {
            Some(rx) => {
                let mut items = Vec::new();
                while let Ok(item) = rx.try_recv() {
                    items.push(item);
                }
                items
            }
            None => Vec::new(),
        };
        for item in &progress {
            self.apply_scan_progress(item);
        }
        let scan_finished = if let Some(result) = self.scan.poll_result() {
            self.scan_progress_rx = None;
            match result {
                Ok(index) => self.finish_scan(&index),
                Err(message) => {
                    LocalAppLog::shared().error(
                        "library-scan",
                        "Library scan failed.",
                        Some(&message),
                    );
                    self.ui
                        .global::<State>()
                        .set_scan_outcome(ss(format!("Scan failed: {}", message)));
                    self.show_notice(message, NoticeSeverity::Error);
                }
            }
            true
        } else {
            false
        };
        if scan_finished && self.pending_extension_rescan {
            self.pending_extension_rescan = false;
            let roots = self.settings.library_roots();
            if roots.is_empty() {
                LocalAppLog::shared().warning(
                    "library-scan",
                    "Skipped the queued extension rescan because no library roots remain configured.",
                );
            } else {
                LocalAppLog::shared().info(
                    "library-scan",
                    "Starting a follow-up scan to apply media extensions enabled during the previous scan.",
                );
                self.start_scan(&roots, false);
            }
        }
        self.publish_scan();
    }

    pub(crate) fn apply_scan_progress(&mut self, progress: &ScanProgress) {
        let state = self.ui.global::<State>();
        state.set_scan_scanned(progress.files_found as i32);
        state.set_library_tracks(progress.indexed_tracks.max(0) as i32);
        if !progress.current_path.is_empty() {
            state.set_scan_path(ss(&progress.current_path));
        }
    }

    pub(crate) fn finish_scan(&mut self, index: &IndexResult) {
        LocalAppLog::shared().info(
            "library-scan",
            &format!(
                "Scan completed: {} file(s) found, {} indexed, {} skipped, {} removed, {} unavailable root(s), {} incomplete path(s).",
                index.files_found,
                index.indexed,
                index.skipped,
                index.removed,
                index.unavailable_roots.len(),
                index.incomplete_paths.len()
            ),
        );
        let message = if index.removed > 0 {
            format!(
                "Library scan complete: {} added, {} removed",
                index.indexed, index.removed
            )
        } else {
            format!("Library scan complete: {} tracks indexed", index.indexed)
        };
        self.ui.global::<State>().set_scan_outcome(ss(message));
        self.scan_outcome_time = Some(Instant::now());
        self.settings.set_raw(
            music_player_core::settings::keys::LIBRARY_LAST_SCAN_UTC,
            &chrono::Utc::now().to_rfc3339(),
        );
        if index.indexed > 0 || index.removed > 0 {
            self.invalidate_duplicate_fingerprints();
            self.track_cache.clear();
            self.invalidate_view_caches();
            if index.removed > 0 {
                self.prune_removed_media_caches();
            }
            self.load_roots();
            self.refresh_playlists();
            self.refresh_view();
            self.publish_about();
        } else {
            // Extension changes can make already-indexed media visible without
            // changing its metadata. Requery the smart cards and the active
            // media/lyrics list after every completed scan so the UI does not
            // need a restart to pick up the new filter state.
            self.refresh_playlists();
            if matches!(
                self.ui.global::<State>().get_view().as_str(),
                "Videos" | "Playlists" | "With Lyrics"
            ) {
                self.refresh_view();
            }
        }
        if index.indexed > 0 && self.artwork_repair_rx.is_none() {
            self.clear_stale_artwork();
        }
    }

    pub(crate) fn prune_removed_media_caches(&mut self) {
        let _ = music_player_core::metadata::prune_unreferenced_artwork(
            &artwork_cache_dir(),
            &self.store,
        );
        self.track_cache.clear();
        self.lyrics_cache.clear();
        native_io::clear_memory_artwork_caches();
    }

    pub(crate) fn on_paths_removed(&mut self, paths: &[PathBuf]) {
        let strings: Vec<String> = paths
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        let availability = self.availability.clone();
        std::thread::spawn(
            move || match availability.reconcile_removed_paths(&strings) {
                Ok(removed) if !removed.is_empty() => {
                    LocalAppLog::shared().info(
                        "library-watch",
                        &format!("Removed {} confirmed missing library paths.", removed.len()),
                    );
                    let _ = slint::invoke_from_event_loop(move || {
                        crate::with_app(|app| {
                            app.track_cache.clear();
                            app.invalidate_duplicate_fingerprints();
                            app.invalidate_view_caches();
                            app.coordinator.queue_mut().remove_paths(&removed);
                            app.save_session();
                            app.publish_queue(true);
                            app.refresh_playlists();
                            app.refresh_view();
                            app.publish_about();
                        });
                    });
                }
                Ok(_) => {}
                Err(error) => LocalAppLog::shared().warning(
                    "library-watch",
                    &format!("Could not reconcile removed library files ({error})."),
                ),
            },
        );
    }

    pub(crate) fn on_paths_rescan(&mut self, paths: &[PathBuf], _full: bool) {
        let roots: Vec<String> = paths
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        self.start_scan(&roots, false);
    }

    // ---- Helpers for native commands ---------------------------------------

    pub(crate) fn add_root(&mut self, path: &str) {
        if path.trim().is_empty() || !Path::new(path).is_dir() {
            return;
        }
        let mut roots = self.settings.library_roots();
        if !roots.iter().any(|r| r.eq_ignore_ascii_case(path)) {
            roots.push(path.to_string());
            self.settings.set_library_roots(&roots);
        }
        self.load_roots();
        self.start_scan(&roots, false);
    }
}
