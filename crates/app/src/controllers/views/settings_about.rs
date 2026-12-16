use crate::*;



impl App {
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
                let mut query = match *view {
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
                query.hide_duplicates = self.should_hide_duplicates(view);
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
                    hide_duplicates: self.should_hide_duplicates("Videos"),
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

    pub(crate) fn publish_lyric_blur(&self) {
        use music_player_core::settings::keys as k;
        let s = &self.settings;
        let state = self.ui.global::<State>();
        state.set_lyric_blur_scope(ss(s.raw(k::LYRIC_BLUR_SCOPE).unwrap_or_else(|| "All timed lyrics".into())));
        state.set_lyric_blur_mode(ss(s.raw(k::LYRIC_BLUR_MODE).unwrap_or_else(|| "Progressive".into())));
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
        state.set_artist_display_mode(ss(s
            .raw(k::ARTIST_DISPLAY_MODE)
            .unwrap_or_else(|| "All credited artists".into())));
        self.publish_lyric_blur();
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

}
