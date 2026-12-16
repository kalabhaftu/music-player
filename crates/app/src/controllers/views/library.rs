use super::super::query_dispatcher::*;
use crate::*;
use slint::Model;



impl App {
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
        state.set_page_load_failed(false);
        let view = state.get_view().to_string();
        let search = state.get_view_search().to_string();
        let group_column = state.get_view_group_column().to_string();
        let group_value = state.get_view_group_value().to_string();
        let playlist_id = state.get_view_playlist_id().to_string();
        let sort_name = state.get_view_sort().to_string();
        let descending = state.get_view_descending();
        let artist_display_mode = state.get_artist_display_mode().to_string();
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
            if !self.duplicate_fingerprints_ready && !self.ui.global::<State>().get_duplicate_load_failed()
                && self.should_hide_duplicates("Songs") {
                self.start_duplicate_load();
            }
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
        if !self.duplicate_fingerprints_ready && !self.ui.global::<State>().get_duplicate_load_failed()
            && self.should_hide_duplicates("Songs")
            && (track_view || matches!(view.as_str(), "Home" | "Playlists" | "Albums" | "Artists" | "Genres" | "Folders"))
        {
            self.start_duplicate_load();
        }
        if !track_view {
            if matches!(view.as_str(), "Albums" | "Artists" | "Genres" | "Folders") {
                self.ui
                    .global::<State>()
                    .set_has_roots(!self.settings.library_roots().is_empty());
                self.publish_groups(&view, &search);
                return;
            }
            if view == "Home" {
                self.publish_home(&playing);
            }
            if view == "Duplicates" {
                self.start_duplicate_load();
            }
            let state = self.ui.global::<State>();
            state.set_has_roots(!self.settings.library_roots().is_empty());
            state.set_page_loading(false);
            return;
        }
        // A cached list still needs the header for the newly selected album.
        if matches!(view.as_str(), "Album" | "Artist" | "Genre" | "Folder") {
            self.publish_detail_hero(&view, &group_value);
        }
        let cache_key = format!(
            "{}:{}:{}:{}:{}:{}:{}:{}",
            view, search, group_column, group_value, sort_name, descending, self.tracks_offset,
            if view == "Artist" { artist_display_mode.as_str() } else { "" }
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

    }

    pub(crate) fn home_greeting() -> &'static str {
        match chrono::Local::now().hour() {
            5..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        }
    }

    pub(crate) fn publish_home(&mut self, playing: &str) {
        let greeting = Self::home_greeting();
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

        let track_count = self.store.get_library_stats().map(|stats| stats.total_tracks);
        if let Err(error) = &track_count {
            LocalAppLog::shared().error(
                "library-query",
                "Could not load the Home track count.",
                Some(&error.to_string()),
            );
        }
        let total_tracks = track_count.as_ref().copied().unwrap_or(0);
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
        self.query_dispatcher.dispatch(QueryTask {
            generation: self.query_generation,
            epoch: self.library_epoch,
            payload: QueryPayload::Home { hide_duplicates: hide_dupes },
            store: self.store.clone(),
            ui_weak: self.ui.as_weak(),
        });
        let mut album_seen = HashSet::new();
        let recent_album_items: Vec<HomeCardItem> = recent
            .iter()
            .filter(|track| !track.album.trim().is_empty())
            .filter(|track| {
                album_seen.insert(track.album.trim().to_lowercase())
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

        let playlists = &self.playlists;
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
        state.set_page_load_failed(track_count.is_err());
        state.set_library_empty(matches!(track_count, Ok(0)));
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

    pub(crate) fn publish_discovery(&mut self, frequent: &[Track], added: &[Track], older: &[Track]) {
        let state = self.ui.global::<State>();
        if state.get_view() != "Home" { return; }
        let mut seen = state.get_home_quick_tracks().iter().map(|item| item.id.to_string()).collect::<HashSet<_>>();
        drop(state);
        let playing = self.current.as_ref().map(|t| t.path.clone()).unwrap_or_default();
        self.publish_home_mixes(frequent, added, older, &playing);
        let mut cards = |tracks: &[&Track]| {
            tracks.iter().filter(|t| seen.insert(t.id())).take(6).enumerate()
                .map(|(i, t)| self.track_to_ui(t, i as i32 + 1, &playing)).collect::<Vec<_>>()
        };
        let repeat = cards(&frequent.iter().collect::<Vec<_>>());
        let favorites = frequent.iter().take(10).collect::<Vec<_>>();
        let suggested = cards(&added.iter().filter(|t| t.play_count == 0 && favorites.iter().any(|f|
            (!t.genre.is_empty() && t.genre.eq_ignore_ascii_case(&f.genre))
                || (!t.artist.is_empty() && t.artist.eq_ignore_ascii_case(&f.artist))
        )).collect::<Vec<_>>());
        let cutoff = chrono::Utc::now() - chrono::Duration::days(30);
        let rediscover = cards(&older.iter().filter(|t| t.last_played_utc.is_some_and(|time| time < cutoff)).collect::<Vec<_>>());
        let mut albums = HashSet::new();
        let added_cards = added.iter().filter(|t| !t.album.trim().is_empty()
            && albums.insert(t.album.trim().to_lowercase())).take(5)
            .map(|t| self.home_track_card(t, &t.album, &t.artist, "album", &playing)).collect::<Vec<_>>();
        let state = self.ui.global::<State>();
        state.set_home_most_played(ui_model(repeat).into());
        state.set_home_suggested(ui_model(suggested).into());
        state.set_home_rediscover(ui_model(rediscover).into());
        state.set_home_added(ui_model(added_cards).into());
        state.set_home_insight(ss(frequent.first().map(|t|
            format!("Most played · {} · {} plays", t.title, t.play_count)).unwrap_or_default()));
    }

    // Reuse the three bounded discovery pages. A daily seed keeps the queue
    // stable across navigation without rescanning the library or the filesystem.
    fn publish_home_mixes(&mut self, frequent: &[Track], added: &[Track], older: &[Track], playing: &str) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let day = chrono::Local::now().date_naive();
        let mut recordings = HashSet::new();
        let videos = self.all_video_extensions();
        let mut pool: Vec<_> = frequent.iter().chain(older).chain(added).filter(|t| {
            let video = Path::new(&t.path).extension().and_then(|e| e.to_str())
                .is_some_and(|ext| videos.contains(&format!(".{}", ext.to_ascii_lowercase())));
            !video && !t.unavailable && recordings.insert((
                t.title.trim().to_lowercase(), t.artist.trim().to_lowercase(), t.duration_ms / 1000,
            ))
        }).collect();
        let affinity = |t: &Track| frequent.iter().take(10).any(|f|
            (!t.artist.is_empty() && t.artist.eq_ignore_ascii_case(&f.artist))
            || (!t.genre.is_empty() && t.genre.eq_ignore_ascii_case(&f.genre)));
        pool.sort_by_cached_key(|t| {
            let mut hash = DefaultHasher::new();
            (day, &t.path).hash(&mut hash);
            hash.finish()
        });
        let mut cards = Vec::new();
        self.home_mixes.clear();
        for (kind, title) in ["Daily mix", "Fresh finds", "Back in rotation"].iter().enumerate() {
            let mut candidates: Vec<_> = pool.iter().copied().filter(|t| match kind {
                1 => t.play_count == 0 && !t.favorite,
                2 => t.play_count > 0 && t.last_played_utc.is_some_and(|last|
                    day.signed_duration_since(last.with_timezone(&chrono::Local).date_naive()).num_days() >= 14),
                _ => true,
            }).collect();
            if candidates.len() < 2 || (kind != 0 && candidates.len() == pool.len()) { continue; }
            let mut per_artist = std::collections::HashMap::new();
            let mut familiar = 0;
            let mut discovery = 0;
            let mut ranked: Vec<_> = candidates.drain(..).map(|t| {
                let artist = t.artist.split([',', ';']).next().unwrap_or("").trim().to_lowercase();
                let count = per_artist.entry(artist).or_insert(0usize);
                let round = *count;
                *count += 1;
                let rank = if t.favorite || t.play_count > 0 {
                    familiar += 1;
                    familiar * 2
                } else {
                    discovery += 1;
                    discovery * 2 + 1
                };
                ((t.path == playing, round, !affinity(t), rank), t)
            }).collect();
            ranked.sort_by_key(|(key, _)| *key);
            candidates.extend(ranked.into_iter().take(24).map(|(_, t)| t));
            let paths: Vec<_> = candidates.iter().map(|t| t.path.clone()).collect();
            let artists = candidates.iter().take(3).map(|t| t.artist.split(',').next().unwrap_or("").trim())
                .filter(|a| !a.is_empty()).collect::<Vec<_>>().join(", ");
            let subtitle = format!("{} songs · {}", paths.len(), artists);
            let cover = candidates.iter().find(|t| t.artwork_path.is_some()).copied().unwrap_or(candidates[0]);
            cards.push(self.home_track_card(cover, title, &subtitle, "mix", playing));
            self.home_mixes.push(paths);
        }
        self.ui.global::<State>().set_home_mixes(ui_model(cards).into());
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

    pub(super) fn publish_release_categories(&self) {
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
        self.ui.global::<State>().set_page_load_failed(false);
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
        let artist_display_mode = self.settings.raw(music_player_core::settings::keys::ARTIST_DISPLAY_MODE)
            .unwrap_or_else(|| "All credited artists".into());
        let cache_key = format!("{}:{}:{}:{}", view, search, hide_dupes,
            if view == "Artists" { artist_display_mode.as_str() } else { "" });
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
                    state.set_page_loading(false);
                    self.publish_release_categories();
                    return;
                }
            }
        }
        let state = self.ui.global::<State>();
        state.set_page_loading(true);
        if self.groups_offset == 0 {
            self.group_items.clear();
            self.group_total = 0;
            state.set_groups(ui_model(Vec::<GroupItem>::new()).into());
            state.set_group_rows(ui_model(chunk_groups(Vec::new())).into());
            state.set_groups_total(0);
            self.publish_release_categories();
        }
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
        let playlist_result = self.store.get_playlist(playlist_id);
        let Some(playlist) = playlist_result.as_ref().ok().and_then(Option::as_ref) else {
            let state = self.ui.global::<State>();
            if let Err(error) = &playlist_result {
                LocalAppLog::shared().error(
                    "library-query",
                    "Could not load playlist.",
                    Some(&error.to_string()),
                );
            }
            state.set_page_load_failed(playlist_result.is_err());
            state.set_playlist_name(ss("Playlist"));
            state.set_playlist_track_total(0);
            state.set_playlist_empty_message(ss("Playlist not found"));
            state.set_tracks(ui_model(Vec::<TrackItem>::new()).into());
            state.set_tracks_total(0);
            state.set_can_load_more(false);
            state.set_page_loading(false);
            state.set_view_title(ss("Playlist"));
            state.set_view_subtitle(ss(""));
            return;
        };
        let search = self.ui.global::<State>().get_view_search().to_string();
        let offset = self.tracks_offset.min(u32::MAX as usize) as u32;
        let page_size = TRACK_PAGE_SIZE.min(u32::MAX as usize) as u32;
        let page = self
            .store
            .get_playlist_entries_page(playlist_id, Some(&search), offset, page_size);
        let page_failed = page.is_err();
        if let Err(error) = &page {
            LocalAppLog::shared().error(
                "library-query",
                "Could not load playlist tracks.",
                Some(&error.to_string()),
            );
        }
        let (entries, total) = page.unwrap_or_default();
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
        state.set_page_load_failed(page_failed);
        state.set_playlist_tracks(ui_model(items.clone()).into());
        state.set_playlist_name(ss(&playlist.name));
        state.set_playlist_track_total(total as i32);
        state.set_playlist_empty_message(ss(if total == 0 && !search.trim().is_empty() {
            "No tracks match this search"
        } else if total == 0 {
            "This playlist is empty"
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

}
