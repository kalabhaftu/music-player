use super::super::query_dispatcher::*;
use crate::*;



impl App {
    // ---- Duplicates ---------------------------------------------------------

    pub(crate) fn invalidate_duplicate_fingerprints(&mut self) {
        self.duplicate_fingerprints_ready = false;
        if self.duplicate_prepare_rx.is_some() {
            self.duplicate_fingerprints_dirty = true;
        }
    }

    pub(crate) fn start_duplicate_load(&mut self) {
        if self.duplicate_prepare_rx.is_some() {
            return;
        }
        if self.duplicate_fingerprints_ready {
            self.load_duplicates(&self.dup_sort.clone(), self.dup_desc, 0);
            return;
        }
        self.ui.global::<State>().set_duplicate_loading(true);
        self.ui.global::<State>().set_duplicate_load_failed(false);
        self.duplicate_fingerprints_dirty = false;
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
        if std::mem::take(&mut self.duplicate_fingerprints_dirty) {
            self.duplicate_fingerprints_ready = false;
            self.start_duplicate_load();
            return;
        }
        match result {
            Ok(()) => {
                self.duplicate_fingerprints_ready = true;
                let view = self.ui.global::<State>().get_view().to_string();
                let hide_duplicates = self
                    .settings
                    .bool_or(music_player_core::settings::keys::HIDE_DUPLICATES, true);
                if hide_duplicates {
                    // Drop list pages built before fingerprinting finished,
                    // including pages cached before the Duplicates view opened.
                    self.invalidate_view_caches();
                    self.refresh_playlists();
                }
                if view == "Duplicates" {
                    let sort = self.dup_sort.clone();
                    self.load_duplicates(&sort, self.dup_desc, 0);
                } else if hide_duplicates {
                    self.refresh_view();
                }
            }
            Err(error) => {
                self.ui.global::<State>().set_duplicate_load_failed(true);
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
        state.set_duplicate_load_failed(false);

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
            QueryResult::Home { frequent, added, older } => {
                self.publish_discovery(&frequent, &added, &older);
            }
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
                        let state = self.ui.global::<State>();
                        state.set_page_load_failed(true);
                        state.set_page_loading(false);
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
                // Only unify an isolated cover outlier on a complete album page.
                // Individual tags, playback artwork and multi-cover releases stay intact.
                let common_cover = if view == "Album" && tracks.len() >= 4 && tracks.len() as i64 == total {
                    let mut counts = std::collections::HashMap::new();
                    for path in tracks.iter().filter_map(|t| t.artwork_path.as_deref()).filter(|p| !p.is_empty()) {
                        *counts.entry(path).or_insert(0usize) += 1;
                    }
                    counts.into_iter().find(|(_, count)| *count * 4 >= tracks.len() * 3)
                        .and_then(|(path, _)| native_io::artwork_preview(Path::new(path)))
                } else {
                    None
                };
                let items: Vec<TrackItem> = tracks
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        let mut item = self.track_to_ui(t, (i + 1 + query_offset as usize) as i32, &playing);
                        if let Some(cover) = &common_cover {
                            item.cover = cover.clone();
                            item.has_cover = true;
                        }
                        item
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
            QueryResult::PageFailed { view, error } => {
                let state = self.ui.global::<State>();
                if view != "Search" {
                    self.groups_offset = self.groups_offset.saturating_sub(60);
                }
                state.set_page_load_failed(true);
                state.set_page_loading(false);
                LocalAppLog::shared().error(
                    "library-query",
                    &format!("Could not load groups for {view}."),
                    Some(&error),
                );
                self.show_notice("Could not refresh library groups.", NoticeSeverity::Warning);
            }
            QueryResult::DuplicatesFailed(error) => {
                let state = self.ui.global::<State>();
                state.set_duplicate_load_failed(true);
                state.set_duplicate_loading(false);
                LocalAppLog::shared().error("duplicates", "Could not load groups.", Some(&error));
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
                self.group_items.truncate(self.groups_offset);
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

}
