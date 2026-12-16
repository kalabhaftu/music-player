use crate::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

pub(crate) enum QueryPayload {
    TrackPage {
        query: TrackQuery,
        view: String,
        cache_key: String,
    },
    GroupPage {
        column: String,
        search: Option<String>,
        offset: u32,
        limit: u32,
        hide_dupes: bool,
        view: String,
        cache_key: String,
    },
    SearchCounts {
        search: String,
        album_offset: u32,
        artist_offset: u32,
        hide_dupes: bool,
    },
    Duplicates {
        recordings: bool,
        sort: String,
        descending: bool,
        search: String,
        page: usize,
        page_size: usize,
    },
}

pub(crate) enum QueryResult {
    PageFailed {
        view: String,
        error: String,
    },
    DuplicatesFailed(String),
    TrackPage {
        view: String,
        cache_key: String,
        result: Result<(u32, Vec<Track>, i64), String>,
    },
    GroupPage {
        view: String,
        cache_key: String,
        groups: Vec<music_player_core::LibraryGroup>,
        categories: Vec<String>,
        total: i64,
    },
    SearchCounts {
        album_groups: Vec<music_player_core::LibraryGroup>,
        albums: i64,
        artist_groups: Vec<music_player_core::LibraryGroup>,
        artists: i64,
    },
    Duplicates {
        groups: Vec<ExactDuplicateGroup>,
        total: usize,
        page: usize,
        pages: usize,
        sort: String,
        descending: bool,
    },
}

pub(crate) struct QueryTask {
    pub(crate) generation: u64,
    pub(crate) epoch: u64,
    pub(crate) payload: QueryPayload,
    pub(crate) store: LibraryStore,
    pub(crate) ui_weak: slint::Weak<AppWindow>,
}

struct DispatcherState {
    pending_tasks: VecDeque<QueryTask>,
    shutdown: bool,
}

pub(crate) struct QueryDispatcher {
    pub(crate) latest_generation: Arc<AtomicU64>,
    state: Arc<(Mutex<DispatcherState>, Condvar)>,
    worker: Option<JoinHandle<()>>,
}

impl QueryDispatcher {
    pub(crate) fn new() -> Self {
        let latest_generation = Arc::new(AtomicU64::new(0));
        let state = Arc::new((
            Mutex::new(DispatcherState {
                pending_tasks: VecDeque::new(),
                shutdown: false,
            }),
            Condvar::new(),
        ));

        let worker_state = Arc::clone(&state);
        let worker_gen = Arc::clone(&latest_generation);

        let worker = std::thread::Builder::new()
            .name("query-dispatcher-worker".to_string())
            .spawn(move || {
                Self::worker_loop(worker_state, worker_gen);
            })
            .ok();

        Self {
            latest_generation,
            state,
            worker,
        }
    }

    pub(crate) fn dispatch(&self, task: QueryTask) {
        self.latest_generation
            .store(task.generation, Ordering::Release);
        let (lock, cvar) = &*self.state;
        if let Ok(mut guard) = lock.lock() {
            let gen = task.generation;
            guard.pending_tasks.retain(|t| t.generation >= gen);
            guard.pending_tasks.push_back(task);
            cvar.notify_one();
        }
    }

    pub(crate) fn cancel_below(&self, generation: u64) {
        self.latest_generation.store(generation, Ordering::Release);
    }

    fn worker_loop(state: Arc<(Mutex<DispatcherState>, Condvar)>, latest_gen: Arc<AtomicU64>) {
        const RELEASE_CACHE_MAX_ENTRIES: usize = 32768;
        let mut release_cache = std::collections::HashMap::new();
        loop {
            let task = {
                let (lock, cvar) = &*state;
                let mut guard = match lock.lock() {
                    Ok(g) => g,
                    Err(_) => break,
                };
                while guard.pending_tasks.is_empty() && !guard.shutdown {
                    match cvar.wait(guard) {
                        Ok(g) => guard = g,
                        Err(_) => return,
                    }
                }
                if guard.shutdown {
                    break;
                }
                match guard.pending_tasks.pop_front() {
                    Some(t) => t,
                    None => continue,
                }
            };

            // If this task was already superseded before running, skip it immediately.
            if task.generation < latest_gen.load(Ordering::Acquire) {
                continue;
            }

            // Run database query off the UI thread using the LibraryStore reader pool
            let result = match task.payload {
                QueryPayload::TrackPage {
                    query,
                    view,
                    cache_key,
                } => {
                    let result = load_track_page(&task.store, query, view == "Search");
                    QueryResult::TrackPage {
                        view,
                        cache_key,
                        result,
                    }
                }
                QueryPayload::GroupPage {
                    column,
                    search,
                    offset,
                    limit,
                    hide_dupes,
                    view,
                    cache_key,
                } => 'group_page: {
                    let (groups, total) = match task
                        .store
                        .query_group_page(&column, search.as_deref(), offset, limit, hide_dupes)
                    {
                        Ok(page) => page,
                        Err(error) => {
                            break 'group_page QueryResult::PageFailed {
                                view,
                                error: error.to_string(),
                            };
                        }
                    };
                    let mut categories = Vec::new();
                    if view == "Albums" {
                        for group in &groups {
                            if task.generation < latest_gen.load(Ordering::Acquire) {
                                break;
                            }
                            let mut category = None;
                            let mut offset = 0;
                            loop {
                                let query = TrackQuery {
                                    group_column: Some("album".into()),
                                    group_value: Some(group.name.clone()),
                                    page_size: 100,
                                    offset,
                                    ..TrackQuery::default()
                                };
                                let (tracks, total) =
                                    task.store.query_track_page(&query).unwrap_or_default();
                                if tracks.is_empty() {
                                    break;
                                }
                                for track in &tracks {
                                    if task.generation < latest_gen.load(Ordering::Acquire) {
                                        break;
                                    }
                                    let cached = release_cache.get(&track.path).copied();
                                    let found = match cached {
                                        Some((modified, size, value))
                                            if modified == track.modified_utc
                                                && size == track.file_size =>
                                        {
                                            value
                                        }
                                        _ => {
                                            let value =
                                                music_player_core::metadata::read_release_category(
                                                    Path::new(&track.path),
                                                );
                                            if cached.is_none()
                                                && release_cache.len()
                                                    >= RELEASE_CACHE_MAX_ENTRIES
                                            {
                                                // This metadata cache is an optimization only.
                                                // Keep lookups O(1) and clear it rarely rather than
                                                // doing a linear LRU search on every album row.
                                                release_cache.clear();
                                            }
                                            release_cache.insert(
                                                track.path.clone(),
                                                (track.modified_utc, track.file_size, value),
                                            );
                                            value
                                        }
                                    };
                                    if let Some(found) = found {
                                        category = Some(found);
                                        break;
                                    }
                                }
                                offset += tracks.len() as u32;
                                if category.is_some()
                                    || offset as i64 >= total
                                    || task.generation < latest_gen.load(Ordering::Acquire)
                                {
                                    break;
                                }
                            }
                            categories.push(category.unwrap_or("Unknown").to_string());
                        }
                    }
                    QueryResult::GroupPage {
                        view,
                        cache_key,
                        groups,
                        categories,
                        total,
                    }
                }
                QueryPayload::SearchCounts {
                    search,
                    album_offset,
                    artist_offset,
                    hide_dupes,
                } => 'search_counts: {
                    let load = |column, offset| {
                        task.store
                            .query_group_page(column, Some(&search), offset, 24, hide_dupes)
                    };
                    let counts = load("album", album_offset).and_then(|albums| {
                        load("artist", artist_offset).map(|artists| (albums, artists))
                    });
                    let ((album_groups, albums), (artist_groups, artists)) = match counts {
                        Ok(counts) => counts,
                        Err(error) => {
                            break 'search_counts QueryResult::PageFailed {
                                view: "Search".into(),
                                error: error.to_string(),
                            };
                        }
                    };
                    QueryResult::SearchCounts {
                        album_groups,
                        albums,
                        artist_groups,
                        artists,
                    }
                }
                QueryPayload::Duplicates {
                    recordings,
                    sort,
                    descending,
                    search,
                    page,
                    page_size,
                } => 'duplicates: {
                    let result = if recordings {
                        task.store.get_recording_groups()
                    } else {
                        task.store.get_duplicate_groups(0, 10000)
                    };
                    let mut groups = match result {
                        Ok(groups) => groups,
                        Err(error) => {
                            break 'duplicates QueryResult::DuplicatesFailed(error.to_string());
                        }
                    };
                    if !search.trim().is_empty() {
                        let needle = search.trim().to_lowercase();
                        groups.retain(|group| {
                            let track = &group.representative;
                            [
                                track.title.as_str(),
                                track.artist.as_str(),
                                track.album.as_str(),
                                track.genre.as_str(),
                                track.path.as_str(),
                            ]
                            .iter()
                            .any(|field| field.to_lowercase().contains(&needle))
                        });
                    }
                    groups.sort_by(|left, right| {
                        let left_track = &left.representative;
                        let right_track = &right.representative;
                        let compare_text =
                            |a: &str, b: &str| a.to_lowercase().cmp(&b.to_lowercase());
                        match sort.to_ascii_lowercase().as_str() {
                            "artist" => compare_text(&left_track.artist, &right_track.artist),
                            "album" => compare_text(&left_track.album, &right_track.album),
                            "year" => left_track.year.cmp(&right_track.year),
                            "added" => left_track.added_utc.cmp(&right_track.added_utc),
                            "duration" => left_track.duration_ms.cmp(&right_track.duration_ms),
                            "playcount" => left_track.play_count.cmp(&right_track.play_count),
                            "lastplayed" => {
                                left_track.last_played_utc.cmp(&right_track.last_played_utc)
                            }
                            "path" => compare_text(&left_track.path, &right_track.path),
                            "rating" => left_track.rating.cmp(&right_track.rating),
                            _ => compare_text(&left_track.title, &right_track.title),
                        }
                        .then_with(|| compare_text(&left_track.title, &right_track.title))
                        .then_with(|| left_track.path.cmp(&right_track.path))
                    });
                    if descending {
                        groups.reverse();
                    }
                    let total = groups.len();
                    let pages = ((total + page_size - 1) / page_size).max(1);
                    let page = page.min(pages - 1);
                    let page_groups: Vec<_> = groups
                        .into_iter()
                        .skip(page * page_size)
                        .take(page_size)
                        .collect();
                    QueryResult::Duplicates {
                        groups: page_groups,
                        total,
                        page,
                        pages,
                        sort,
                        descending,
                    }
                }
            };

            // Check again after query completes if superseded while database read was running
            if task.generation < latest_gen.load(Ordering::Acquire) {
                continue; // Discard superseded result!
            }

            // Deliver results back to the Slint UI thread using slint::invoke_from_event_loop
            let ui_weak = task.ui_weak;
            let generation = task.generation;
            let epoch = task.epoch;
            let _ = slint::invoke_from_event_loop(move || {
                // Ensure callbacks do not access destroyed UI state
                let Some(_ui) = ui_weak.upgrade() else {
                    return;
                };
                crate::with_app(|app| {
                    app.on_query_completed(generation, epoch, result);
                });
            });
        }
    }
}

impl Drop for QueryDispatcher {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.state;
        if let Ok(mut guard) = lock.lock() {
            guard.shutdown = true;
            cvar.notify_all();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub(crate) fn load_track_page(
    store: &LibraryStore,
    query: TrackQuery,
    clamp_offset: bool,
) -> Result<(u32, Vec<Track>, i64), String> {
    let (tracks, total) = store
        .query_track_page(&query)
        .map_err(|error| error.to_string())?;
    let page_size = i64::from(query.page_size.max(1));
    let last_offset = (total.saturating_sub(1).max(0) / page_size) * page_size;
    if clamp_offset && i64::from(query.offset) > last_offset {
        let query = TrackQuery {
            offset: last_offset as u32,
            ..query
        };
        let (tracks, total) = store
            .query_track_page(&query)
            .map_err(|error| error.to_string())?;
        return Ok((query.offset, tracks, total));
    }
    Ok((query.offset, tracks, total))
}
