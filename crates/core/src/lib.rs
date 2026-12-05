pub mod audio;
pub mod cue;
pub mod db;
pub mod duplicates;
pub mod lock;
pub mod log;
pub mod lyrics;
pub mod metadata;
pub mod models;
pub mod playlists;
pub mod scanner;
pub mod settings;

pub use audio::{
    canonical_preset_by_name, canonical_preset_names, quadratic_volume_curve, AudioEngine,
    EqualizerState, PlaybackStatus, QueueCoordinator, RepeatMode, CANONICAL_PRESETS,
    EQUALIZER_BANDS, EQUALIZER_BAND_FREQUENCIES_HZ, EQUALIZER_BAND_LABELS, EQUALIZER_PREAMP_MAX,
    EQUALIZER_PREAMP_MIN, NEUTRAL_EQUALIZER_PREAMP,
};
pub use db::tracks::TrackQuery;
pub use db::LibraryStore;
pub use duplicates::{DuplicateDetector, ExactDuplicateGroup, ExactDuplicateGroupPage};
pub use log::LocalAppLog;
pub use lyrics::{format_lrc, has_sidecar, parse_lrc, plain_text, read_sidecar, write_sidecar};
pub use metadata::{
    artwork_cache_dir, backup_directory_stats, clean_stale_temp_files, clear_backup_directory,
    contrast_ratio, custom_field_format, extract_adaptive_theme, extract_palette,
    extract_palette_from_color, extract_palette_v2, hash_artwork, inspect_file, prune_backup_directory_to_bytes, read_tags,
    read_tags_in_cache, relative_luminance, resolve_cached_artwork, save_artwork_to_cache,
    tag_backups_dir, AdaptiveTheme, ArtworkOperationGuard, ArtworkPalette, Cluster, ExtractedTags,
    HybridMetadataEngine, LoftyAdapter, MetadataAdapter, Rgb, RgbColor, TagEditor, ThemeConfig,
    TrackDetails, ADDITIONAL_STANDARD_FIELDS,
};

/// Strips Windows verbatim path prefixes (`\\?\` and `\\?\UNC\`) and trims
/// trailing directory separators while preserving bare drive roots (e.g. `C:\`).
pub fn normalize_windows_path_str(raw: &str) -> String {
    let mut text = raw.trim();
    if let Some(rest) = text.strip_prefix("\\\\?\\UNC\\") {
        let trimmed = rest.trim_end_matches(['/', '\\']);
        return format!("\\\\{}", trimmed);
    }
    if let Some(rest) = text.strip_prefix("\\\\?\\") {
        text = rest;
    }
    let trimmed = text.trim_end_matches(['/', '\\']);
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        format!("{}\\", trimmed)
    } else {
        trimmed.to_string()
    }
}

/// PathBuf wrapper around `normalize_windows_path_str`.
pub fn normalize_windows_path(path: impl AsRef<std::path::Path>) -> std::path::PathBuf {
    std::path::PathBuf::from(normalize_windows_path_str(&path.as_ref().to_string_lossy()))
}
pub use models::{
    opaque_id_for, track_id_for_path, LibraryGroup, LibraryStats, LyricsDocument, LyricsLine,
    PlaybackSession, Playlist, PlaylistEntry, PlaylistSummary, ScanProgress, TagBackup, TagEdit,
    Track, TrackSort,
};
pub use playlists::{export_m3u8, import_m3u8};
pub use scanner::{
    is_default_excluded_directory, is_default_ignored_directory, is_excluded_directory,
    is_supported_audio, is_under_default_excluded_directory, scan_folder,
    AvailabilityReconciliation, DebouncedWatcherState, IndexResult, LibraryFileWatcher,
    LibraryIndexer, LibraryScanCoordinator, LibraryScanSession, LibraryWatchBatch,
    ScanExcludedPathKind, ScanStatus, ScannerControl, TrackAvailabilityService, AUDIO_EXTENSIONS,
};
pub use settings::PlayerSettings;
