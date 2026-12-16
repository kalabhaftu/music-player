use crate::*;
use slint::Model;

fn default_smart_rule() -> SmartRuleItem {
    SmartRuleItem {
        field: ss("Genre"),
        operator: ss("Contains"),
        value: ss(""),
    }
}

impl App {
    // ---- Playlists ----------------------------------------------------------

    pub(crate) fn new_playlist_id(&self) -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        format!("{:x}-{:x}", nanos, std::process::id())
    }

    pub(crate) fn create_playlist(&mut self, name: &str) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            self.show_notice("Playlist name cannot be empty.", NoticeSeverity::Warning);
            return;
        }
        let id = self.new_playlist_id();
        if self.store.create_playlist(&id, trimmed).is_ok() {
            let mut pending = self.pending_external_playlist_paths.take();
            if pending.is_none() {
                pending = self
                    .add_playlist_track
                    .take()
                    .and_then(|track_id| self.track_by_id(&track_id))
                    .map(|track| vec![track.path]);
            }
            self.add_playlist_track = None;
            if let Some(ref paths) = pending {
                if !paths.is_empty() {
                    let _ = self.store.add_tracks_to_playlist(&id, paths);
                }
            }
            self.invalidate_view_caches();
            self.refresh_playlists();
            self.set_view("Playlist", "", "", &id);
            self.close_modal();
            if let Some(paths) = pending {
                let count = paths.len();
                self.show_notice(
                    format!(
                        "Created playlist “{}” with {} {}.",
                        trimmed,
                        count,
                        if count == 1 { "track" } else { "tracks" }
                    ),
                    NoticeSeverity::Success,
                );
            }
        } else {
            self.show_notice("Could not create the playlist.", NoticeSeverity::Error);
        }
    }

    pub(crate) fn edit_smart_playlist(&mut self, id: &str) {
        let saved = self.store.smart_playlist(id).ok().flatten();
        let state = self.ui.global::<State>();
        state.set_smart_edit_id(ss(id));
        state.set_smart_error(ss(""));
        if let Some(playlist) = saved {
            state.set_smart_name(state.get_playlist_name());
            state.set_smart_match(ss(if playlist.any {
                "Any rule"
            } else {
                "All rules"
            }));
            state.set_smart_sort(ss(playlist.sort));
            state.set_smart_limit(ss(if playlist.limit == 0 {
                String::new()
            } else {
                playlist.limit.to_string()
            }));
            state.set_smart_rules(
                ui_model(
                    playlist
                        .rules
                        .into_iter()
                        .map(|rule| SmartRuleItem {
                            field: ss(rule.field),
                            operator: ss(rule.operator),
                            value: ss(rule.value),
                        })
                        .collect(),
                )
                .into(),
            );
        } else {
            state.set_smart_name(ss(""));
            state.set_smart_match(ss("All rules"));
            state.set_smart_sort(ss("Title"));
            state.set_smart_limit(ss(""));
            state.set_smart_rules(ui_model(vec![default_smart_rule()]).into());
        }
        self.open_modal("smart-playlist");
        self.ui
            .global::<State>()
            .set_modal_title(ss(if id.is_empty() {
                "New smart playlist"
            } else {
                "Edit smart playlist"
            }));
    }

    pub(crate) fn change_smart_rule(&self, index: usize, property: &str, value: SharedString) {
        let state = self.ui.global::<State>();
        let rules = state.get_smart_rules();
        let Some(mut rule) = rules.row_data(index) else {
            return;
        };
        match property {
            "field" => {
                rule.operator = ss(match value.as_str() {
                    "Favorite" => "Yes",
                    "Folder" => "Is in",
                    "Last played" | "Date added" => "Within last days",
                    "Year" | "Plays" | "Rating" | "Length (minutes)" => "At least",
                    _ => "Contains",
                });
                rule.field = value;
                rule.value = ss("");
            }
            "operator" => rule.operator = value,
            "value" => rule.value = value,
            _ => return,
        }
        rules.set_row_data(index, rule);
    }

    pub(crate) fn resize_smart_rules(&self, index: Option<usize>) {
        let state = self.ui.global::<State>();
        let mut rules: Vec<_> = state.get_smart_rules().iter().collect();
        match index {
            Some(index) if index < rules.len() => {
                rules.remove(index);
            }
            None if rules.len() < 12 => rules.push(default_smart_rule()),
            _ => return,
        }
        state.set_smart_rules(ui_model(rules).into());
    }

    pub(crate) fn save_smart_playlist(&mut self) {
        let state = self.ui.global::<State>();
        let name = state.get_smart_name();
        let name = name.trim();
        if name.is_empty() {
            state.set_smart_error(ss("Enter a name for this smart playlist."));
            return;
        }
        let limit = state.get_smart_limit();
        let limit = if limit.trim().is_empty() {
            Ok(0)
        } else {
            limit.trim().parse()
        };
        let Ok(limit) = limit else {
            state.set_smart_error(ss("The track limit must be a whole number."));
            return;
        };
        let rules = music_player_core::db::smart::SmartPlaylist {
            any: state.get_smart_match() == "Any rule",
            sort: state.get_smart_sort().to_string(),
            limit,
            rules: state
                .get_smart_rules()
                .iter()
                .map(|rule| music_player_core::db::smart::SmartRule {
                    field: rule.field.to_string(),
                    operator: rule.operator.to_string(),
                    value: rule.value.to_string(),
                })
                .collect(),
        };
        if let Err(message) = rules.validate() {
            state.set_smart_error(ss(message));
            return;
        }
        let current = state.get_smart_edit_id();
        let id = if current.is_empty() {
            self.new_playlist_id()
        } else {
            current.to_string()
        };
        if self.store.save_smart_playlist(&id, name, rules).is_err() {
            state.set_smart_error(ss("Could not save this smart playlist."));
            return;
        }
        self.close_modal();
        self.invalidate_view_caches();
        self.refresh_playlists();
        self.set_view("Playlist", "", "", &id);
    }

    pub(crate) fn rename_playlist(&mut self, id: &str, name: &str) {
        if name.trim().is_empty() {
            return;
        }
        if self.store.rename_playlist(id, name.trim()).is_ok() {
            self.invalidate_view_caches();
            self.refresh_playlists();
            self.close_modal();
        }
    }

    pub(crate) fn delete_playlist(&mut self, id: &str) {
        if self.store.delete_playlist(id).is_ok() {
            self.invalidate_view_caches();
            self.refresh_playlists();
            self.set_view("Playlists", "", "", "");
            self.close_modal();
        }
    }

    pub(crate) fn play_playlist(&mut self, id: &str, shuffle: bool) {
        let Some(playlist) = self.store.get_playlist(id).ok().flatten() else {
            self.show_notice("Playlist not found.", NoticeSeverity::Warning);
            return;
        };
        let paths: Vec<String> = playlist
            .paths
            .into_iter()
            .filter(|p| music_player_core::cue::playable_exists(p))
            .collect();
        self.play_collection(paths, shuffle);
    }

    pub(crate) fn play_collection(&mut self, paths: Vec<String>, shuffle: bool) {
        if paths.is_empty() {
            self.show_notice(
                "No tracks are available to play.",
                NoticeSeverity::Warning,
            );
            return;
        }
        let effective_shuffle = shuffle || self.coordinator.queue().shuffle;
        let mut ordered = paths;
        if effective_shuffle && ordered.len() > 1 {
            use std::collections::hash_map::DefaultHasher;
            use std::hash::{Hash, Hasher};
            let mut h = DefaultHasher::new();
            std::time::SystemTime::now().hash(&mut h);
            let pick = (h.finish() as usize) % ordered.len();
            if pick != 0 {
                ordered.swap(0, pick);
            }
        }
        let track = match self.store.get_track(&ordered[0]) {
            Ok(Some(track)) => track,
            Ok(None) => {
                self.show_notice("The first track is no longer in your library.", NoticeSeverity::Warning);
                return;
            }
            Err(error) => {
                self.show_notice(format!("Could not open the first track ({error})."), NoticeSeverity::Error);
                return;
            }
        };
        self.cancel_crossfade();
        self.view_paths = ordered.clone();
        self.coordinator.queue_mut().replace(ordered, Some(0));
        if effective_shuffle {
            self.coordinator.queue_mut().shuffle_upcoming(1);
        }
        self.play_track(track, false, Some(0));
    }

    // ---- Context menu -------------------------------------------------------

    pub(crate) fn open_context_menu(&mut self, id: &str, x: i32, y: i32) {
        self.context_target = Some(id.to_string());
        let has_art = self
            .track_by_id(id)
            .and_then(|t| t.artwork_path)
            .map(|p| Path::new(&p).is_file())
            .unwrap_or(false);

        let menu_defs = vec![
            ("Play", false, false, true),
            ("Play next", false, false, true),
            ("Add to queue", false, false, true),
            ("Add to playlist", false, false, true),
            ("Create playlist with this song…", false, false, true),
            ("Toggle favorite", false, false, true),
            ("Set rating…", false, false, true),
            ("—", false, true, false),
            ("Lyrics", false, false, true),
            ("Find lyrics…", false, false, true),
            ("Edit lyrics…", false, false, true),
            ("Edit tags", false, false, true),
            ("Restore previous tags", false, false, true),
            ("Track details", false, false, true),
            ("Show in File Explorer", false, false, true),
            ("Save artwork to Documents", false, false, has_art),
            ("—", false, true, false),
            ("Convert to FLAC…", false, false, true),
            ("Convert to MP3…", false, false, true),
            ("Convert to WAV…", false, false, true),
            ("Convert to Opus…", false, false, true),
            ("Choose FFmpeg…", false, false, true),
        ];

        let items: Vec<ContextMenuItem> = menu_defs
            .into_iter()
            .map(|(label, danger, separator, enabled)| ContextMenuItem {
                label: ss(label),
                danger,
                separator,
                enabled,
            })
            .collect();
        let state = self.ui.global::<State>();
        state.set_context_items(ui_model(items).into());
        state.set_context_x(if x > 0 { x as f32 } else { 240.0 });
        state.set_context_y(if y > 0 { y as f32 } else { 140.0 });
        state.set_context_visible(true);
    }

    pub(crate) fn context_action(&mut self, index: usize) {
        let Some(id) = self.context_target.clone() else {
            return;
        };
        self.ui.global::<State>().set_context_visible(false);
        match index {
            0 => {
                if let Some(t) = self.track_by_id(&id) {
                    let mut paths = self.context_paths_for_track_play(&t);
                    let shuffle = self.coordinator.queue().shuffle;
                    let q_idx = if shuffle {
                        if let Some(pos) =
                            paths.iter().position(|p| p.eq_ignore_ascii_case(&t.path))
                        {
                            paths.remove(pos);
                        }
                        paths.insert(0, t.path.clone());
                        self.coordinator.queue_mut().replace(paths, Some(0));
                        self.coordinator.queue_mut().shuffle_upcoming(1);
                        Some(0)
                    } else {
                        let pos = paths.iter().position(|p| p.eq_ignore_ascii_case(&t.path));
                        self.coordinator.queue_mut().replace(paths, pos);
                        pos
                    };
                    self.play_track(t, false, q_idx);
                }
            }
            1 => {
                if let Some(t) = self.track_by_id(&id) {
                    let current = self.current.as_ref().map(|c| c.path.as_str());
                    self.coordinator.queue_mut().insert_next(t.path, current);
                    self.publish_queue(true);
                    self.save_session();
                }
            }
            2 => {
                if let Some(t) = self.track_by_id(&id) {
                    let current = self.current.as_ref().map(|c| c.path.as_str());
                    self.coordinator.queue_mut().append_one(t.path, current);
                    self.publish_queue(true);
                    self.save_session();
                }
            }
            3 => self.open_add_to_playlist(&id),
            4 => {
                if let Some(t) = self.track_by_id(&id) {
                    self.pending_external_playlist_paths = Some(vec![t.path.clone()]);
                    self.open_modal("new-playlist");
                    let state = self.ui.global::<State>();
                    state.set_modal_text(ss(format!("{} Mix", t.title)));
                    state.set_modal_title(ss("Create playlist from track"));
                }
            }
            5 => self.toggle_favorite(&id),
            6 => {
                let current_rating = self.track_by_id(&id).map(|t| t.rating as i32).unwrap_or(0);
                self.ui.global::<State>().set_rate_value(current_rating);
                self.open_modal("rating");
            }
            8 => self.set_view("Lyrics", "", "", ""),
            9 => self.open_find_lyrics(&id),
            10 => {
                self.edit_target = self.track_by_id(&id).map(|t| t.path.clone());
                self.open_edit_lyrics();
            }
            11 => self.open_tags(&id),
            12 => {
                if let Some(t) = self.track_by_id(&id) {
                    let backups = TagEditor::new(tag_backups_dir()).list_backups(&t.path);
                    let choices: Vec<SharedString> = backups
                        .iter()
                        .map(|b| ss(file_name(&b.backup_path)))
                        .collect();
                    self.confirm_action = Some(ConfirmAction::RestoreBackup(
                        backups
                            .first()
                            .map(|b| b.backup_path.clone())
                            .unwrap_or_default(),
                    ));
                    {
                        let state = self.ui.global::<State>();
                        state.set_confirm_message(ss("Restore the most recent tag backup?"));
                        state.set_confirm_button_label(ss("Restore"));
                        state.set_confirm_has_choices(false);
                        state.set_confirm_choices(ui_model(choices).into());
                        state.set_confirm_danger(true);
                    }
                    self.open_modal("confirm");
                    self.ui
                        .global::<State>()
                        .set_modal_title(ss("Restore previous tags?"));
                }
            }
            13 => self.open_details(&id),
            14 => {
                if let Some(t) = self.track_by_id(&id) {
                    open_in_explorer(&t.path);
                }
            }
            15 => self.save_track_artwork(&id),
            17 => self.convert_track(&id, music_player_core::audio::ConversionFormat::Flac),
            18 => self.convert_track(&id, music_player_core::audio::ConversionFormat::Mp3),
            19 => self.convert_track(&id, music_player_core::audio::ConversionFormat::Wav),
            20 => self.convert_track(&id, music_player_core::audio::ConversionFormat::Opus),
            21 => {
                if let Some(path) =
                    native_io::pick_file("Choose FFmpeg executable (ffmpeg.exe)|ffmpeg.exe")
                {
                    self.settings.set_raw("ffmpeg-path", &path);
                    self.show_notice("FFmpeg location saved.", NoticeSeverity::Success);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn convert_track(
        &mut self,
        id: &str,
        format: music_player_core::audio::ConversionFormat,
    ) {
        let Some(track) = self.track_by_id(id) else {
            return;
        };
        let source = PathBuf::from(&track.path);
        let saved = self
            .settings
            .raw("ffmpeg-path")
            .map(PathBuf::from)
            .filter(|p| p.is_file());
        let beside_app = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("ffmpeg.exe")))
            .filter(|p| p.is_file());
        let on_path = std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|dir| dir.join("ffmpeg.exe"))
                .find(|p| p.is_file())
        });
        let ffmpeg = saved.or(beside_app).or(on_path).or_else(|| {
            native_io::pick_file("Choose FFmpeg executable (ffmpeg.exe)|ffmpeg.exe")
                .map(PathBuf::from)
        });
        let Some(ffmpeg) = ffmpeg else {
            self.show_notice(
                "Conversion needs FFmpeg. Select ffmpeg.exe to use the converter.",
                NoticeSeverity::Warning,
            );
            return;
        };
        self.settings
            .set_raw("ffmpeg-path", &ffmpeg.to_string_lossy());
        let stem = source
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("converted");
        let extension = format.extension();
        let default_name = format!("{stem}.{extension}");
        let filter = format!(
            "{} audio (*.{extension})|*.{extension}",
            extension.to_ascii_uppercase()
        );
        let Some(output) = native_io::save_file(&default_name, &filter) else {
            return;
        };
        let mut output = PathBuf::from(output);
        if output.extension().is_none() {
            output.set_extension(extension);
        }
        self.show_notice(
            "Converting audio in the background…",
            NoticeSeverity::Informational,
        );
        let result = std::thread::Builder::new()
            .name("audio-conversion".into())
            .spawn(move || {
                let outcome =
                    music_player_core::audio::convert_audio(&ffmpeg, &source, &output, format);
                let _ = slint::invoke_from_event_loop(move || {
                    crate::with_app(|app| match outcome {
                        Ok(()) => app.show_notice(
                            &format!("Converted audio saved to {}", output.display()),
                            NoticeSeverity::Success,
                        ),
                        Err(error) => {
                            LocalAppLog::shared().error(
                                "conversion",
                                "Audio conversion failed",
                                Some(&error),
                            );
                            app.show_notice(
                                &format!("Audio conversion failed: {error}"),
                                NoticeSeverity::Error,
                            );
                        }
                    });
                });
            });
        if let Err(error) = result {
            self.show_notice(
                &format!("Could not start conversion: {error}"),
                NoticeSeverity::Error,
            );
        }
    }

    // ---- Modals -------------------------------------------------------------

    pub(crate) fn open_add_to_playlist(&mut self, id: &str) {
        self.add_playlist_track = Some(id.to_string());
        let state = self.ui.global::<State>();
        state.set_add_to_playlist_id(ss(id));
        state.set_context_visible(false);
        self.open_modal("add-to-playlist");
    }

    pub(crate) fn open_modal(&mut self, name: &str) {
        let title = match name {
            "tags" => "Edit tags",
            "details" => "Track details",
            "find-lyrics" => "Find lyrics",
            "share-lyrics" => "Share lyrics card",
            "edit-lyrics" => "Edit lyrics",
            "folders" => "Library folders",
            "exclusions" => "Scan exclusions",
            "add-to-playlist" => "Add to playlist",
            "new-playlist" => "New playlist",
            "rename-playlist" => "Rename playlist",
            "save-preset" => "Save equalizer preset",
            "confirm" => "Confirm",
            "rating" => "Set rating",
            "duplicate-locations" => "Duplicate locations",
            "reset" => "Reset UI settings",
            "update" => "Update available",
            "help" => "Help & keyboard shortcuts",
            _ => name,
        };
        let state = self.ui.global::<State>();
        if name == "reset" {
            state.set_reset_appearance(true);
            state.set_reset_playback(true);
            state.set_reset_library(true);
        } else if name == "new-playlist" || name == "save-preset" {
            state.set_modal_text(ss(""));
        } else if name == "rename-playlist" {
            let current = state.get_playlist_name().to_string();
            state.set_modal_text(ss(current));
        }
        if name != "confirm" {
            state.set_confirm_button_label(ss("Confirm"));
        }
        state.set_modal(ss(name));
        state.set_modal_title(ss(title));
    }

    pub(crate) fn close_modal(&mut self) {
        let state = self.ui.global::<State>();
        state.set_modal(ss(""));
        state.set_suppress_row_context(false);
        state.set_confirm_danger(false);
        state.set_confirm_button_label(ss("Confirm"));
        state.set_confirm_has_choices(false);
        self.confirm_action = None;
        self.edit_target = None;
        self.edit_lyrics_original.clear();
        self.lyric_edits.clear();
        self.lyric_revision = 0;
        self.add_playlist_track = None;
        self.pending_external_playlist_paths = None;
    }

    pub(crate) fn open_details(&mut self, id: &str) {
        let Some(track) = self.track_by_id(id) else {
            return;
        };
        let clean_path = music_player_core::normalize_windows_path_str(&track.path);
        self.details_target = Some(track.path.clone());
        let details = self
            .metadata_engine
            .inspect_file(Path::new(&track.path))
            .ok();
        let mut rows = vec![
            DetailRowItem {
                label: ss("File"),
                value: ss(file_name(&clean_path)),
            },
            DetailRowItem {
                label: ss("Location"),
                value: ss(&clean_path),
            },
            DetailRowItem {
                label: ss("Title"),
                value: ss(&track.title),
            },
            DetailRowItem {
                label: ss("Artist"),
                value: ss(&track.artist),
            },
            DetailRowItem {
                label: ss("Album"),
                value: ss(&track.album),
            },
            DetailRowItem {
                label: ss("Album artist"),
                value: ss(&track.album_artist),
            },
            DetailRowItem {
                label: ss("Genre"),
                value: ss(&track.genre),
            },
            DetailRowItem {
                label: ss("Year"),
                value: ss(track.year.to_string()),
            },
            DetailRowItem {
                label: ss("Duration"),
                value: ss(fmt_time(track.duration_ms)),
            },
            DetailRowItem {
                label: ss("Size"),
                value: ss(format!("{:.1} MB", track.file_size as f64 / 1_048_576.0)),
            },
        ];
        if let Some(d) = details {
            rows.push(DetailRowItem {
                label: ss("Container"),
                value: ss(d.container),
            });
            rows.push(DetailRowItem {
                label: ss("Bitrate"),
                value: ss(format!("{} kbps", d.bitrate_kbps)),
            });
        }
        let additional: Vec<DetailRowItem> =
            read_additional_standard_fields(Path::new(&track.path))
                .into_iter()
                .map(|(k, v)| DetailRowItem {
                    label: ss(k),
                    value: ss(v),
                })
                .collect();
        let custom: Vec<DetailRowItem> = read_custom_fields(Path::new(&track.path))
            .into_iter()
            .map(|(k, v)| DetailRowItem {
                label: ss(k),
                value: ss(v),
            })
            .collect();
        let backups: Vec<BackupItem> = TagEditor::new(tag_backups_dir())
            .list_backups(&track.path)
            .into_iter()
            .map(|b| BackupItem {
                label: ss(file_name(&b.backup_path)),
            })
            .collect();
        let has_art = track
            .artwork_path
            .as_deref()
            .map(|p| Path::new(p).is_file())
            .unwrap_or(false);
        let state = self.ui.global::<State>();
        state.set_detail_rows(ui_model(rows).into());
        state.set_detail_additional(ui_model(additional).into());
        state.set_detail_custom(ui_model(custom).into());
        state.set_detail_backups(ui_model(backups).into());
        state.set_details_has_artwork(has_art);
        self.open_modal("details");
    }

    pub(crate) fn edit_tags_from_details(&mut self) {
        let Some(path) = self.details_target.clone() else {
            return;
        };
        let id = music_player_core::track_id_for_path(&path);
        self.id_to_path.insert(id.clone(), path);
        self.open_tags(&id);
    }

    pub(crate) fn save_track_artwork(&mut self, id: &str) {
        let track = if !id.is_empty() {
            self.track_by_id(id)
        } else if self.ui.global::<State>().get_modal() == "tags" {
            self.tags_target
                .clone()
                .and_then(|p| self.resolve_track(&p))
        } else if let Some(path) = self.details_target.clone() {
            self.resolve_track(&path)
        } else {
            self.current.clone()
        };
        let Some(track) = track else {
            return;
        };
        let mut art_file: Option<PathBuf> = if self.ui.global::<State>().get_modal() == "tags" {
            self.tags_pending_artwork
                .as_deref()
                .map(PathBuf::from)
                .filter(|p| p.is_file())
        } else {
            None
        };
        if art_file.is_none() {
            art_file = track
                .artwork_path
                .as_deref()
                .map(PathBuf::from)
                .filter(|p| p.is_file());
        }
        if art_file.is_none() {
            if let Ok(meta) = self
                .metadata_engine
                .read_metadata(Path::new(&track.path), Some(&artwork_cache_dir()))
            {
                art_file = meta.artwork_path.map(PathBuf::from).filter(|p| p.is_file());
            }
        }
        if art_file.is_none() && self.is_video_path(&track.path) {
            art_file =
                native_io::extract_video_thumbnail(Path::new(&track.path), &artwork_cache_dir())
                    .map(PathBuf::from)
                    .filter(|p| p.is_file());
        }
        let Some(src) = art_file else {
            self.show_notice(
                "This track does not have embedded or cached artwork to save.",
                NoticeSeverity::Warning,
            );
            return;
        };
        let save_result = if id.is_empty() {
            let extension = src
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("jpg");
            let mut default_name: String = track
                .title
                .chars()
                .map(|character| {
                    if matches!(
                        character,
                        '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                    ) || character.is_control()
                    {
                        '_'
                    } else {
                        character
                    }
                })
                .collect();
            default_name = default_name.trim().trim_end_matches('.').to_string();
            if default_name.is_empty() {
                default_name = "Artwork".to_string();
            }
            default_name.push('.');
            default_name.push_str(extension);
            let filter = format!("Artwork image (*.{extension})|*.{extension}");
            let Some(destination) = native_io::save_file(&default_name, &filter) else {
                return;
            };
            let mut destination = PathBuf::from(destination);
            if destination.extension().is_none() {
                destination.set_extension(extension);
            }
            std::fs::copy(&src, &destination).map(|_| destination)
        } else {
            native_io::save_artwork_to_documents(&track.title, &src)
        };

        match save_result {
            Ok(dest) => {
                self.show_notice(
                    format!("Saved artwork to {}", dest.display()),
                    NoticeSeverity::Success,
                );
            }
            Err(err) => {
                LocalAppLog::shared().error(
                    "artwork",
                    "Artwork export failed",
                    Some(&err.to_string()),
                );
                self.show_notice("Could not save the artwork file.", NoticeSeverity::Error);
            }
        }
    }

    pub(crate) fn open_tags(&mut self, id: &str) {
        let Some(track) = self.track_by_id(id) else {
            return;
        };
        self.tags_target = Some(track.path.clone());
        self.tags_pending_artwork = None;
        let tags = self
            .metadata_engine
            .read_metadata(Path::new(&track.path), Some(&artwork_cache_dir()))
            .unwrap_or_default();
        let state = self.ui.global::<State>();
        state.set_tags_title(ss(tags.title.unwrap_or_else(|| track.title.clone())));
        state.set_tags_artist(ss(tags.artist.unwrap_or_else(|| track.artist.clone())));
        state.set_tags_album(ss(tags.album.unwrap_or_else(|| track.album.clone())));
        state.set_tags_album_artist(ss(tags
            .album_artist
            .unwrap_or_else(|| track.album_artist.clone())));
        state.set_tags_genre(ss(tags.genre.unwrap_or_else(|| track.genre.clone())));
        state.set_tags_year(ss(if tags.year > 0 {
            tags.year.to_string()
        } else {
            track.year.to_string()
        }));
        state.set_tags_track(ss(if tags.track_number > 0 {
            tags.track_number.to_string()
        } else {
            String::new()
        }));
        let effective_artwork = tags.artwork_path.or_else(|| {
            track
                .artwork_path
                .clone()
                .filter(|p| Path::new(p).is_file())
        });
        state.set_tags_artwork_name(ss(effective_artwork
            .as_deref()
            .map(file_name)
            .unwrap_or_default()));
        state.set_tags_has_artwork(effective_artwork.is_some());
        let extension = Path::new(&track.path)
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let tags_write_supported = !matches!(extension.as_str(), "ogg" | "oga" | "opus");
        state.set_tags_write_supported(tags_write_supported);
        state.set_tags_format_note(ss(if tags_write_supported {
            music_player_core::custom_field_format(Path::new(&track.path)).unwrap_or("")
        } else {
            "Tag editing is unavailable for OGG, OGA, and Opus files"
        }));
        self.tags_additional = read_additional_standard_fields(Path::new(&track.path))
            .into_iter()
            .collect();
        self.tags_custom = read_custom_fields(Path::new(&track.path))
            .into_iter()
            .collect();
        self.publish_tag_fields();
        self.open_modal("tags");
    }

    pub(crate) fn publish_tag_fields(&mut self) {
        let additional: Vec<TagFieldItem> = self
            .tags_additional
            .iter()
            .map(|(k, v)| TagFieldItem {
                key: ss(k),
                value: ss(v),
            })
            .collect();
        let custom: Vec<TagFieldItem> = self
            .tags_custom
            .iter()
            .map(|(k, v)| TagFieldItem {
                key: ss(k),
                value: ss(v),
            })
            .collect();
        let state = self.ui.global::<State>();
        state.set_tags_additional(ui_model(additional).into());
        state.set_tags_custom(ui_model(custom).into());
    }

    pub(crate) fn save_tags(&mut self) {
        let Some(path) = self.tags_target.clone() else {
            return;
        };
        let state = self.ui.global::<State>();
        let title = state.get_tags_title().to_string();
        let artist = state.get_tags_artist().to_string();
        let album = state.get_tags_album().to_string();
        let album_artist = state.get_tags_album_artist().to_string();
        let genre = state.get_tags_genre().to_string();
        let year = state.get_tags_year().to_string().parse().ok();
        let track_number = state.get_tags_track().to_string().parse().ok();
        let mut custom = std::collections::HashMap::new();
        for (k, v) in &self.tags_custom {
            if !k.trim().is_empty() {
                custom.insert(k.clone(), v.clone());
            }
        }
        let mut additional = std::collections::HashMap::new();
        for (k, v) in &self.tags_additional {
            additional.insert(k.clone(), v.clone());
        }
        let edit = TagEdit {
            title: Some(title),
            artist: Some(artist),
            album: Some(album),
            album_artist: Some(album_artist),
            genre: Some(genre),
            year,
            track_number,
            custom_fields: if custom.is_empty() {
                None
            } else {
                Some(custom)
            },
            additional_fields: if additional.is_empty() {
                None
            } else {
                Some(additional)
            },
            artwork_path: self.tags_pending_artwork.take(),
            ..TagEdit::default()
        };
        let max_bytes = self.settings.tag_backup_max_mb() * 1024 * 1024;
        let editor = TagEditor::new(tag_backups_dir()).with_max_total_bytes(max_bytes);
        let target_path = path.clone();
        let edit_clone = edit.clone();
        std::thread::Builder::new()
            .name("metadata-save".to_string())
            .spawn(move || {
                let outcome = editor
                    .save(&target_path, &edit_clone)
                    .map_err(|e| e.to_string());
                let _ = slint::invoke_from_event_loop(move || {
                    crate::with_app(|app| {
                        app.finish_save_tags(&target_path, &edit_clone, outcome);
                    });
                });
            })
            .ok();
    }

    pub(crate) fn finish_save_tags(
        &mut self,
        path: &str,
        edit: &TagEdit,
        result: Result<TagBackup, String>,
    ) {
        match result {
            Ok(backup) => {
                let snapshot = serde_json::to_string(edit).unwrap_or_default();
                let _ = self.store.record_metadata_edit(
                    path,
                    "tags",
                    None,
                    None,
                    &snapshot,
                    Some(&backup.backup_path),
                );
                if edit.artwork_path.is_some() {
                    native_io::clear_memory_artwork_caches();
                }
                self.sync_track_after_tag_change(path, Some(edit));
                self.invalidate_duplicate_fingerprints();
                self.invalidate_view_caches();
                self.show_notice(
                    "Tags saved. A backup of the original was kept.",
                    NoticeSeverity::Success,
                );
                self.close_modal();
                self.publish_queue(true);
                self.refresh_playlists();
                self.refresh_view();
                self.load_roots();
                self.publish_about();
            }
            Err(err) => {
                LocalAppLog::shared().error("tags", "save failed", Some(&err));
                self.show_notice(
                    "Tags could not be saved. See Settings → Open log folder for details.",
                    NoticeSeverity::Error,
                );
            }
        }
    }

    pub(crate) fn restore_backup(&mut self, path: &str) {
        let Some(target) = self.tags_target.clone().or_else(|| {
            self.context_target
                .as_ref()
                .and_then(|id| self.id_to_path.get(id).cloned())
        }) else {
            return;
        };
        let Some(backups) = TagEditor::new(tag_backups_dir())
            .list_backups(&target)
            .into_iter()
            .find(|b| b.backup_path == path || file_name(&b.backup_path) == file_name(path))
        else {
            return;
        };
        match TagEditor::new(tag_backups_dir()).restore(&backups) {
            Ok(restored) => {
                let _ = self.store.record_metadata_edit(
                    &target,
                    "restore",
                    None,
                    None,
                    "{}",
                    Some(&restored.backup_path),
                );
                native_io::clear_memory_artwork_caches();
                self.sync_track_after_tag_change(&target, None);
                self.invalidate_duplicate_fingerprints();
                self.invalidate_view_caches();
                self.show_notice("Tag backup restored.", NoticeSeverity::Success);
                self.close_modal();
                self.publish_queue(true);
                self.refresh_playlists();
                self.refresh_view();
            }
            Err(err) => {
                LocalAppLog::shared().error("tags", "restore failed", Some(&err));
                self.show_notice("Could not restore the tag backup.", NoticeSeverity::Error);
            }
        }
    }

    /// Refreshes SQLite, in-memory track/artwork caches, currently-playing UI,
    /// and the active v1/v2 theme immediately after tags or artwork change.
    pub(crate) fn sync_track_after_tag_change(&mut self, path: &str, edit: Option<&TagEdit>) {
        let mut updated = self
            .store
            .get_track(path)
            .ok()
            .flatten()
            .unwrap_or_else(|| Track::unavailable_placeholder(path));
        if let Some(e) = edit {
            if let Some(v) = &e.title {
                updated.title = v.clone();
            }
            if let Some(v) = &e.artist {
                updated.artist = v.clone();
            }
            if let Some(v) = &e.album {
                updated.album = v.clone();
            }
            if let Some(v) = &e.album_artist {
                updated.album_artist = v.clone();
            }
            if let Some(v) = &e.genre {
                updated.genre = v.clone();
            }
            if let Some(y) = e.year {
                updated.year = y;
            }
            if let Some(n) = e.track_number {
                updated.track_number = n;
            }
        }
        if let Ok(fresh) = self
            .metadata_engine
            .read_metadata(Path::new(path), Some(&artwork_cache_dir()))
        {
            if edit.is_none() {
                if let Some(v) = fresh.title {
                    updated.title = v;
                }
                if let Some(v) = fresh.artist {
                    updated.artist = v;
                }
                if let Some(v) = fresh.album {
                    updated.album = v;
                }
                if let Some(v) = fresh.album_artist {
                    updated.album_artist = v;
                }
                if let Some(v) = fresh.genre {
                    updated.genre = v;
                }
                if fresh.year > 0 {
                    updated.year = fresh.year;
                }
                if fresh.track_number > 0 {
                    updated.track_number = fresh.track_number;
                }
            }
            if fresh.artwork_path.is_some() || !self.is_video_path(path) {
                updated.artwork_path = fresh.artwork_path;
            }
            updated.has_lyrics = fresh.has_lyrics;
        }
        if let Ok(details) = self.metadata_engine.inspect_file(Path::new(path)) {
            updated.file_size = details.file_size;
            updated.modified_utc = details.modified_utc;
            updated.duration_ms = details.duration_ms;
        }
        let _ = self.store.upsert_track(&updated);
        self.track_cache.insert(path.to_string(), updated.clone());
        let is_current = self
            .current
            .as_ref()
            .map(|c| c.path.eq_ignore_ascii_case(path))
            .unwrap_or(false);
        if is_current {
            self.update_current_track(&updated);
            self.publish_playback();
            self.publish_appearance();
        }
    }

    pub(crate) fn open_find_lyrics(&mut self, id: &str) {
        let track = if !id.is_empty() {
            self.track_by_id(id)
        } else if let Some(path) = &self.lyrics_target {
            self.track_by_id(path)
        } else if let Some(current) = &self.current {
            Some(current.clone())
        } else {
            None
        };
        let Some(track) = track else {
            return;
        };
        self.lyrics_target = Some(track.path.clone());
        self.lyrics_rx = None;
        let state = self.ui.global::<State>();
        state.set_lyrics_searching(false);
        state.set_find_lyrics_title(ss(&track.title));
        state.set_find_lyrics_artist(ss(&track.artist));
        state.set_lyrics_search_provider(ss(self.active_lyrics_provider()));
        state.set_lyrics_search_timing(ss(if self.active_lyrics_style() == "Word by word" {
            "Word by word"
        } else {
            "Line by line"
        }));
        state.set_lyrics_results(ui_model(Vec::<LyricResultItem>::new()).into());
        state.set_lyrics_search_status(ss(""));
        self.open_modal("find-lyrics");
        self.find_lyrics();
    }

    pub(crate) fn find_lyrics(&mut self) {
        let state = self.ui.global::<State>();
        if self.lyrics_rx.is_some() {
            return;
        }
        let title = state.get_find_lyrics_title().to_string();
        let artist = state.get_find_lyrics_artist().to_string();
        let selected_profile = state.get_lyrics_search_provider().to_string();
        let profile = if music_player_core::lyrics::providers::PROVIDER_OPTIONS
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(&selected_profile))
        {
            selected_profile
        } else {
            self.active_lyrics_provider()
        };
        let mut track = self
            .current
            .clone()
            .filter(|track| self.lyrics_target.as_deref() == Some(track.path.as_str()))
            .or_else(|| {
                self.lyrics_target
                    .as_deref()
                    .and_then(|path| self.store.get_track(path).ok().flatten())
            });
        let Some(mut track) = track.take() else {
            state.set_lyrics_searching(false);
            state.set_lyrics_search_status(ss("The selected track is no longer in the library."));
            return;
        };
        track.title = title.clone();
        track.artist = artist.clone();
        state.set_lyrics_searching(true);
        state.set_lyrics_results(ui_model(Vec::<LyricResultItem>::new()).into());
        state.set_lyrics_search_status(ss(format!("Searching {profile}…")));
        music_player_core::LocalAppLog::shared().info(
            "lyrics-search",
            &format!("Started manual lyrics lookup via {profile} and fallback sources."),
        );
        let prefer_word_timing = state.get_lyrics_search_timing() == "Word by word";
        let (tx, rx) = mpsc::channel();
        self.lyrics_rx = Some(rx);
        self.lyrics_results.clear();
        std::thread::spawn(move || {
            let search = || {
                let mut client = LrclibSearchClient::new();
                if profile == "LRCLIB" || profile == "LRCLIB + lyrics.ovh" {
                    match client.search(&title, &artist) {
                        Ok(results) if !results.is_empty() => {
                            let has_word_timing = results.iter().any(|result| {
                                result.synced_lyrics.as_deref().is_some_and(
                                    music_player_core::lyrics::providers::has_word_timing,
                                )
                            });
                            let all_censored = results.iter().all(|result| {
                                [result.synced_lyrics.as_deref(), result.plain_lyrics.as_deref()]
                                    .into_iter().flatten().filter(|raw| !raw.trim().is_empty())
                                    .all(music_player_core::lyrics::is_censored_lyrics)
                            });
                            if all_censored || (prefer_word_timing && !has_word_timing) {
                                music_player_core::lyrics::providers::search_with_timing_preference(
                                    &mut client,
                                    &track,
                                    &profile,
                                    prefer_word_timing,
                                )
                                .map(|matched| {
                                    match matched {
                                        Some(item)
                                            if !music_player_core::lyrics::is_censored_lyrics(&item.raw)
                                                && (all_censored || music_player_core::lyrics::providers::has_word_timing(&item.raw)) => vec![item.result],
                                        _ => results,
                                    }
                                })
                            } else {
                                Ok(results)
                            }
                        }
                        _ => music_player_core::lyrics::providers::search_with_timing_preference(
                            &mut client,
                            &track,
                            &profile,
                            prefer_word_timing,
                        )
                        .map(|matched| matched.map(|item| vec![item.result]).unwrap_or_default()),
                    }
                } else {
                    music_player_core::lyrics::providers::search_with_timing_preference(
                        &mut client,
                        &track,
                        &profile,
                        prefer_word_timing,
                    )
                    .map(|matched| matched.map(|item| vec![item.result]).unwrap_or_default())
                }
            };

            // A manual search is user initiated, so recover from a transient
            // provider failure (or a failed provider hidden by its fallback) with
            // a small bounded retry. Automatic playback lookups have their own
            // longer backoff in the controller.
            let mut results = search();
            let mut empty_result_retries = 0;
            for attempt in 1..=2 {
                let failed = results.is_err();
                let empty = results.as_ref().is_ok_and(Vec::is_empty);
                if !failed && (!empty || empty_result_retries >= 2) {
                    break;
                }
                if empty {
                    empty_result_retries += 1;
                }
                let delay = if attempt == 1 {
                    std::time::Duration::from_secs(1)
                } else {
                    std::time::Duration::from_secs(3)
                };
                music_player_core::LocalAppLog::shared().warning(
                    "lyrics-search",
                    &format!(
                        "Retrying manual lookup via {profile} ({attempt}/2) after {}.",
                        if failed {
                            "a provider request failed"
                        } else {
                            "no provider returned lyrics"
                        }
                    ),
                );
                std::thread::sleep(delay);
                results = search();
            }
            let _ = tx.send(results);
            let _ = slint::invoke_from_event_loop(|| {
                crate::with_app(|app| {
                    app.poll_lyrics_search();
                });
            });
        });
    }

    pub(crate) fn select_lyrics_search_provider(&mut self, profile: &str) {
        if self.ui.global::<State>().get_lyrics_searching() {
            return;
        }
        if music_player_core::lyrics::providers::PROVIDER_OPTIONS
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(profile))
        {
            self.ui
                .global::<State>()
                .set_lyrics_search_provider(ss(profile));
        }
    }

    pub(crate) fn use_lyric_result(&mut self, id: &str, timed: bool) {
        let Some(result) = self
            .lyrics_results
            .iter()
            .find(|r| r.id.to_string() == id)
            .cloned()
        else {
            return;
        };
        let text = if timed {
            result.synced_lyrics.clone().unwrap_or_default()
        } else {
            result.plain_lyrics.clone().unwrap_or_default()
        };
        if text.trim().is_empty() {
            return;
        }
        let Some(path) = self.lyrics_target.clone() else {
            return;
        };
        let fell_back = match self.save_lyrics_for_path(&path, &text, self.should_embed_lyrics()) {
            Ok(fell_back) => fell_back,
            Err(error) => {
                self.show_notice(format!("Could not save lyrics: {error}"), NoticeSeverity::Error);
                return;
            }
        };
        self.update_persisted_lyrics_status(&path, true);
        self.lyrics_retry_schedule.remove(&path.to_lowercase());
        self.lyrics_cache.remove(&path);
        if let Ok(Some(track)) = self.store.get_track(&path) {
            self.load_lyrics(&track);
        }
        self.close_modal();
        if fell_back {
            self.show_notice(
                "Could not embed lyrics. Saved them beside the audio file instead.",
                NoticeSeverity::Warning,
            );
        } else {
            self.show_notice("Lyrics saved.", NoticeSeverity::Success);
        }
    }

    pub(crate) fn open_edit_lyrics(&mut self) {
        let Some(path) = self
            .lyrics_target
            .clone()
            .or_else(|| self.current.as_ref().map(|t| t.path.clone()))
        else {
            return;
        };
        self.edit_target = Some(path.clone());
        let saved = self.store.cached_lyrics(&path).ok().flatten()
            .filter(|entry| entry.pinned)
            .map(|entry| entry.raw);
        let displayed = self.current.as_ref().filter(|track| track.path == path)
            .and_then(|_| self.lyrics_raw.clone());
        let sidecar = read_sidecar(&path);
        let sidecar_timed = sidecar
            .as_deref()
            .map(|s| !music_player_core::lyrics::parse_lyrics(s).lines.is_empty())
            .unwrap_or(false);
        let embedded = if sidecar_timed {
            None
        } else {
            self.metadata_engine
                .read_metadata(Path::new(&path), None)
                .ok()
                .and_then(|t| t.lyrics)
                .filter(|l| !l.trim().is_empty())
        };
        let embedded_timed = embedded
            .as_deref()
            .map(|s| !music_player_core::lyrics::parse_lyrics(s).lines.is_empty())
            .unwrap_or(false);
        let (text, source) = if let Some(text) = saved {
            (text, "saved selection")
        } else if let Some(text) = displayed {
            (text, "currently loaded lyrics")
        } else if sidecar_timed {
            (sidecar.unwrap(), "sidecar file")
        } else if embedded_timed {
            (embedded.unwrap(), "embedded tags")
        } else if let Some(s) = sidecar {
            (s, "sidecar file")
        } else if let Some(e) = embedded {
            (e, "embedded tags")
        } else if let Some(raw) = &self.lyrics_raw {
            (raw.clone(), "currently loaded lyrics")
        } else if let Some(doc) = &self.lyrics_doc {
            (
                music_player_core::lyrics::format_lrc(doc),
                "currently loaded lyrics",
            )
        } else {
            (String::new(), "no existing lyrics")
        };
        let state = self.ui.global::<State>();
        self.edit_lyrics_original = music_player_core::lyrics::editable_lyrics(&text);
        state.set_edit_lyrics_text(ss(&self.edit_lyrics_original));
        state.set_edit_lyrics_source_label(ss(format!("Source: {}", source)));
        state.set_edit_lyrics_sidecar(!self.should_embed_lyrics());
        state.set_edit_lyrics_offset(ss(music_player_core::lyrics::parse_lyrics(&text).offset_ms.to_string()));
        self.lyric_edits.clear();
        self.lyric_revision = 0;
        self.record_lyric_edit(0);
        self.open_modal("edit-lyrics");
    }

    pub(crate) fn save_lyrics_modal(&mut self) {
        let Some(path) = self.edit_target.clone() else {
            return;
        };
        let state = self.ui.global::<State>();
        let text = state.get_edit_lyrics_text().to_string();
        let input = state.get_edit_lyrics_offset().to_string();
        let offset = if input.trim().is_empty() {
            0
        } else if let Ok(offset) = input.trim().parse::<i64>() {
            offset
        } else {
            self.show_notice("Enter a whole number of milliseconds, such as -250 or 500.", NoticeSeverity::Warning);
            return;
        };
        if offset != 0 && music_player_core::lyrics::parse_lyrics(&text).lines.is_empty() {
            self.show_notice("An offset needs timestamped lyrics.", NoticeSeverity::Warning);
            return;
        }
        let sidecar = state.get_edit_lyrics_sidecar();
        let text = music_player_core::lyrics::apply_lyrics_offset(&text, offset);
        self.settings.set_raw(
            music_player_core::settings::keys::LYRICS_STORAGE_MODE,
            if sidecar { "sidecar" } else { "embed" },
        );
        let fell_back = match self.save_lyrics_for_path(&path, &text, !sidecar) {
            Ok(fell_back) => fell_back,
            Err(error) => {
                self.show_notice(format!("Could not save lyrics: {error}"), NoticeSeverity::Error);
                return;
            }
        };
        let has_lyrics = !text.trim().is_empty();
        self.update_persisted_lyrics_status(&path, has_lyrics);
        self.lyrics_retry_schedule.remove(&path.to_lowercase());
        self.lyrics_cache.remove(&path);
        if let Ok(Some(track)) = self.store.get_track(&path) {
            self.load_lyrics(&track);
        }
        self.close_modal();
        if fell_back {
            self.show_notice(
                "Could not embed lyrics. Saved them beside the audio file instead.",
                NoticeSeverity::Warning,
            );
        } else {
            self.show_notice("Lyrics saved.", NoticeSeverity::Success);
        }
    }

    pub(crate) fn preview_lyric_calibration(&mut self) {
        let text = self.ui.global::<State>().get_edit_lyrics_text().to_string();
        match music_player_core::lyrics::calibrate_lrc(&self.edit_lyrics_original, &text) {
            Ok(preview) if preview == text => {
                self.show_notice("Change one line start time first.", NoticeSeverity::Informational);
            }
            Ok(preview) => {
                self.ui.global::<State>().set_edit_lyrics_text(ss(&preview));
                self.edit_lyrics_original = preview;
                self.show_notice("Timestamp shift previewed. Save lyrics to keep it.", NoticeSeverity::Success);
            }
            Err(error) => self.show_notice(error, NoticeSeverity::Warning),
        }
    }

    pub(crate) fn open_share_lyrics_modal(&mut self) {
        if self.current.is_none() {
            self.show_notice(
                "Play a song before sharing lyrics.",
                NoticeSeverity::Warning,
            );
            return;
        }
        let quote_lines: Vec<String> = self
            .lyrics_display_lines
            .iter()
            .filter(|line| line.selected)
            .map(|line| line.text.to_string())
            .collect();
        if quote_lines.is_empty() {
            self.show_notice(
                "Select lyric lines to create a share card.",
                NoticeSeverity::Warning,
            );
            return;
        }
        let state = self.ui.global::<State>();
        state.set_share_lyrics_preview(ss(quote_lines.join("\n")));
        self.open_modal("share-lyrics");
    }

    pub(crate) fn export_lyrics_share_card(&mut self) {
        let Some(track) = self.current.clone() else {
            self.show_notice(
                "Play a song before sharing lyrics.",
                NoticeSeverity::Warning,
            );
            return;
        };
        let mut timing = Vec::new();
        let quote_lines: Vec<String> = self
            .lyrics_display_lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.selected)
            .map(|(index, line)| {
                timing.push(self.lyrics_doc.as_ref().and_then(|doc| doc.lines.get(index)).cloned());
                line.text.to_string()
            })
            .collect();
        let offset_ms = self.lyrics_doc.as_ref().map_or(0, |doc| doc.offset_ms);
        if quote_lines.is_empty() {
            self.show_notice(
                "Select lyric lines to create a share card.",
                NoticeSeverity::Warning,
            );
            return;
        }

        let safe_title: String = track
            .title
            .chars()
            .map(|character| {
                if matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                ) || character.is_control()
                {
                    '_'
                } else {
                    character
                }
            })
            .collect();
        let default_name = format!("{} - Lyrics.png", safe_title.trim().trim_end_matches('.'));
        let Some(folder) = native_io::pick_folder() else {
            return;
        };
        let destination = PathBuf::from(folder).join(default_name);
        let state = self.ui.global::<State>();
        let accent = state.get_accent().to_argb_u8();
        let options = crate::lyrics_share::ShareCardOptions {
            accent: [accent.red, accent.green, accent.blue],
            theme: crate::lyrics_share::ShareCardTheme::from_label(
                &state.get_share_lyrics_theme(),
            ),
            size: crate::lyrics_share::ShareCardSize::from_label(
                &state.get_share_lyrics_size(),
            ),
            show_brand: state.get_share_lyrics_show_brand(),
        };
        self.close_modal();
        self.show_notice("Preparing lyric share card…", NoticeSeverity::Informational);
        std::thread::spawn(move || {
            let result = crate::lyrics_share::export_card(
                &destination, &track, &quote_lines, &timing, offset_ms, &options,
            );
            let _ = slint::invoke_from_event_loop(move || {
                use crate::lyrics_share::ShareExport;
                crate::with_app(|app| match result {
                    Ok(ShareExport::Saved(path)) => {
                        let destination_label = path.display();
                        music_player_core::LocalAppLog::shared().info(
                            "lyrics-share",
                            &format!("Saved lyric share image to {destination_label}"),
                        );
                        app.show_notice(
                            format!("Saved lyric card to {destination_label}"),
                            NoticeSeverity::Success,
                        );
                    }
                    Ok(ShareExport::Identical(path)) => app.show_notice(
                        format!("An identical lyric card already exists at {}", path.display()),
                        NoticeSeverity::Informational,
                    ),
                    Err(error) => {
                        music_player_core::LocalAppLog::shared().error(
                            "lyrics-share",
                            &format!("Could not render or save the lyric share image: {error}"),
                            None,
                        );
                        app.show_notice(
                            format!("Could not save the lyric card: {error}"),
                            NoticeSeverity::Error,
                        );
                    }
                });
            });
        });
    }

    pub(crate) fn clear_saved_lyrics(&mut self) {
        self.ui.global::<State>().set_clearing_saved_lyrics(true);
        self.lyrics_request_generation = self.lyrics_request_generation.wrapping_add(1);
        let store = self.store.clone();
        let max_bytes = self.settings.tag_backup_max_mb() * 1024 * 1024;
        std::thread::spawn(move || {
            use music_player_core::lyrics::sidecar_path;
            let outcome = (|| -> Result<(usize, usize), String> {
                let tracks = store.get_all_tracks(TrackSort::Path, false).map_err(|e| e.to_string())?;
                let reader = HybridMetadataEngine::new();
                let editor = TagEditor::new(tag_backups_dir()).with_max_total_bytes(max_bytes);
                let mut cleared = 0;
                let mut failed = 0;
                for track in tracks {
                    let result = (|| -> Result<bool, String> {
                        let lrc = sidecar_path(&track.path);
                        let sidecars = [lrc.with_extension("ttml"), lrc];
                        let cached = store.cached_lyrics(&track.path).map_err(|e| e.to_string())?;
                        let had_lyrics = track.has_lyrics
                            || cached.as_ref().is_some_and(|entry| !entry.raw.trim().is_empty())
                            || sidecars.iter().any(|path| path.is_file());
                        if !had_lyrics {
                            return Ok(false);
                        }
                        let audio = Path::new(&track.path);
                        if audio.is_file() {
                            let tags = reader.read_metadata(audio, None)?;
                            if tags.lyrics.as_deref().is_some_and(|text| !text.trim().is_empty()) {
                                editor.save(audio, &TagEdit {
                                    lyrics: Some(String::new()),
                                    ..TagEdit::default()
                                }).map_err(|error| error.to_string())?;
                            }
                        } else if track.has_lyrics && music_player_core::cue::entry_identity(&track.path).is_none() {
                            return Err("Audio file is unavailable".into());
                        }
                        for path in sidecars {
                            match std::fs::remove_file(path) {
                                Ok(()) => {}
                                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                                Err(error) => return Err(error.to_string()),
                            }
                        }
                        store.cache_lyrics(&track.path, &music_player_core::db::lyrics::CachedLyrics {
                            raw: String::new(), source: "user".into(), timed: false, pinned: true,
                        }).map_err(|error| error.to_string())?;
                        store.update_track_lyrics_status(&track.path, false).map_err(|error| error.to_string())?;
                        Ok(true)
                    })();
                    match result {
                        Ok(true) => cleared += 1,
                        Ok(false) => {}
                        Err(error) => {
                            failed += 1;
                            LocalAppLog::shared().warning("lyrics-storage", &format!("Could not clear lyrics for {}: {error}", track.path));
                        }
                    }
                }
                Ok((cleared, failed))
            })();
            let _ = slint::invoke_from_event_loop(move || {
                crate::with_app(|app| {
                    app.ui.global::<State>().set_clearing_saved_lyrics(false);
                    app.lyrics_cache.clear();
                    app.lyrics_retry_schedule.clear();
                    app.track_cache.clear();
                    app.invalidate_view_caches();
                    app.refresh_playlists();
                    app.refresh_view();
                    if let Some(track) = app.current.clone() {
                        app.load_lyrics(&track);
                    }
                    match outcome {
                        Ok((cleared, 0)) => app.show_notice(format!("Cleared saved lyrics for {cleared} songs."), NoticeSeverity::Success),
                        Ok((cleared, failed)) => app.show_notice(format!("Cleared lyrics for {cleared} songs. {failed} could not be cleared. See the log for details."), NoticeSeverity::Warning),
                        Err(error) => app.show_notice(format!("Could not clear saved lyrics: {error}"), NoticeSeverity::Error),
                    }
                });
            });
        });
    }

    pub(crate) fn remove_lyrics(&mut self) {
        let Some(path) = self
            .edit_target
            .clone()
            .or_else(|| self.lyrics_target.clone())
        else {
            return;
        };
        let _ = std::fs::remove_file(music_player_core::lyrics::sidecar_path(&path));
        let _ = TagEditor::new(tag_backups_dir()).save(
            &path,
            &TagEdit {
                lyrics: Some(String::new()),
                ..TagEdit::default()
            },
        );
        let _ = self.store.cache_lyrics(
            &path,
            &music_player_core::db::lyrics::CachedLyrics {
                raw: String::new(),
                source: "user".into(),
                timed: false,
                pinned: true,
            },
        );
        self.update_persisted_lyrics_status(&path, false);
        self.lyrics_retry_schedule.remove(&path.to_lowercase());
        self.lyrics_cache
            .insert(path.clone(), (Instant::now(), None, false));
        if let Ok(Some(track)) = self.store.get_track(&path) {
            self.load_lyrics(&track);
        }
        self.close_modal();
    }

    pub(crate) fn record_lyric_edit(&mut self, caret: i32) {
        let text = self.ui.global::<State>().get_edit_lyrics_text();
        if let Some((last, position, _)) = self.lyric_edits.get_mut(self.lyric_revision) {
            if *last == text {
                *position = caret;
                return;
            }
        }
        self.lyric_edits.truncate(self.lyric_revision + 1);
        if self.lyric_edits.len() >= 64 { self.lyric_edits.remove(0); }
        let baseline = self.lyric_edits.last().filter(|e| e.2.as_str() == self.edit_lyrics_original)
            .map(|e| e.2.clone()).unwrap_or_else(|| ss(&self.edit_lyrics_original));
        self.lyric_edits.push((text, caret, baseline));
        self.lyric_revision = self.lyric_edits.len() - 1;
    }

    pub(crate) fn lyric_history(&mut self, direction: i32, caret: i32) -> i32 {
        self.record_lyric_edit(caret);
        if direction == 0 { return caret; }
        self.lyric_revision = self.lyric_revision.saturating_add_signed(direction as isize)
            .min(self.lyric_edits.len() - 1);
        let (text, position, baseline) = &self.lyric_edits[self.lyric_revision];
        self.edit_lyrics_original = baseline.to_string();
        self.ui.global::<State>().set_edit_lyrics_text(text.clone());
        *position
    }

    pub(crate) fn stamp_lyric_position(&mut self, caret: i32, delta: i32, shift: bool) -> i32 {
        if self.current.as_ref().map(|track| track.path.as_str()) != self.edit_target.as_deref() {
            self.show_notice("Play the track you are editing before stamping lines.", NoticeSeverity::Warning);
            return caret;
        }
        self.record_lyric_edit(caret);
        let state = self.ui.global::<State>();
        let mut text = state.get_edit_lyrics_text().to_string();
        let cursor = text.floor_char_boundary((caret.max(0) as usize).min(text.len()));
        let start = text[..cursor].rfind('\n').map_or(0, |i| i + 1);
        let line = text[start..].split('\n').next().unwrap_or_default();
        let body = line.trim_start();
        let at = start + line.len() - body.len();
        let mut end = at;
        if let Some((tag, _)) = body.strip_prefix('[').and_then(|v| v.split_once(']')) {
            if let Some((m, sec)) = tag.split_once(':') {
                if m.parse::<u64>().is_err() || sec.parse::<f64>().is_err() {
                    self.show_notice("Choose a lyric line below the metadata.", NoticeSeverity::Warning);
                    return caret;
                }
                end += tag.len() + 2;
            }
        }
        let offset_input = state.get_edit_lyrics_offset();
        let offset = match offset_input.trim() {
            "" => 0,
            value => match value.parse::<i64>() {
                Ok(offset) => offset,
                Err(_) => {
                    self.show_notice("Enter the offset in whole milliseconds.", NoticeSeverity::Warning);
                    return caret;
                }
            },
        };
        let ms = if delta == 0 {
            self.engine.position_ms().saturating_add_signed(offset.saturating_neg())
        } else if let Some(line) = music_player_core::lyrics::parse_lrc(body).lines.first().filter(|_| end > at) {
            line.time_ms.saturating_add_signed(i64::from(delta))
        } else {
            self.show_notice("Stamp this line before adjusting its time.", NoticeSeverity::Warning);
            return caret;
        };
        let stamp = format!("[{:02}:{:02}.{:03}]", ms / 60000, ms / 1000 % 60, ms % 1000);
        text.replace_range(at..end, &stamp);
        if end > at {
            let before = state.get_edit_lyrics_text();
            // A single-line edit must carry its inline word times along too.
            let limit = |s: &str| if shift { s.len() } else {
                s[at..].find('\n').map_or(s.len(), |n| at + n)
            };
            let until = limit(&text);
            match music_player_core::lyrics::calibrate_lrc(&before[at..limit(&before)], &text[at..until]) {
                Ok(shifted) => text.replace_range(at..until, &shifted),
                Err(message) => {
                    self.show_notice(message, NoticeSeverity::Warning);
                    return caret;
                }
            }
        }
        self.edit_lyrics_original.clone_from(&text);
        let next = text[at..].find('\n').map_or(text.len(), |i| at + i + 1);
        let next = next + text[next..].len() - text[next..].trim_start().len();
        let next = if delta == 0 { next } else { at };
        state.set_edit_lyrics_text(ss(text));
        self.record_lyric_edit(next as i32);
        next as i32
    }

    pub(crate) fn seek_to_lyric(&mut self, index: usize) {
        if let Some(doc) = &self.lyrics_doc {
            if let Some(line) = doc.lines.get(index) {
                let mut time = line.time_ms as i64 + doc.offset_ms;
                if time < 0 {
                    time = 0;
                }
                let state = self.ui.global::<State>();
                state.set_lyrics_scroll_paused(false);
                state.set_lyrics_scroll_nonce(state.get_lyrics_scroll_nonce() + 1);
                let _ = self.engine.seek(time as u64);
                self.update_lyrics_position(time as u64);
            }
        }
    }

    pub(crate) fn toggle_favorite(&mut self, id: &str) {
        let Some(track) = self.track_by_id(id) else {
            return;
        };
        let new_value = !track.favorite;
        if let Some(cached) = self.track_cache.get_mut(&track.path) {
            cached.favorite = new_value;
        }
        if let Some(curr) = &mut self.current {
            if curr.path == track.path {
                curr.favorite = new_value;
                self.ui.global::<State>().set_current_favorite(new_value);
            }
        }
        if self.store.set_favorite(&track.path, new_value).is_ok() {
            self.invalidate_view_caches();
            self.refresh_view();
            if self.current.as_ref().map(|t| t.path.as_str()) == Some(track.path.as_str()) {
                if let Ok(Some(updated)) = self.store.get_track(&track.path) {
                    self.update_current_track(&updated);
                }
            }
        }
    }

    pub(crate) fn rate_track(&mut self, rating: i32) {
        let Some(path) = self
            .context_target
            .as_ref()
            .and_then(|id| self.id_to_path.get(id))
            .cloned()
            .or_else(|| self.current.as_ref().map(|t| t.path.clone()))
        else {
            return;
        };
        if self
            .store
            .set_rating(&path, rating.clamp(0, 5) as u8)
            .is_ok()
        {
            self.invalidate_view_caches();
            self.close_modal();
            self.refresh_view();
        }
    }

    pub(crate) fn confirm_action(&mut self) {
        let Some(action) = self.confirm_action.clone() else {
            return;
        };
        match action {
            ConfirmAction::RemoveRoot(path) => {
                let mut roots: Vec<String> = self
                    .settings
                    .library_roots()
                    .into_iter()
                    .filter(|r| !r.eq_ignore_ascii_case(&path))
                    .collect();
                let _ = self.store.purge_tracks_under_directory(&path);
                self.prune_removed_media_caches();
                self.invalidate_view_caches();
                self.settings.set_library_roots(&roots);
                roots.retain(|r| Path::new(r).exists());
                self.load_roots();
                self.refresh_playlists();
                self.refresh_view();
                self.publish_about();
            }
            ConfirmAction::DeletePlaylist(id) => self.delete_playlist(&id),
            ConfirmAction::RestoreBackup(path) => self.restore_backup(&path),
            ConfirmAction::RestoreLibraryBackup(path) => self.restore_library_backup(path),
            ConfirmAction::RemoveLyrics => self.remove_lyrics(),
            ConfirmAction::ClearSavedLyrics => self.clear_saved_lyrics(),
        }
        self.close_modal();
    }
}
