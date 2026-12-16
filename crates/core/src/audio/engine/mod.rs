use std::collections::HashSet;
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::equalizer::{EQUALIZER_BANDS, EQUALIZER_PREAMP_LIMIT, NEUTRAL_EQUALIZER_PREAMP};

mod crossfade;
mod equalizer;
mod vlc;

/// Video subtitle track entry returned by LibVLC SPU enumeration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoSubtitleTrack {
    pub id: i32,
    pub name: String,
}

#[repr(C)]
struct VlcTrackDescription {
    id: i32,
    name: *const c_char,
    next: *mut VlcTrackDescription,
}

/// Opaque initialized LibVLC instance ready to attach to `AudioEngine`.
pub struct PreparedVlc(VlcContext);

// SAFETY: `PreparedVlc` contains only a freshly constructed, unplayed `libvlc_instance_t`
// handle with no active `PlayerHandle` instances or thread-bound state; moving it once
// to the owner UI thread after initialization on a background worker is safe.
unsafe impl Send for PreparedVlc {}

/// VLC Windows volume scale cubes the slider value; crossfade gains are
/// converted back into that scale (see `crossfade_volumes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackStatus {
    Stopped,
    Playing,
    Paused,
}

/// libvlc event type identifiers (from libvlc_events.h, VLC 3.x).
pub mod vlc_event {
    pub const MEDIA_PLAYER_TIME_CHANGED: i32 = 0x100;
    pub const MEDIA_PLAYER_LENGTH_CHANGED: i32 = 0x101;
    pub const MEDIA_PLAYER_PLAYING: i32 = 0x104;
    pub const MEDIA_PLAYER_END_REACHED: i32 = 0x106;
    pub const MEDIA_PLAYER_ENCOUNTERED_ERROR: i32 = 0x108;
    pub const MEDIA_PLAYER_STOPPED: i32 = 0x10A;
}

/// libvlc_media_player_get_state values (libvlc_state_t, VLC 3.x).
pub mod vlc_state {
    pub const NOTHING_SPECIAL: i32 = 0;
    pub const OPENING: i32 = 1;
    pub const BUFFERING: i32 = 2;
    pub const PLAYING: i32 = 3;
    pub const PAUSED: i32 = 4;
    pub const STOPPED: i32 = 5;
    pub const ENDED: i32 = 6;
    pub const ERROR: i32 = 7;
}

/// Flags queued by native VLC event callbacks. Callbacks only ever set flags;
/// the owner thread polls and consumes them (mirroring the C# QueuePlayerEvent
/// thread-pool pattern without calling back into libvlc from the callback).
#[derive(Debug, Default)]
pub struct EventFlags {
    pub end_reached: AtomicBool,
    pub encountered_error: AtomicBool,
    pub started: AtomicBool,
    /// Media generation the flags belong to; the owner bumps the engine's
    /// generation on play/seek/stop and rebinding media, so stale events can
    /// be rejected (mirrors `PlayerSubscription.Generation`).
    pub generation: AtomicU64,
}

impl EventFlags {
    fn take_end_reached(&self) -> bool {
        self.end_reached.swap(false, Ordering::SeqCst)
    }

    fn take_encountered_error(&self) -> bool {
        self.encountered_error.swap(false, Ordering::SeqCst)
    }

    fn take_started(&self) -> bool {
        self.started.swap(false, Ordering::SeqCst)
    }
}

/// Native VLC event callback shape: arg1 is the event pointer, arg2 the user
/// data attached at `libvlc_event_attach`.
type VlcEventCallback = unsafe extern "C" fn(*const c_void, *mut c_void);

// Native callbacks must leave immediately: they never call back into libvlc
// and only publish flags for the owner thread to poll.
unsafe extern "C" fn vlc_end_reached_callback(_event: *const c_void, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let flags = &*(user_data as *const EventFlags);
    flags.end_reached.store(true, Ordering::SeqCst);
}

unsafe extern "C" fn vlc_encountered_error_callback(_event: *const c_void, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let flags = &*(user_data as *const EventFlags);
    flags.encountered_error.store(true, Ordering::SeqCst);
}

unsafe extern "C" fn vlc_playing_callback(_event: *const c_void, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let flags = &*(user_data as *const EventFlags);
    flags.started.store(true, Ordering::SeqCst);
}

struct PlayerHandle {
    player: *mut c_void,
    /// Owned by the player; never released separately.
    event_manager: *mut c_void,
    media: *mut c_void,
    /// Leaked to the native callbacks (see `create_player_handle`).
    user_data: *mut c_void,
    flags: Arc<EventFlags>,
    fn_event_detach: unsafe extern "C" fn(*mut c_void, i32, VlcEventCallback, *mut c_void),
    fn_player_stop: unsafe extern "C" fn(*mut c_void),
    fn_player_release: unsafe extern "C" fn(*mut c_void),
    fn_media_release: unsafe extern "C" fn(*mut c_void),
}

impl Drop for PlayerHandle {
    fn drop(&mut self) {
        unsafe {
            if !self.player.is_null() {
                (self.fn_player_stop)(self.player);
            }
            if !self.event_manager.is_null() {
                (self.fn_event_detach)(
                    self.event_manager,
                    vlc_event::MEDIA_PLAYER_END_REACHED,
                    vlc_end_reached_callback,
                    self.user_data,
                );
                (self.fn_event_detach)(
                    self.event_manager,
                    vlc_event::MEDIA_PLAYER_ENCOUNTERED_ERROR,
                    vlc_encountered_error_callback,
                    self.user_data,
                );
                (self.fn_event_detach)(
                    self.event_manager,
                    vlc_event::MEDIA_PLAYER_PLAYING,
                    vlc_playing_callback,
                    self.user_data,
                );
            }
            // LibVLC stores this opaque Arc reference for its callbacks. The
            // event detach calls above wait for pending callbacks to finish,
            // so the retained strong reference can now be reclaimed.
            if !self.user_data.is_null() {
                drop(Arc::from_raw(self.user_data as *const EventFlags));
                self.user_data = std::ptr::null_mut();
            }
            if !self.player.is_null() {
                (self.fn_player_release)(self.player);
            }
            if !self.media.is_null() {
                (self.fn_media_release)(self.media);
            }
        }
    }
}

struct VlcContext {
    _lib: libloading::Library,
    replay_gain_mode: String,
    active: Option<PlayerHandle>,
    spare: Option<PlayerHandle>,
    instance: *mut c_void,

    // Function pointers
    fn_release: unsafe extern "C" fn(*mut c_void),
    fn_media_new_path: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    fn_media_release: unsafe extern "C" fn(*mut c_void),
    fn_media_add_option: unsafe extern "C" fn(*mut c_void, *const c_char),
    fn_player_new_from_media: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    fn_player_play: unsafe extern "C" fn(*mut c_void) -> i32,
    /// Part of the loaded symbol table; playback state changes go through
    /// `set_pause` (see `pause`).
    #[allow(dead_code)]
    fn_player_pause: unsafe extern "C" fn(*mut c_void),
    fn_player_set_pause: unsafe extern "C" fn(*mut c_void, i32),
    fn_player_stop: unsafe extern "C" fn(*mut c_void),
    fn_player_release: unsafe extern "C" fn(*mut c_void),
    fn_player_get_time: unsafe extern "C" fn(*mut c_void) -> i64,
    fn_player_set_time: unsafe extern "C" fn(*mut c_void, i64),
    fn_player_get_length: unsafe extern "C" fn(*mut c_void) -> i64,
    fn_player_is_playing: unsafe extern "C" fn(*mut c_void) -> i32,
    fn_player_get_state: unsafe extern "C" fn(*mut c_void) -> i32,
    fn_audio_set_volume: unsafe extern "C" fn(*mut c_void, i32) -> i32,
    fn_audio_get_volume: unsafe extern "C" fn(*mut c_void) -> i32,
    fn_audio_output_set: Option<unsafe extern "C" fn(*mut c_void, *const c_char) -> i32>,
    fn_audio_output_device_set:
        Option<unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char)>,
    fn_event_manager: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    fn_event_attach: unsafe extern "C" fn(*mut c_void, i32, VlcEventCallback, *mut c_void) -> i32,
    fn_event_detach: unsafe extern "C" fn(*mut c_void, i32, VlcEventCallback, *mut c_void),
    fn_event_type_name: Option<unsafe extern "C" fn(i32) -> *const c_char>,

    // Equalizer function pointers
    fn_equalizer_new: unsafe extern "C" fn() -> *mut c_void,
    fn_equalizer_new_from_preset: unsafe extern "C" fn(u32) -> *mut c_void,
    fn_equalizer_get_preamp: unsafe extern "C" fn(*mut c_void) -> f32,
    fn_equalizer_set_preamp: unsafe extern "C" fn(*mut c_void, f32) -> i32,
    fn_equalizer_get_amp: unsafe extern "C" fn(*mut c_void, u32) -> f32,
    fn_equalizer_set_amp: unsafe extern "C" fn(*mut c_void, f32, u32) -> i32,
    fn_equalizer_release: unsafe extern "C" fn(*mut c_void),
    fn_player_set_equalizer: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32,
    fn_equalizer_preset_count: unsafe extern "C" fn() -> u32,
    fn_equalizer_preset_name: unsafe extern "C" fn(u32) -> *const c_char,
    fn_equalizer_band_count: unsafe extern "C" fn() -> u32,
    fn_equalizer_band_frequency: unsafe extern "C" fn(u32) -> f32,
    fn_player_set_rate: unsafe extern "C" fn(*mut c_void, f32) -> i32,
    fn_player_get_rate: unsafe extern "C" fn(*mut c_void) -> f32,

    // Video surface / subtitle / snapshot function pointers
    fn_media_player_set_hwnd: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>,
    fn_video_get_spu: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
    fn_video_set_spu: Option<unsafe extern "C" fn(*mut c_void, i32) -> i32>,
    fn_video_get_spu_description:
        Option<unsafe extern "C" fn(*mut c_void) -> *mut VlcTrackDescription>,
    fn_track_description_list_release: Option<unsafe extern "C" fn(*mut VlcTrackDescription)>,
    fn_video_take_snapshot:
        Option<unsafe extern "C" fn(*mut c_void, u32, *const c_char, u32, u32) -> i32>,
}

impl Drop for VlcContext {
    fn drop(&mut self) {
        unsafe {
            // Drop players (which stops, detaches events, and releases) before
            // releasing the libvlc instance, and before the library unloads.
            self.spare = None;
            self.active = None;
            if !self.instance.is_null() {
                (self.fn_release)(self.instance);
            }
        }
    }
}

/// Outcome of `AudioEngine::begin_crossfade` / `AudioEngine::start_crossfade` /
/// `AudioEngine::poll_crossfade`.
#[derive(Debug, Clone, PartialEq)]
pub enum CrossfadeOutcome {
    /// Non-blocking fade initialized; caller should poll `poll_crossfade`
    /// every ~20 ms until `Committed`, `Canceled`, or `Failed`.
    InProgress,
    /// The incoming track is now active; the old player was stopped and
    /// swapped into the spare slot.
    Committed,
    /// The fade was canceled; the outgoing track keeps playing at full volume.
    Canceled,
    /// Crossfade was not attempted (no engine, no current track, zero window,
    /// or an empty tail); the caller should perform a plain start instead.
    Rejected,
    /// The fade was attempted but failed; the outgoing track was restored.
    Failed(String),
}

enum CrossfadeStage {
    Opening { started_at: Instant },
    Holding,
    Resuming { resumed_at: Instant },
    Ramping { ramp_start: Instant },
}

struct CrossfadeMachine {
    next_path: String,
    incoming_start_ms: u64,
    requested_fade_ms: u64,
    fade_ms: u64,
    started_generation: u64,
    stage: CrossfadeStage,
}

/// Port of `PlaybackService.CrossfadeVolumes`: equal-power cube-law gains
/// converted into VLC's cubed Windows volume scale, avoiding a deep midpoint
/// dip. Outgoing = volume * cbrt(cos(progress*pi/2)), incoming =
/// volume * cbrt(sin(progress*pi/2)).
pub fn crossfade_volumes(volume: u32, progress: f64) -> (u32, u32) {
    let volume = volume.min(100) as f64;
    let progress = progress.clamp(0.0, 1.0);
    if progress <= 0.0 {
        return (volume as u32, 0);
    }
    if progress >= 1.0 {
        return (0, volume as u32);
    }
    let angle = progress * std::f64::consts::PI / 2.0;
    (
        (volume * angle.cos().cbrt()).round() as u32,
        (volume * angle.sin().cbrt()).round() as u32,
    )
}

pub struct AudioEngine {
    current_path: Option<String>,
    cue_range: Option<(u64, Option<u64>)>,
    duration_ms: u64,
    volume: u32, // 0..100
    status: PlaybackStatus,
    vlc: Option<VlcContext>,
    /// Mirrors `_mediaGeneration`: bumped on play/seek/stop so stale native
    /// events can be rejected.
    media_generation: u64,
    crossfade_committed_generation: i64,
    crossfade_active: bool,
    crossfade_progress: f64,
    crossfade_machine: Option<CrossfadeMachine>,
    /// Epoch-ms monotonic window (`reconcile_until_ms`) during which freshly
    /// started DirectSound playback reconciles its actual LibVLC volume.
    reconcile_start: Option<(u64, Instant)>,
    // Remembered equalizer settings, applied to future players as well.
    equalizer_preset: Option<String>,
    equalizer_bands: Option<[f32; 10]>,
    equalizer_preamp: f32,
    /// Playback rate (0.5x to 2.0x, normal 1.0)
    playback_rate: f32,
    /// Separate playback rate remembered for video playback (0.5x to 2.0x).
    video_playback_rate: f32,
    /// Video extensions set for detecting video playback tracks.
    video_extensions: HashSet<String>,
    /// True when the active media is a video file.
    video_track: bool,
    /// Native Win32 HWND of the child video host surface (`0` when detached).
    video_hwnd: isize,
    /// DirectSound device GUID selected in Settings (empty = system default).
    audio_output_device: String,
    /// LibVLC ReplayGain metadata mode (`Off`, `Track`, or `Album`).
    replay_gain_mode: String,
    /// Flags used when LibVLC is unavailable and playback runs through MCI.
    fallback_flags: EventFlags,
    mci_last_position: AtomicU64,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioEngine {
    fn default_video_extensions() -> HashSet<String> {
        crate::scanner::scan::VIDEO_EXTENSIONS
            .iter()
            .map(|ext| format!(".{}", ext.to_ascii_lowercase()))
            .collect()
    }

    /// Initializes LibVLC on a background thread so UI construction can run in parallel.
    pub fn prepare_vlc(replay_gain_mode: &str) -> Option<PreparedVlc> {
        Self::try_init_vlc(replay_gain_mode).map(PreparedVlc)
    }

    /// Non-blocking constructor: skips synchronous `libvlc_new()` so startup can
    /// paint the main window immediately and attach `PreparedVlc` via `attach_vlc`.
    pub fn deferred() -> Self {
        Self::with_vlc(None)
    }

    pub fn new() -> Self {
        let vlc = Self::try_init_vlc("Off");
        if vlc.is_none() {
            #[cfg(windows)]
            let message = "LibVLC is unavailable. Playback will try Windows MCI.";
            #[cfg(not(windows))]
            let message = "LibVLC is unavailable. Playback requires the LibVLC runtime.";
            crate::log::LocalAppLog::shared().warning(
                "audio-engine",
                message,
            );
        }
        Self::with_vlc(vlc)
    }

    fn with_vlc(vlc: Option<VlcContext>) -> Self {
        Self {
            current_path: None,
            cue_range: None,
            duration_ms: 0,
            volume: 75,
            status: PlaybackStatus::Stopped,
            vlc,
            media_generation: 0,
            crossfade_committed_generation: -1,
            crossfade_active: false,
            crossfade_progress: 0.0,
            crossfade_machine: None,
            reconcile_start: None,
            equalizer_preset: None,
            equalizer_bands: None,
            equalizer_preamp: NEUTRAL_EQUALIZER_PREAMP,
            playback_rate: 1.0,
            video_playback_rate: 1.0,
            video_extensions: Self::default_video_extensions(),
            video_track: false,
            video_hwnd: 0,
            audio_output_device: String::new(),
            replay_gain_mode: "Off".into(),
            fallback_flags: EventFlags::default(),
            mci_last_position: AtomicU64::new(0),
        }
    }

    pub fn attach_prepared_vlc(&mut self, prepared: Option<PreparedVlc>) {
        if self.vlc.is_none() {
            if let Some(prepared) = prepared {
                let prepared = prepared.0;
                let context = if prepared.replay_gain_mode == self.replay_gain_mode {
                    prepared
                } else {
                    match Self::try_init_vlc(&self.replay_gain_mode) {
                        Some(context) => context,
                        None => prepared,
                    }
                };
                self.replay_gain_mode = context.replay_gain_mode.clone();
                self.vlc = Some(context);
            }
        }
    }

    pub fn set_video_extensions(&mut self, extensions: &[String]) {
        let mut set = Self::default_video_extensions();
        for ext in extensions {
            let trimmed = ext.trim().to_ascii_lowercase();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.starts_with('.') {
                set.insert(trimmed);
            } else {
                set.insert(format!(".{trimmed}"));
            }
        }
        self.video_extensions = set;
    }

    pub fn is_video_path(&self, path: &str) -> bool {
        let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
            return false;
        };
        let dotted = format!(".{}", ext.to_ascii_lowercase());
        self.video_extensions.contains(&dotted)
    }

    pub fn is_video_mode(&self) -> bool {
        self.video_track
    }

    /// Whether this engine has LibVLC's second player available for seamless
    /// transitions. The MCI fallback cannot prepare a muted spare decoder.
    pub fn supports_gapless_transition(&self) -> bool {
        self.vlc.is_some()
    }

    pub fn play_track<P: AsRef<Path>>(&mut self, path: P) -> Result<(), String> {
        let path_ref = path.as_ref();
        let path_str = path_ref.to_string_lossy().to_string();
        let is_video = self.is_video_path(&path_str);

        let chapter = if crate::cue::entry_identity(&path_str).is_some() {
            if self.vlc.is_none() {
                return Err("Playing a CUE track requires LibVLC.".to_string());
            }
            Some(
                crate::cue::resolve_entry(&path_str)
                    .ok_or_else(|| "This CUE track is missing.".to_string())?,
            )
        } else {
            None
        };
        let cue_range = chapter.map(|chapter| (chapter.start_ms(), chapter.end_ms()));

        self.cancel_crossfade_core();
        self.media_generation += 1;
        let generation = self.media_generation;
        self.current_path = None;
        self.status = PlaybackStatus::Stopped;
        self.reconcile_start = None;
        self.duration_ms = 0;
        self.cue_range = None;
        self.video_track = false;
        let volume = self.volume;
        let eq_preset = self.equalizer_preset.clone();
        let eq_bands = self.equalizer_bands;
        let eq_preamp = self.equalizer_preamp;
        let rate = if is_video {
            self.video_playback_rate
        } else {
            self.playback_rate
        };
        let video_hwnd = if is_video { self.video_hwnd } else { 0 };
        if let Some(ref mut vlc) = self.vlc {
            unsafe {
                // Release the previous player and media (stop, detach, release).
                vlc.active = None;

                let media = Self::create_media(vlc, &path_str, is_video)?;
                let handle = match Self::create_player_handle(vlc, media) {
                    Some(handle) => handle,
                    None => {
                        (vlc.fn_media_release)(media);
                        return Err("Failed to create LibVLC media player".into());
                    }
                };
                handle.flags.generation.store(generation, Ordering::SeqCst);

                Self::apply_audio_output(vlc, handle.player, &self.audio_output_device, is_video);
                if let Some(set_hwnd) = vlc.fn_media_player_set_hwnd {
                    (set_hwnd)(handle.player, video_hwnd as *mut c_void);
                }
                (vlc.fn_audio_set_volume)(handle.player, volume as i32);
                (vlc.fn_player_set_rate)(handle.player, rate);
                Self::apply_equalizer_to_player(
                    vlc,
                    &eq_preset,
                    &eq_bands,
                    eq_preamp,
                    handle.player,
                );

                if (vlc.fn_player_play)(handle.player) != 0 {
                    return Err("LibVLC could not start playback".into());
                }
                vlc.active = Some(handle);
            }

            self.current_path = Some(path_str);
            self.cue_range = cue_range;
            self.video_track = is_video;
            self.status = PlaybackStatus::Playing;
            self.reconcile_start = Some((generation, Instant::now()));
            return Ok(());
        }

        self.fallback_flags
            .end_reached
            .store(false, Ordering::SeqCst);
        self.fallback_flags
            .encountered_error
            .store(false, Ordering::SeqCst);
        self.fallback_flags.started.store(false, Ordering::SeqCst);
        self.fallback_flags
            .generation
            .store(self.media_generation, Ordering::SeqCst);
        self.mci_last_position.store(0, Ordering::SeqCst);

        // Fallback to MCI on Windows if LibVLC is not available
        #[cfg(windows)]
        {
            let _ = Self::send_mci("close mp_audio");
            let mci_target = Self::get_short_path(&path_str).unwrap_or_else(|| path_str.clone());
            let open_cmd = format!("open \"{}\" type mpegvideo alias mp_audio", mci_target);
            if let Err(e) = Self::send_mci(&open_cmd) {
                let fallback_cmd = format!("open \"{}\" alias mp_audio", mci_target);
                Self::send_mci(&fallback_cmd).map_err(|e2| format!("{}: {}", e, e2))?;
            }
            let _ = Self::send_mci("set mp_audio time format milliseconds");
            if let Ok(len_str) = Self::send_mci("status mp_audio length") {
                if let Ok(len) = len_str.trim().parse::<u64>() {
                    self.duration_ms = len;
                }
            }
            if let Err(error) = Self::send_mci("play mp_audio") {
                let _ = Self::send_mci("close mp_audio");
                self.duration_ms = 0;
                return Err(error);
            }
            let _ = self.set_volume(self.volume);
            self.current_path = Some(path_str);
            self.video_track = is_video;
            self.status = PlaybackStatus::Playing;
            Ok(())
        }

        #[cfg(not(windows))]
        {
            Err("LibVLC is unavailable. Install the LibVLC runtime to play audio.".into())
        }
    }

    /// Selects the LibVLC DirectSound render endpoint (`""` = system default).
    /// DirectSound picks the endpoint when the stream is created, so an active
    /// song is reopened at the same position (port of PlaybackService.
    /// SelectAudioOutputDevice).
    pub fn set_audio_output_device(&mut self, device_id: &str) -> Result<(), String> {
        let device_id = device_id.trim().to_string();
        if self.audio_output_device == device_id {
            return Ok(());
        }
        self.audio_output_device = device_id.clone();
        if self.vlc.is_none() || self.current_path.is_none() {
            return Ok(());
        }

        let position = self.position_ms();
        let was_playing = self.is_playing();
        self.cancel_crossfade_core();
        self.media_generation += 1;
        let generation = self.media_generation;
        let volume = self.volume;
        let eq_preset = self.equalizer_preset.clone();
        let eq_bands = self.equalizer_bands;
        let eq_preamp = self.equalizer_preamp;
        let path = self.current_path.clone().unwrap_or_default();

        let Some(vlc) = self.vlc.as_mut() else {
            return Ok(());
        };
        let device = self.audio_output_device.clone();
        let is_video = self.video_track;
        let video_hwnd = if is_video { self.video_hwnd } else { 0 };
        let rate = if is_video {
            self.video_playback_rate
        } else {
            self.playback_rate
        };
        unsafe {
            vlc.active = None;
            let media = Self::create_media(vlc, &path, is_video)?;
            let handle = match Self::create_player_handle(vlc, media) {
                Some(handle) => handle,
                None => {
                    (vlc.fn_media_release)(media);
                    return Err("Failed to create LibVLC media player".into());
                }
            };
            handle.flags.generation.store(generation, Ordering::SeqCst);
            Self::apply_audio_output(vlc, handle.player, &device, is_video);
            if let Some(set_hwnd) = vlc.fn_media_player_set_hwnd {
                (set_hwnd)(handle.player, video_hwnd as *mut c_void);
            }
            (vlc.fn_audio_set_volume)(handle.player, volume as i32);
            (vlc.fn_player_set_rate)(handle.player, rate);
            Self::apply_equalizer_to_player(vlc, &eq_preset, &eq_bands, eq_preamp, handle.player);

            if (vlc.fn_player_play)(handle.player) != 0 {
                self.status = PlaybackStatus::Stopped;
                return Err("LibVLC could not reopen audio on the selected output".into());
            }
            if !was_playing {
                (vlc.fn_player_set_pause)(handle.player, 1);
            }
            if position > 0 {
                (vlc.fn_player_set_time)(
                    handle.player,
                    self.cue_range
                        .map_or(position, |(start, _)| start.saturating_add(position))
                        as i64,
                );
            }
            vlc.active = Some(handle);
        }
        self.status = if was_playing {
            PlaybackStatus::Playing
        } else {
            PlaybackStatus::Paused
        };
        self.reconcile_start = Some((generation, Instant::now()));
        Ok(())
    }

    pub fn pause(&mut self) -> Result<(), String> {
        self.cancel_crossfade_core();
        self.reconcile_start = None;
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                unsafe {
                    // Pause() toggles based on native playing state, so a pause
                    // request must set the desired state explicitly.
                    (vlc.fn_player_set_pause)(active.player, 1);
                }
                self.status = PlaybackStatus::Paused;
                return Ok(());
            }
        }

        #[cfg(windows)]
        {
            Self::send_mci("pause mp_audio")?;
        }
        self.status = PlaybackStatus::Paused;
        Ok(())
    }

    pub fn resume(&mut self) -> Result<(), String> {
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                // Resume the existing stream without touching the live audio gain.
                unsafe { (vlc.fn_player_set_pause)(active.player, 0) };
                self.status = PlaybackStatus::Playing;
                return Ok(());
            }
        }

        #[cfg(windows)]
        {
            Self::send_mci("resume mp_audio")?;
        }
        self.status = PlaybackStatus::Playing;
        Ok(())
    }

    pub fn stop(&mut self) -> Result<(), String> {
        self.cancel_crossfade_core();
        self.video_track = false;
        self.media_generation += 1;
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                unsafe {
                    (vlc.fn_player_stop)(active.player);
                }
                self.status = PlaybackStatus::Stopped;
                return Ok(());
            }
        }

        self.fallback_flags
            .generation
            .store(self.media_generation, Ordering::SeqCst);
        self.fallback_flags
            .end_reached
            .store(false, Ordering::SeqCst);
        self.mci_last_position.store(0, Ordering::SeqCst);

        #[cfg(windows)]
        {
            Self::send_mci("stop mp_audio")?;
        }
        self.status = PlaybackStatus::Stopped;
        Ok(())
    }

    pub fn seek(&mut self, position_ms: u64) -> Result<(), String> {
        self.cancel_crossfade_core();
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                unsafe {
                    // A seek invalidates pending events for this media, so it
                    // bumps the generation (mirrors Seek's mediaGeneration++).
                    self.media_generation += 1;
                    active
                        .flags
                        .generation
                        .store(self.media_generation, Ordering::SeqCst);
                    active.flags.end_reached.store(false, Ordering::SeqCst);
                    let source_position = self.cue_range.map_or(position_ms, |(start, end)| {
                        let target = start.saturating_add(position_ms);
                        end.map_or(target, |end| target.min(end.saturating_sub(1)))
                    });
                    (vlc.fn_player_set_time)(active.player, source_position as i64);
                }
                return Ok(());
            }
        }

        self.media_generation += 1;
        self.fallback_flags
            .generation
            .store(self.media_generation, Ordering::SeqCst);
        self.fallback_flags
            .end_reached
            .store(false, Ordering::SeqCst);
        self.mci_last_position.store(0, Ordering::SeqCst);

        #[cfg(windows)]
        {
            let cmd = format!("seek mp_audio to {}", position_ms);
            Self::send_mci(&cmd)?;
            if self.status == PlaybackStatus::Playing {
                Self::send_mci("play mp_audio")?;
            }
        }
        Ok(())
    }

    pub fn set_volume(&mut self, volume: u32) -> Result<(), String> {
        self.volume = volume.min(100);

        if self.crossfade_active {
            self.apply_crossfade_volume_core();
            return Ok(());
        }

        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                unsafe {
                    (vlc.fn_audio_set_volume)(active.player, self.volume as i32);
                }
                return Ok(());
            }
        }

        #[cfg(windows)]
        {
            let mci_vol = (self.volume as f64 * 10.0) as u32; // 0..1000
            let cmd = format!("setaudio mp_audio volume to {}", mci_vol);
            let _ = Self::send_mci(&cmd);
        }
        Ok(())
    }

    /// Selects how LibVLC applies ReplayGain metadata to subsequently created
    /// audio media. `Off`, `Track`, and `Album` are the only accepted modes.
    pub fn set_replay_gain_mode(&mut self, mode: &str) -> Result<(), String> {
        let mode = match mode {
            "Track" => "Track",
            "Album" => "Album",
            _ => "Off",
        }
        .to_string();
        if self.replay_gain_mode == mode
            && self
                .vlc
                .as_ref()
                .map_or(true, |vlc| vlc.replay_gain_mode == mode)
        {
            return Ok(());
        }

        self.cancel_crossfade_core();
        let current_path = self.current_path.clone();
        let position = self.position_ms();
        let was_playing = self.is_playing();
        if self.vlc.is_some()
            && self
                .vlc
                .as_ref()
                .is_some_and(|vlc| vlc.replay_gain_mode != mode)
        {
            let replacement = Self::try_init_vlc(&mode)
                .ok_or_else(|| "LibVLC could not apply the ReplayGain mode.".to_string())?;
            if replacement.replay_gain_mode != mode {
                return Err("LibVLC did not accept the requested ReplayGain mode.".into());
            }
            self.vlc = Some(replacement);
        }
        self.replay_gain_mode = mode;

        if let Some(path) = current_path {
            if self.vlc.is_some() {
                self.play_track(&path)?;
                if position > 0 {
                    self.seek(position)?;
                }
                if !was_playing {
                    self.pause()?;
                }
            }
        }
        Ok(())
    }

    /// Returns the normalized perceived loudness power curve (0.0 to 1.0)
    /// for the current volume, matching C# `Math.Pow(volume / 100.0, 2.0)`.
    pub fn perceived_volume(&self) -> f64 {
        super::volume::quadratic_volume_curve(self.volume as f64)
    }

    /// Sets volume via perceived loudness mapping (0..=100) using the quadratic curve
    /// so that low volumes do not drop off precipitously.
    pub fn set_perceived_volume(&mut self, volume: u32) -> Result<(), String> {
        let linear = super::volume::perceived_to_linear_volume(volume);
        self.set_volume(linear)
    }

    /// Playback rate (0.5x to 2.0x) matching LibVLC rate control and C# SetVideoPlaybackRate.
    pub fn set_rate(&mut self, rate: f32) -> Result<(), String> {
        let clamped = rate.clamp(0.5, 2.0);
        self.playback_rate = clamped;

        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                unsafe {
                    if (vlc.fn_player_set_rate)(active.player, clamped) != 0 {
                        return Err("LibVLC could not set playback rate".into());
                    }
                }
            }
            if let Some(ref spare) = vlc.spare {
                unsafe {
                    let _ = (vlc.fn_player_set_rate)(spare.player, clamped);
                }
            }
            return Ok(());
        }

        #[cfg(windows)]
        {
            let mci_speed = (clamped * 1000.0) as u32; // 1000 = normal
            let cmd = format!("set mp_audio speed {}", mci_speed);
            let _ = Self::send_mci(&cmd);
        }
        Ok(())
    }

    /// Returns the current playback rate (1.0 = normal).
    pub fn rate(&self) -> f32 {
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                let r = unsafe { (vlc.fn_player_get_rate)(active.player) };
                if r > 0.0 {
                    return r;
                }
            }
        }
        self.playback_rate
    }

    pub fn set_video_surface_handle(&mut self, hwnd: isize) {
        self.video_hwnd = hwnd;
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                if let Some(set_hwnd) = vlc.fn_media_player_set_hwnd {
                    let target = if self.video_track { hwnd } else { 0 };
                    unsafe {
                        (set_hwnd)(active.player, target as *mut c_void);
                    }
                }
            }
        }
    }

    pub fn video_rate(&self) -> f32 {
        self.video_playback_rate
    }

    pub fn set_video_rate(&mut self, rate: f32) -> Result<(), String> {
        let clamped = rate.clamp(0.5, 2.0);
        self.video_playback_rate = clamped;
        if !self.video_track {
            return Ok(());
        }
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                unsafe {
                    if (vlc.fn_player_set_rate)(active.player, clamped) != 0 {
                        return Err("LibVLC could not set video playback rate".into());
                    }
                }
            }
        }
        Ok(())
    }

    pub fn video_subtitle_id(&self) -> i32 {
        if !self.video_track {
            return -1;
        }
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                if let Some(get_spu) = vlc.fn_video_get_spu {
                    return unsafe { (get_spu)(active.player) };
                }
            }
        }
        -1
    }

    pub fn video_subtitles(&self) -> Vec<VideoSubtitleTrack> {
        if !self.video_track {
            return Vec::new();
        }
        let Some(ref vlc) = self.vlc else {
            return Vec::new();
        };
        let Some(ref active) = vlc.active else {
            return Vec::new();
        };
        let Some(get_desc) = vlc.fn_video_get_spu_description else {
            return Vec::new();
        };
        let mut tracks = Vec::new();
        unsafe {
            let head = (get_desc)(active.player);
            let mut cursor = head;
            while !cursor.is_null() {
                let entry = &*cursor;
                if entry.id != -1 {
                    let name = if entry.name.is_null() {
                        format!("Track {}", entry.id)
                    } else {
                        CStr::from_ptr(entry.name)
                            .to_string_lossy()
                            .trim()
                            .to_string()
                    };
                    tracks.push(VideoSubtitleTrack {
                        id: entry.id,
                        name: if name.is_empty() {
                            format!("Track {}", entry.id)
                        } else {
                            name
                        },
                    });
                }
                cursor = entry.next;
            }
            if !head.is_null() {
                if let Some(release) = vlc.fn_track_description_list_release {
                    (release)(head);
                }
            }
        }
        tracks
    }

    pub fn set_video_subtitle(&mut self, track_id: i32) -> bool {
        if !self.video_track {
            return false;
        }
        let Some(ref vlc) = self.vlc else {
            return false;
        };
        let Some(ref active) = vlc.active else {
            return false;
        };
        let Some(set_spu) = vlc.fn_video_set_spu else {
            return false;
        };
        unsafe { (set_spu)(active.player, track_id) == 0 }
    }

    pub fn take_video_snapshot(&self, output_path: &Path) -> bool {
        if !self.video_track {
            return false;
        }
        let Some(ref vlc) = self.vlc else {
            return false;
        };
        let Some(ref active) = vlc.active else {
            return false;
        };
        let Some(snap) = vlc.fn_video_take_snapshot else {
            return false;
        };
        if let Some(parent) = output_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let Ok(c_path) = CString::new(output_path.to_string_lossy().as_bytes()) else {
            return false;
        };
        unsafe { (snap)(active.player, 0, c_path.as_ptr(), 0, 0) == 0 }
    }

    pub fn position_ms(&self) -> u64 {
        self.poll_state();
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                let pos = unsafe { (vlc.fn_player_get_time)(active.player) };
                if pos >= 0 {
                    let pos = pos as u64;
                    return self.cue_range.map_or(pos, |(start, end)| {
                        end.map_or(pos, |end| pos.min(end)).saturating_sub(start)
                    });
                }
            }
        }

        #[cfg(windows)]
        {
            if let Ok(pos_str) = Self::send_mci("status mp_audio position") {
                if let Ok(pos) = pos_str.trim().parse::<u64>() {
                    return pos;
                }
            }
        }
        0
    }

    pub fn duration_ms(&self) -> u64 {
        if let Some((start, Some(end))) = self.cue_range {
            return end.saturating_sub(start);
        }
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                let len = unsafe { (vlc.fn_player_get_length)(active.player) };
                if len > 0 {
                    return (len as u64)
                        .saturating_sub(self.cue_range.map_or(0, |(start, _)| start));
                }
            }
        }
        self.duration_ms
    }

    pub fn is_playing(&self) -> bool {
        self.poll_state();
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                let playing = unsafe { (vlc.fn_player_is_playing)(active.player) };
                return playing != 0;
            }
        }
        self.status == PlaybackStatus::Playing
            && !self.fallback_flags.end_reached.load(Ordering::SeqCst)
    }

    pub fn vlc_is_available(&self) -> bool {
        self.vlc.is_some()
    }

    /// Mirrors `_mediaGeneration`.
    pub fn media_generation(&self) -> u64 {
        self.media_generation
    }

    /// Whether the last completed crossfade belongs to the current media.
    pub fn has_committed_crossfade(&self) -> bool {
        self.crossfade_committed_generation == self.media_generation as i64
    }

    pub fn crossfade_active(&self) -> bool {
        self.crossfade_active
    }

    pub fn equalizer_preamp(&self) -> f32 {
        self.equalizer_preamp
    }

    /// Consumes the queued EndReached flag of the active player when it
    /// belongs to the current media generation (suppresses stale ends while
    /// a crossfade is advancing `media_generation`).
    pub fn take_end_reached(&self) -> bool {
        self.poll_state();
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                if active.flags.generation.load(Ordering::SeqCst) != self.media_generation {
                    return false;
                }
                return active.flags.take_end_reached();
            }
        }
        if self.fallback_flags.generation.load(Ordering::SeqCst) != self.media_generation {
            return false;
        }
        self.fallback_flags.take_end_reached()
    }

    /// Consumes the queued EncounteredError flag of the active player when it
    /// belongs to the current media generation.
    pub fn take_encountered_error(&self) -> bool {
        self.poll_state();
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                if active.flags.generation.load(Ordering::SeqCst) != self.media_generation {
                    return false;
                }
                return active.flags.take_encountered_error();
            }
        }
        if self.fallback_flags.generation.load(Ordering::SeqCst) != self.media_generation {
            return false;
        }
        self.fallback_flags.take_encountered_error()
    }

    /// Consumes the queued Playing flag of the active player.
    pub fn take_started(&self) -> bool {
        self.poll_state();
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                return active.flags.take_started();
            }
        }
        self.fallback_flags.take_started()
    }

    pub fn event_generation(&self) -> u64 {
        if let Some(ref vlc) = self.vlc {
            if let Some(ref active) = vlc.active {
                return active.flags.generation.load(Ordering::SeqCst);
            }
        }
        self.fallback_flags.generation.load(Ordering::SeqCst)
    }

    /// Resolves a libvlc event type to its canonical name, when the optional
    /// `libvlc_event_type_name` symbol is available.
    pub fn event_type_name(&self, event_type: i32) -> Option<String> {
        let vlc = self.vlc.as_ref()?;
        let describe = unsafe {
            let describe = (*vlc.fn_event_type_name.as_ref()?)(event_type);
            if describe.is_null() {
                return None;
            }
            CStr::from_ptr(describe).to_string_lossy().into_owned()
        };
        Some(describe)
    }

    /// MCI end detection for the fallback backend: while playing, if the
    /// position has stopped advancing at (or past) the cached duration, the
    /// end flag is queued so the owner thread sees a synthetic end event.
    fn poll_state(&self) {
        if self.vlc.is_some() || self.status != PlaybackStatus::Playing {
            return;
        }
        #[cfg(windows)]
        {
            let pos = match Self::send_mci("status mp_audio position") {
                Ok(text) => text.trim().parse::<u64>().unwrap_or(0),
                Err(_) => return,
            };
            let last = self.mci_last_position.load(Ordering::SeqCst);
            if pos > last {
                self.mci_last_position.store(pos, Ordering::SeqCst);
            }
            let duration = self.duration_ms;
            if duration > 0 && pos >= duration && pos == last {
                self.fallback_flags
                    .end_reached
                    .store(true, Ordering::SeqCst);
            }
        }
    }

    // ------------------------------------------------------------------
    // Equalizer
    // ------------------------------------------------------------------

    /// Port of `PlaybackService.EqualizerPresets`: the built-in VLC preset
    /// labels in order. Empty when LibVLC is unavailable.
    #[cfg(windows)]
    fn get_short_path(path: &str) -> Option<String> {
        use std::ffi::{OsStr, OsString};
        use std::os::windows::ffi::{OsStrExt, OsStringExt};

        #[link(name = "kernel32")]
        extern "system" {
            fn GetShortPathNameW(
                lpszLongPath: *const u16,
                lpszShortPath: *mut u16,
                cchBuffer: u32,
            ) -> u32;
        }

        let mut wide: Vec<u16> = OsStr::new(path).encode_wide().collect();
        wide.push(0);

        let mut buf = vec![0u16; 1024];
        let len = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
        if len > 0 && (len as usize) < buf.len() {
            buf.truncate(len as usize);
            Some(OsString::from_wide(&buf).to_string_lossy().to_string())
        } else {
            None
        }
    }

    #[cfg(windows)]
    fn send_mci(command: &str) -> Result<String, String> {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "winmm")]
        extern "system" {
            fn mciSendStringW(
                lpstr_command: *const u16,
                lpstr_return_string: *mut u16,
                u_return_length: u32,
                hwnd_callback: usize,
            ) -> u32;
        }

        let mut wide: Vec<u16> = OsStr::new(command).encode_wide().collect();
        wide.push(0);

        let mut return_buf = [0u16; 256];
        let err = unsafe {
            mciSendStringW(
                wide.as_ptr(),
                return_buf.as_mut_ptr(),
                return_buf.len() as u32,
                0,
            )
        };

        if err != 0 {
            return Err(format!("MCI error code: {}", err));
        }

        let len = return_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(return_buf.len());
        let res = String::from_utf16_lossy(&return_buf[..len]);
        Ok(res)
    }
}
