//! Music Player — Slint desktop host.
//!
//! Port of the C# `MainWindow.*` orchestration layer. The engine room runs on
//! the UI thread behind a 250 ms timer (`Clock_Tick`), exactly like the
//! original DispatcherTimer loop. The `core` crate remains headless.
#![allow(deprecated)]
#![windows_subsystem = "windows"]

mod controllers;
mod lyrics_share;
mod lyric_mask;
mod native_io;
mod os;
mod os_associations;
mod os_shell;
mod shell_drop;
mod splash;
mod ui;
mod updates;
mod video_window;

#[cfg(test)]
mod app_tests;

use controllers::*;
use ui::*;

use chrono::Timelike;
use music_player_core::audio::coordinator::{
    NoticeSeverity, PlaybackCommandKind, PlaybackCommandResult,
};
use music_player_core::audio::engine::CrossfadeOutcome;
use music_player_core::audio::equalizer::NEUTRAL_EQUALIZER_PREAMP;
use music_player_core::audio::listening::PlaybackListeningTracker;
use music_player_core::audio::PlaybackCoordinator;
use music_player_core::lyrics::lrclib::{LrclibSearchClient, LyricsSearchResult};
use music_player_core::metadata::tag_backups_dir;
use music_player_core::metadata::tag_reader::{
    read_additional_standard_fields, read_custom_fields,
};
use music_player_core::scanner::scan::default_roots;
use music_player_core::{
    artwork_cache_dir, read_sidecar, write_sidecar, ExactDuplicateGroup, HybridMetadataEngine,
    IndexResult, LibraryFileWatcher, LibraryScanCoordinator, LibraryStats, LibraryStore,
    LocalAppLog, PlaybackSession, PlayerSettings, PlaylistSummary, QueueCoordinator, RepeatMode,
    ScanProgress, TagBackup, TagEdit, TagEditor, Track, TrackAvailabilityService, TrackQuery,
    TrackSort, EQUALIZER_BANDS,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::json;
use slint::{ComponentHandle, Image, SharedString, Timer, TimerMode};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

slint::include_modules!();

const TRACK_PAGE_SIZE: usize = 100;

#[cfg(windows)]
fn cursor_over_queue_drop_zone(window: &slint::winit_030::winit::window::Window) -> Option<bool> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let hwnd = match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => handle.hwnd.get() as windows_sys::Win32::Foundation::HWND,
        _ => return None,
    };
    let mut cursor = POINT { x: 0, y: 0 };
    unsafe {
        if GetCursorPos(&mut cursor) == 0 || ScreenToClient(hwnd, &mut cursor) == 0 {
            return None;
        }
    }
    Some(cursor.x >= window.inner_size().width as i32 / 2)
}

#[cfg(not(windows))]
fn cursor_over_queue_drop_zone(_window: &slint::winit_030::winit::window::Window) -> Option<bool> {
    None
}

#[cfg(windows)]
#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: isize,
        dwAttribute: u32,
        pvAttribute: *const std::ffi::c_void,
        cbAttribute: u32,
    ) -> i32;
}
#[cfg(windows)]
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
#[cfg(windows)]
const DWMWA_CAPTION_COLOR: u32 = 35;

use native_io::{
    open_folder, open_in_explorer, open_url, pick_file, pick_folder, save_file, set_clipboard,
};

#[derive(Clone)]
pub(crate) struct NavContext {
    view: String,
    search: String,
    group_column: String,
    group_value: String,
    playlist_id: String,
    scroll_y: f32,
}

impl NavContext {
    fn snapshot(state: &State<'_>) -> Self {
        Self {
            view: state.get_view().to_string(),
            search: state.get_view_search().to_string(),
            group_column: state.get_view_group_column().to_string(),
            group_value: state.get_view_group_value().to_string(),
            playlist_id: state.get_view_playlist_id().to_string(),
            scroll_y: state.get_view_scroll_y(),
        }
    }
    fn restore(&self, state: &State<'_>) {
        state.set_view(ss(&self.view));
        state.set_view_search(ss(&self.search));
        state.set_view_group_column(ss(&self.group_column));
        state.set_view_group_value(ss(&self.group_value));
        state.set_view_playlist_id(ss(&self.playlist_id));
        state.set_view_scroll_y(self.scroll_y);
    }
}

#[derive(Clone)]
pub(crate) enum ConfirmAction {
    RemoveRoot(String),
    DeletePlaylist(String),
    RestoreBackup(String),
    RestoreLibraryBackup(PathBuf),
    RemoveLyrics,
    ClearSavedLyrics,
}

pub(crate) struct UpdateOutcome {
    channel: String,
    result: std::result::Result<updates::UpdateCheck, updates::UpdateError>,
}

pub(crate) enum UpdateDownloadEvent {
    Progress(u64, Option<u64>),
    Completed(Result<PathBuf, String>),
}

thread_local! {
    static APP_INSTANCE: RefCell<Option<Rc<RefCell<App>>>> = const { RefCell::new(None) };
}

pub(crate) fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP_INSTANCE.with(|cell| {
        let binding = cell.borrow();
        let app_rc = binding.as_ref()?;
        let mut app = app_rc.try_borrow_mut().ok()?;
        Some(f(&mut *app))
    })
}

pub(crate) struct App {
    pub(crate) ui: AppWindow,
    pub(crate) store: LibraryStore,
    pub(crate) settings: PlayerSettings,
    pub(crate) engine: music_player_core::AudioEngine,
    pub(crate) coordinator: PlaybackCoordinator,
    pub(crate) listening: PlaybackListeningTracker,
    pub(crate) pending_listening_ms: u64,
    pub(crate) scan: LibraryScanCoordinator,
    pub(crate) watcher: LibraryFileWatcher,
    pub(crate) availability: TrackAvailabilityService,
    pub(crate) scan_progress_rx: Option<Receiver<ScanProgress>>,
    pub(crate) pending_extension_rescan: bool,
    pub(crate) lyrics_rx: Option<Receiver<std::result::Result<Vec<LyricsSearchResult>, String>>>,
    pub(crate) auto_lyrics_rx: Option<
        Receiver<(
            String,
            u64,
            bool,
            std::result::Result<Option<music_player_core::lyrics::LyricsMatch>, String>,
        )>,
    >,
    pub(crate) prefetch_lyrics_tx: Sender<(
        String,
        u64,
        std::result::Result<Option<music_player_core::lyrics::LyricsMatch>, String>,
        bool,
        bool,
    )>,
    pub(crate) prefetch_lyrics_rx: Receiver<(
        String,
        u64,
        std::result::Result<Option<music_player_core::lyrics::LyricsMatch>, String>,
        bool,
        bool,
    )>,
    pub(crate) lyrics_cache: HashMap<
        String,
        (
            Instant,
            Option<music_player_core::lyrics::LyricsMatch>,
            bool,
        ),
    >,
    pub(crate) lyrics_in_flight: HashSet<String>,
    pub(crate) lyrics_results: Vec<LyricsSearchResult>,
    pub(crate) notice_timer: Timer,
    pub(crate) seek_wheel_timer: Timer,
    pub(crate) scan_timer: Timer,
    pub(crate) crossfade_timer: Timer,
    pub(crate) seek_preview_ms: Option<u64>,
    pub(crate) current: Option<Track>,
    pub(crate) id_to_path: HashMap<String, String>,
    pub(crate) view_paths: Vec<String>,
    home_mixes: Vec<Vec<String>>,
    pub(crate) history: Vec<NavContext>,
    pub(crate) history_pos: usize,
    pub(crate) crossfade_in_progress: bool,
    pub(crate) crossfade_source_index: Option<usize>,
    pub(crate) crossfade_failure_source: Option<String>,
    pub(crate) crossfade_target_path: Option<String>,
    pub(crate) volume: u32,
    pub(crate) persisted_volume: i64,
    pub(crate) pending_volume: Option<u32>,
    pub(crate) sleep_deadline: Option<Instant>,
    pub(crate) sleep_end_of_track: bool,
    pub(crate) last_session_save: Instant,
    pub(crate) last_wal: Instant,
    pub(crate) last_vol_debounce: Instant,
    pub(crate) last_artwork_refresh: Instant,
    pub(crate) artwork_refresh_pending: bool,
    pub(crate) eq_preset: String,
    pub(crate) eq_bands: [f32; 10],
    pub(crate) eq_preamp: f32,
    pub(crate) eq_dirty: bool,
    pub(crate) tracks_offset: usize,
    pub(crate) groups_offset: usize,
    pub(crate) queue_display_limit: usize,
    pub(crate) group_total: i64,
    pub(crate) dup_sort: String,
    pub(crate) dup_desc: bool,
    pub(crate) dup_page: usize,
    pub(crate) duplicate_fingerprints_ready: bool,
    pub(crate) duplicate_fingerprints_dirty: bool,
    pub(crate) duplicate_prepare_rx: Option<Receiver<std::result::Result<(), String>>>,
    pub(crate) details_target: Option<String>,
    pub(crate) tags_target: Option<String>,
    pub(crate) tags_pending_artwork: Option<String>,
    pub(crate) tags_additional: Vec<(String, String)>,
    pub(crate) tags_custom: Vec<(String, String)>,
    pub(crate) lyrics_target: Option<String>,
    pub(crate) lyrics_session_provider: Option<String>,
    pub(crate) lyrics_session_style: Option<String>,
    pub(crate) lyrics_provider_generation: u64,
    pub(crate) lyrics_request_generation: u64,
    pub(crate) lyrics_retry_schedule: HashMap<String, (Instant, u8)>,
    pub(crate) lyrics_doc: Option<music_player_core::LyricsDocument>,
    pub(crate) lyrics_raw: Option<String>,
    pub(crate) lyric_anchor: Option<(u64, Instant, u64)>,
    pub(crate) lyrics_timed: bool,
    pub(crate) lyrics_display_lines: Vec<LyricLineItem>,
    pub(crate) lyrics_share_mode: bool,
    pub(crate) edit_target: Option<String>,
    pub(crate) edit_lyrics_original: String,
    lyric_edits: Vec<(SharedString, i32, SharedString)>,
    lyric_revision: usize,
    pub(crate) context_target: Option<String>,
    pub(crate) confirm_action: Option<ConfirmAction>,
    pub(crate) add_playlist_track: Option<String>,
    pub(crate) pending_external_playlist_paths: Option<Vec<String>>,
    pub(crate) playlists: Vec<PlaylistSummary>,
    pub(crate) group_items: Vec<GroupItem>,
    pub(crate) artist_album_items: Vec<GroupItem>,
    pub(crate) log_folder: PathBuf,
    pub(crate) os: Option<os::OsIntegration>,
    pub(crate) os_attached: bool,
    pub(crate) video_host: Option<video_window::VideoHost>,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) video_attach_gen: u64,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) pending_video_path: Option<String>,
    pub(crate) audio_devices: Vec<os_shell::AudioOutputDevice>,
    pub(crate) vlc_prep:
        Option<std::thread::JoinHandle<Option<music_player_core::audio::PreparedVlc>>>,
    pub(crate) deferred_audio_pending: bool,
    pub(crate) pending_session_resume: Option<(Track, u64)>,
    pub(crate) search_debounce: Option<(Instant, String)>,
    pub(crate) update_rx: Option<Receiver<UpdateOutcome>>,
    pub(crate) update_download_rx: Option<Receiver<UpdateDownloadEvent>>,
    pub(crate) update_downloaded_path: Option<PathBuf>,
    pub(crate) update_check_manual: bool,
    pub(crate) artwork_repair_rx: Option<Receiver<usize>>,
    pub(crate) unmuted_volume: Option<u32>,
    pub(crate) scan_outcome_time: Option<Instant>,
    pub(crate) track_cache: HashMap<String, Track>,
    pub(crate) startup_scan_deferred: bool,
    pub(crate) library_restore_in_progress: bool,
    pub(crate) started: bool,
    pub(crate) allow_quit: bool,
    pub(crate) library_epoch: u64,
    pub(crate) query_generation: u64,
    pub(crate) track_view_cache: HashMap<
        String,
        (
            u64,
            Vec<TrackItem>,
            Vec<String>,
            HashMap<String, String>,
            i64,
        ),
    >,
    pub(crate) group_view_cache: HashMap<String, (u64, Vec<GroupItem>, i64)>,
    pub(crate) metadata_engine: HybridMetadataEngine,
    pub(crate) query_dispatcher: QueryDispatcher,
}

impl App {
    pub(crate) fn new(ui: AppWindow) -> Self {
        let store = LibraryStore::in_app_data().expect("could not open the library database");
        let settings = PlayerSettings::new(store.clone());
        let scan = LibraryScanCoordinator::new(&store)
            .with_artwork_cache(artwork_cache_dir())
            .with_completion_notifier(|| {
                let _ = slint::invoke_from_event_loop(|| {
                    with_app(|app| {
                        app.poll_scan();
                    });
                });
            });
        let metadata_engine = HybridMetadataEngine::new();
        let log_folder = LocalAppLog::shared().folder().to_path_buf();
        let persisted_volume = settings.int_or(music_player_core::settings::keys::VOLUME, 75);
        let volume = persisted_volume.clamp(0, 100) as u32;
        let crossfade_ms = settings.crossfade_seconds() as u64 * 1000;
        let coordinator =
            PlaybackCoordinator::with_crossfade_ms(QueueCoordinator::new(), crossfade_ms);
        let mut engine = music_player_core::AudioEngine::deferred();
        let _ = engine.set_volume(volume);
        let _ = engine.set_replay_gain_mode(
            &settings
                .raw(music_player_core::settings::keys::REPLAY_GAIN_MODE)
                .unwrap_or_else(|| "Off".into()),
        );
        let mut eq_preset = settings.eq_current();
        if eq_preset.trim().is_empty() {
            eq_preset = "Off".into();
        }
        let (eq_bands, eq_preamp) = if eq_preset == "Off" {
            (
                settings.eq_bands().unwrap_or([0.0; 10]),
                settings.eq_preamp().unwrap_or(NEUTRAL_EQUALIZER_PREAMP),
            )
        } else if let Some((bands, preamp)) = settings.saved_eq_preset(&eq_preset) {
            (bands, preamp)
        } else if let Some((bands, preamp)) = engine.preset_curve(&eq_preset) {
            (bands, preamp)
        } else {
            (
                settings.eq_bands().unwrap_or([0.0; 10]),
                settings.eq_preamp().unwrap_or(NEUTRAL_EQUALIZER_PREAMP),
            )
        };
        let now = Instant::now();
        let (prefetch_lyrics_tx, prefetch_lyrics_rx) = mpsc::channel();
        static WATCHER_WAKE_PENDING: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        let watcher = LibraryFileWatcher::new().with_wake_notifier(|| {
            if !WATCHER_WAKE_PENDING.swap(true, std::sync::atomic::Ordering::SeqCst) {
                let _ = slint::invoke_from_event_loop(|| {
                    WATCHER_WAKE_PENDING.store(false, std::sync::atomic::Ordering::SeqCst);
                    with_app(|app| {
                        app.pump_watcher();
                    });
                });
            }
        });
        Self {
            ui,
            availability: TrackAvailabilityService::new(&store)
                .with_artwork_directory(artwork_cache_dir()),
            store,
            settings,
            engine,
            coordinator,
            listening: PlaybackListeningTracker::new(),
            pending_listening_ms: 0,
            scan,
            watcher,
            scan_progress_rx: None,
            pending_extension_rescan: false,
            lyrics_rx: None,
            auto_lyrics_rx: None,
            prefetch_lyrics_tx,
            prefetch_lyrics_rx,
            lyrics_cache: HashMap::new(),
            lyrics_in_flight: HashSet::new(),
            lyrics_results: Vec::new(),
            notice_timer: Timer::default(),
            seek_wheel_timer: Timer::default(),
            scan_timer: Timer::default(),
            crossfade_timer: Timer::default(),
            seek_preview_ms: None,
            current: None,
            id_to_path: HashMap::new(),
            view_paths: Vec::new(),
            home_mixes: Vec::new(),
            history: Vec::new(),
            history_pos: 0,
            crossfade_in_progress: false,
            crossfade_source_index: None,
            crossfade_failure_source: None,
            crossfade_target_path: None,
            volume,
            persisted_volume,
            pending_volume: None,
            sleep_deadline: None,
            sleep_end_of_track: false,
            last_session_save: now,
            last_wal: now,
            last_vol_debounce: now,
            last_artwork_refresh: now,
            artwork_refresh_pending: false,
            eq_preset,
            eq_bands,
            eq_preamp,
            eq_dirty: false,
            tracks_offset: 0,
            groups_offset: 0,
            queue_display_limit: 200,
            group_total: 0,
            dup_sort: "Title".into(),
            dup_desc: false,
            dup_page: 0,
            duplicate_fingerprints_ready: false,
            duplicate_fingerprints_dirty: false,
            duplicate_prepare_rx: None,
            details_target: None,
            tags_target: None,
            tags_pending_artwork: None,
            tags_additional: Vec::new(),
            tags_custom: Vec::new(),
            lyrics_target: None,
            lyrics_session_provider: None,
            lyrics_session_style: None,
            lyrics_provider_generation: 0,
            lyrics_request_generation: 0,
            lyrics_retry_schedule: HashMap::new(),
            lyrics_doc: None,
            lyrics_raw: None,
            lyric_anchor: None,
            lyrics_timed: false,
            lyrics_display_lines: Vec::new(),
            lyrics_share_mode: false,
            edit_target: None,
            edit_lyrics_original: String::new(),
            lyric_edits: Vec::new(),
            lyric_revision: 0,
            context_target: None,
            confirm_action: None,
            add_playlist_track: None,
            pending_external_playlist_paths: None,
            playlists: Vec::new(),
            group_items: Vec::new(),
            artist_album_items: Vec::new(),
            log_folder,
            os: os::OsIntegration::start(),
            os_attached: false,
            video_host: None,
            video_attach_gen: 0,
            pending_video_path: None,
            audio_devices: Vec::new(),
            vlc_prep: None,
            deferred_audio_pending: true,
            pending_session_resume: None,
            search_debounce: None,
            update_rx: None,
            update_download_rx: None,
            update_downloaded_path: None,
            update_check_manual: false,
            artwork_repair_rx: None,
            unmuted_volume: None,
            scan_outcome_time: None,
            track_cache: HashMap::new(),
            startup_scan_deferred: true,
            library_restore_in_progress: false,
            started: false,
            allow_quit: false,
            library_epoch: 0,
            query_generation: 0,
            track_view_cache: HashMap::new(),
            group_view_cache: HashMap::new(),
            metadata_engine,
            query_dispatcher: QueryDispatcher::new(),
        }
    }

    pub(crate) fn advance_query_generation(&mut self) {
        self.query_generation = self.query_generation.wrapping_add(1);
        self.query_dispatcher.cancel_below(self.query_generation);
    }

    pub(crate) fn invalidate_view_caches(&mut self) {
        self.library_epoch = self.library_epoch.wrapping_add(1);
        self.advance_query_generation();
        self.track_view_cache.clear();
        self.group_view_cache.clear();
        self.groups_offset = 0;
    }
}

fn main() -> std::result::Result<(), slint::PlatformError> {
    LocalAppLog::shared().install_panic_hook();
    let cli_args: Vec<String> = std::env::args().skip(1).collect();

    // Native file association registration and COM DropTarget local server:
    if cli_args.iter().any(|a| a == "--shell-drop-target") {
        if let Err(e) = shell_drop::run_drop_target_server() {
            LocalAppLog::shared().error(
                "shell-selection",
                "Explorer drop-target server failed.",
                Some(&e),
            );
            std::process::exit(1);
        }
        return Ok(());
    }
    if cli_args
        .iter()
        .any(|a| a == "--register-associations" || a == "registerassociations")
    {
        if let Err(e) = os_associations::register_associations() {
            eprintln!("Failed to register file associations: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if cli_args
        .iter()
        .any(|a| a == "--unregister-associations" || a == "unregisterassociations")
    {
        if let Err(e) = os_associations::unregister_associations() {
            eprintln!("Failed to unregister file associations: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }

    // Single instance: a duplicate launch asks the running instance to show
    // its window and exits, handing off any files passed via CLI.
    if !os::acquire_single_instance(&cli_args) {
        return Ok(());
    }
    let ui = AppWindow::new()?;
    let app = Rc::new(RefCell::new(App::new(ui.clone_strong())));
    // Pre-warm LibVLC with the persisted ReplayGain mode off the UI thread.
    let replay_gain_mode = app
        .borrow()
        .settings
        .raw(music_player_core::settings::keys::REPLAY_GAIN_MODE)
        .unwrap_or_else(|| "Off".into());
    let vlc_prep = std::thread::Builder::new()
        .name("vlc-prewarm".into())
        .spawn(move || music_player_core::AudioEngine::prepare_vlc(&replay_gain_mode))
        .ok();
    app.borrow_mut().vlc_prep = vlc_prep;
    let (activation_verb, activation_paths) = os::parse_activation_args(&cli_args);
    let launch_mini_player = activation_verb == "play"
        && !activation_paths.is_empty()
        && app.borrow().settings.bool_or("mini-player-on-open", false);
    let startup = if launch_mini_player {
        None
    } else {
        splash::Splash::try_show()
    };
    if let Some(splash) = &startup {
        splash.set_status("Preparing your library…");
    }
    APP_INSTANCE.with(|cell| *cell.borrow_mut() = Some(app.clone()));

    // Register all Slint action callbacks.
    ui::callbacks::register_all(&ui, app.clone());

    // Explorer launches can start with the compact surface before the full library UI is shown.
    if launch_mini_player {
        let state = ui.global::<State>();
        state.set_mini_player_mode(true);
        state.set_mini_player_on_open(true);
        state.set_transparent_window(app.borrow().settings.bool_or("transparent-window", false));
        state
            .set_window_transparency(app.borrow().settings.int_or("window-transparency", 0) as i32);
        let mini_size = {
            let app = app.borrow();
            (
                app.settings
                    .int_or("mini-window-width", 296)
                    .clamp(280, 640) as f32,
                app.settings
                    .int_or("mini-window-height", 352)
                    .clamp(332, 720) as f32,
            )
        };
        ui.window()
            .set_size(slint::LogicalSize::new(mini_size.0, mini_size.1));
        state.set_window_width(mini_size.0 as i32);
        state.set_window_height(mini_size.1 as i32);
    } else {
        ui.set_full_player_enabled(true);
        // Restore a useful desktop size, leaving room for the library and the
        // now-playing pane. Keep larger saved sizes available for ultrawide screens.
        let store = &app.borrow().store;
        // These settings are Slint logical pixels. Legacy window-pos-w/h
        // values were physical Win32 pixels and enlarged the window at high DPI.
        let w = store
            .get_setting("window-width")
            .ok()
            .flatten()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1120)
            .clamp(720, 1920);
        let h = store
            .get_setting("window-height")
            .ok()
            .flatten()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(700)
            .clamp(500, 1200);
        ui.window()
            .set_size(slint::LogicalSize::new(w as f32, h as f32));
        let state = ui.global::<State>();
        state.set_window_width(w as i32);
        state.set_window_height(h as i32);
    }

    // Show UI and dismiss splash immediately for instantaneous launch
    ui.show()?;
    drop(startup);
    if launch_mini_player {
        use slint::winit_030::{winit::window::WindowLevel, WinitWindowAccessor};
        ui.window().with_winit_window(|window| {
            window.set_window_level(WindowLevel::AlwaysOnTop);
        });
    }

    // Intercept window close button to keep running in the Windows notification
    // area when `minimize-to-tray` is enabled (matching TrayIconService.cs).
    {
        let a = app.clone();
        let ui_weak = ui.as_weak();
        ui.window().on_close_requested(move || {
            let mut app_ref = a.borrow_mut();
            let close_hwnd = app_ref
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
            if app_ref.ui.global::<State>().get_mini_player_mode() {
                native_io::save_mini_window_placement(close_hwnd, &app_ref.store);
            } else {
                native_io::save_window_placement(close_hwnd, &app_ref.store);
            }
            let minimize_to_tray = app_ref.ui.global::<State>().get_minimize_to_tray();
            if minimize_to_tray && !app_ref.allow_quit && app_ref.os.is_some() {
                app_ref.flush_pending_persistence();
                if let Some(ui) = ui_weak.upgrade() {
                    let _ = ui.hide();
                }
                slint::CloseRequestResponse::KeepWindowShown
            } else {
                slint::CloseRequestResponse::HideWindow
            }
        });
    }

    let hwnd = ui
        .window()
        .window_handle()
        .window_handle()
        .ok()
        .and_then(|handle| match handle.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        })
        .unwrap_or(0);
    if launch_mini_player {
        native_io::restore_mini_window_placement(hwnd, &app.borrow().store);
    } else {
        let _ = native_io::restore_window_placement(hwnd, &app.borrow().store);
    }

    // Run heavy non-critical hydration (LibVLC attach, audio device discovery,
    // session track pre-open, smart playlist counts, background scan) right after the
    // first frame paints so the window opens nearly instantaneously.
    {
        let a = app.clone();
        let initial_verb = activation_verb.clone();
        let initial_paths = activation_paths.clone();
        Timer::single_shot(Duration::from_millis(16), move || {
            let mut app = a.borrow_mut();
            if launch_mini_player {
                app.ensure_audio_engine_ready();
                app.play_external_files(&initial_paths);
                app.publish_appearance();
            } else {
                if !app.started {
                    app.startup();
                }
                // Restore the session before handling Explorer activations so it cannot
                // overwrite the requested track or queue.
                if !initial_paths.is_empty() {
                    app.ensure_audio_engine_ready();
                    if initial_verb == "addtoqueue" {
                        app.add_external_files_to_queue(&initial_paths);
                    } else if initial_verb == "createplaylist" {
                        app.create_playlist_with_external_files(&initial_paths);
                    } else {
                        app.play_external_files(&initial_paths);
                    }
                }
                app.complete_deferred_startup();
            }
        });
    }

    {
        use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};
        let drop_queue: Rc<RefCell<Vec<PathBuf>>> = Rc::new(RefCell::new(Vec::new()));
        let drop_timer = Rc::new(Timer::default());
        let drop_hover_timer = Timer::default();
        let a = app.clone();
        let dq = drop_queue.clone();
        let dt = drop_timer.clone();
        let hover_app = app.clone();
        let last_probe = std::cell::Cell::new(Instant::now());
        ui.window().on_winit_window_event(move |win, event| {
            match event {
                WindowEvent::Focused(true) if last_probe.get().elapsed() >= Duration::from_secs(15) => {
                    if let Ok(app) = a.try_borrow() {
                        last_probe.set(Instant::now());
                        app.probe_index(true);
                    }
                }
                WindowEvent::CursorMoved { position, .. }
                    if a.borrow().ui.global::<State>().get_file_drop_visible() =>
                {
                    let add = position.x >= f64::from(win.size().width) / 2.0;
                    a.borrow()
                        .ui
                        .global::<State>()
                        .set_file_drop_target(ss(if add { "Add to queue" } else { "Play now" }));
                }
                WindowEvent::HoveredFile(_) => {
                    a.borrow()
                        .ui
                        .global::<State>()
                        .set_file_drop_target(ss("Play now"));
                    a.borrow().ui.global::<State>().set_file_drop_visible(true);
                    let hover_app = hover_app.clone();
                    drop_hover_timer.start(
                        TimerMode::Repeated,
                        Duration::from_millis(16),
                        move || {
                            let app = hover_app.borrow();
                            let state = app.ui.global::<State>();
                            if !state.get_file_drop_visible() {
                                return;
                            }
                            let target = app
                                .ui
                                .window()
                                .with_winit_window(cursor_over_queue_drop_zone)
                                .flatten();
                            if let Some(target) = target {
                                state.set_file_drop_target(ss(if target {
                                    "Add to queue"
                                } else {
                                    "Play now"
                                }));
                            }
                        },
                    );
                }
                WindowEvent::HoveredFileCancelled => {
                    drop_hover_timer.stop();
                    a.borrow().ui.global::<State>().set_file_drop_visible(false);
                }
                WindowEvent::DroppedFile(path) => {
                    drop_hover_timer.stop();
                    let add_to_queue = {
                        let app = a.borrow();
                        let state = app.ui.global::<State>();
                        let add = state.get_file_drop_target() == "Add to queue";
                        state.set_file_drop_visible(false);
                        add
                    };
                    dq.borrow_mut().push(path.clone());
                    let a2 = a.clone();
                    let dq2 = dq.clone();
                    dt.start(
                        TimerMode::SingleShot,
                        Duration::from_millis(40),
                        move || {
                            let paths = std::mem::take(&mut *dq2.borrow_mut());
                            if !paths.is_empty() {
                                a2.borrow_mut().handle_dropped_paths(&paths, add_to_queue);
                            }
                        },
                    );
                }
                _ => {}
            }
            EventResult::Propagate
        });
    }

    // High-frequency word-timing clock: stays completely stopped when idle,
    // paused, or browsing other views so the UI thread avoids unnecessary 20Hz wakeups.
    let lyrics_clock = Rc::new(Timer::default());
    let lyrics_clock_active = Rc::new(std::cell::Cell::new(false));

    // Engine-room clock drives playback, background pollers, and dynamically
    // starts/stops the 50 ms word-timing clock only when actively needed.
    let clock = Timer::default();
    {
        let a = app.clone();
        let lc = lyrics_clock.clone();
        let lc_active = lyrics_clock_active.clone();
        clock.start(TimerMode::Repeated, Duration::from_millis(250), move || {
            let needs_word_clock = {
                let mut app = a.borrow_mut();
                app.tick();
                let state = app.ui.global::<State>();
                let window = app.ui.window();
                let visible = window.is_visible() && !window.is_minimized();
                state.set_playback_motion_visible(visible);
                let lyrics_visible = visible
                    && (state.get_view() == "Lyrics"
                        || (state.get_immersive_player_open()
                            && state.get_immersive_lyrics_open()));
                lyrics_visible
                    && app.active_lyrics_style() == "Word by word"
                    && app.engine.is_playing()
                    && app
                        .lyrics_doc
                        .as_ref()
                        .is_some_and(|doc| doc.lines.iter().any(|line| !line.words.is_empty()))
            };
            if needs_word_clock && !lc_active.get() {
                lc_active.set(true);
                let a_word = a.clone();
                lc.start(TimerMode::Repeated, Duration::from_millis(33), move || {
                    let mut app = a_word.borrow_mut();
                    if app.engine.is_playing() {
                        let position = app.engine.position_ms();
                        app.update_lyrics_position(position);
                    }
                });
            } else if !needs_word_clock && lc_active.get() {
                lc.stop();
                lc_active.set(false);
            }
        });
    }

    ui.run()?;
    let mini_player_mode = app.borrow().ui.global::<State>().get_mini_player_mode();
    if mini_player_mode {
        native_io::save_mini_window_placement(hwnd, &app.borrow().store);
    } else {
        native_io::save_window_placement(hwnd, &app.borrow().store);
    }
    os_shell::detach();
    {
        let mut app_borrow = app.borrow_mut();
        app_borrow.close_video_window(false);
        app_borrow.scan.cancel();
        app_borrow.persist_listening_time();
        app_borrow.flush_pending_persistence();
    }
    APP_INSTANCE.with(|cell| *cell.borrow_mut() = None);
    Ok(())
}
