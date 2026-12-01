use crate::*;

impl App {
    pub(crate) fn create_library_backup(&mut self, destination: PathBuf) {
        self.persist_listening_time();
        self.flush_pending_persistence();
        let store = self.store.clone();
        self.show_notice("Creating a library backup…", NoticeSeverity::Informational);
        let spawned = std::thread::Builder::new()
            .name("library-backup".into())
            .spawn(move || {
                let result = store.backup_database_to(&destination);
                let _ = slint::invoke_from_event_loop(move || {
                    crate::with_app(|app| match result {
                        Ok(()) => app.show_notice(
                            "Library backup created. Music files remain in their original folders.",
                            NoticeSeverity::Success,
                        ),
                        Err(error) => app.show_notice(
                            format!("Could not create library backup: {error}"),
                            NoticeSeverity::Error,
                        ),
                    });
                });
            });
        if let Err(error) = spawned {
            self.show_notice(
                format!("Could not start library backup: {error}"),
                NoticeSeverity::Error,
            );
        }
    }

    pub(crate) fn restore_library_backup(&mut self, source: PathBuf) {
        if self.scan.is_running() {
            self.show_notice(
                "Stop the active library scan and retry the restore when it finishes.",
                NoticeSeverity::Warning,
            );
            return;
        }
        self.library_restore_in_progress = true;
        let source_for_validation = source.clone();
        self.show_notice("Validating the library backup…", NoticeSeverity::Informational);
        let spawned = std::thread::Builder::new()
            .name("library-backup-validation".into())
            .spawn(move || {
                let result =
                    crate::LibraryStore::validate_database_backup_file(&source_for_validation);
                let _ = slint::invoke_from_event_loop(move || {
                    crate::with_app(|app| match result {
                        Err(error) => {
                            app.library_restore_in_progress = false;
                            app.show_notice(
                                format!("Could not restore library backup: {error}"),
                                NoticeSeverity::Error,
                            );
                        }
                        Ok(()) if app.scan.is_running() => {
                            app.library_restore_in_progress = false;
                            app.show_notice(
                                "Stop the active library scan and retry the restore when it finishes.",
                                NoticeSeverity::Warning,
                            );
                        }
                        Ok(()) => app.begin_library_restore(source.clone()),
                    });
                });
            });
        if let Err(error) = spawned {
            self.library_restore_in_progress = false;
            self.show_notice(
                format!("Could not start backup validation: {error}"),
                NoticeSeverity::Error,
            );
        }
    }

    fn begin_library_restore(&mut self, source: PathBuf) {
        self.cancel_crossfade();
        let _ = self.engine.stop();
        self.current = None;
        self.coordinator.queue_mut().replace(Vec::new(), None);
        self.coordinator.set_current_track_path(None);
        self.publish_playback();
        self.publish_queue(true);
        self.show_notice("Restoring the library backup…", NoticeSeverity::Informational);

        let store = self.store.clone();
        let spawned = std::thread::Builder::new()
            .name("library-restore".into())
            .spawn(move || {
                let result = store.restore_database_from(&source);
                let _ = slint::invoke_from_event_loop(move || {
                    crate::with_app(|app| match result {
                        Ok(()) => {
                            app.library_restore_in_progress = false;
                            app.track_cache.clear();
                            app.invalidate_view_caches();
                            app.lyrics_cache.clear();
                            app.lyrics_in_flight.clear();
                            app.lyrics_retry_schedule.clear();
                            app.current = None;
                            app.coordinator.queue_mut().replace(Vec::new(), None);
                            app.coordinator.set_current_track_path(None);

                            app.volume = app
                                .settings
                                .int_or(music_player_core::settings::keys::VOLUME, 75)
                                .clamp(0, 100) as u32;
                            let _ = app.engine.set_volume(app.volume);
                            app.coordinator.set_crossfade_ms(
                                app.settings.crossfade_seconds() as u64 * 1000,
                            );
                            let _ = app.engine.set_replay_gain_mode(
                                &app.settings
                                    .raw(music_player_core::settings::keys::REPLAY_GAIN_MODE)
                                    .unwrap_or_else(|| "Off".into()),
                            );
                            let selected_device = app
                                .settings
                                .raw(music_player_core::settings::keys::AUDIO_OUTPUT_DEVICE)
                                .unwrap_or_default();
                            let direct_sound =
                                os_shell::direct_sound_device_id(&selected_device).unwrap_or_default();
                            let _ = app.engine.set_audio_output_device(&direct_sound);
                            let video_extensions = app.all_video_extensions();
                            app.engine.set_video_extensions(&video_extensions);
                            app.eq_preset = app.settings.eq_current();
                            if app.eq_preset.trim().is_empty() {
                                app.eq_preset = "Off".into();
                            }
                            if let Some((bands, preamp)) = app.settings.saved_eq_preset(&app.eq_preset)
                            {
                                app.eq_bands = bands;
                                app.eq_preamp = preamp;
                            } else if let Some(bands) = app.settings.eq_bands() {
                                app.eq_bands = bands;
                                app.eq_preamp = app
                                    .settings
                                    .eq_preamp()
                                    .unwrap_or(NEUTRAL_EQUALIZER_PREAMP);
                            }
                            app.apply_equalizer();
                            app.restore_session();
                            app.load_roots();
                            app.refresh_playlists();
                            app.publish_settings();
                            app.refresh_view();
                            app.publish_playback();
                            app.publish_queue(true);
                            app.publish_about();
                            app.show_notice(
                                "Library backup restored. Check the saved folders if this is a different computer.",
                                NoticeSeverity::Success,
                            );
                        }
                        Err(error) => {
                            app.library_restore_in_progress = false;
                            app.show_notice(
                                format!("Could not restore library backup: {error}"),
                                NoticeSeverity::Error,
                            );
                        }
                    });
                });
            });
        if let Err(error) = spawned {
            self.library_restore_in_progress = false;
            self.show_notice(
                format!("Could not start library restore: {error}"),
                NoticeSeverity::Error,
            );
        }
    }
}
