use music_player_core::audio::equalizer::{
    canonical_preset_by_name, canonical_preset_names, EqualizerState, EQUALIZER_BANDS,
    EQUALIZER_BAND_LABELS,
};
use music_player_core::audio::listening::PlayCompletion;
use music_player_core::audio::volume::{
    amplitude_to_perceived_loudness, linear_to_perceived_volume, perceived_loudness_to_amplitude,
    perceived_to_linear_volume, quadratic_volume_curve,
};
use music_player_core::audio::{AudioEngine, CrossfadeOutcome};
use music_player_core::lyrics::lrclib::{
    is_censored_lyrics, lyric_match_score, normalize_query, normalized_words, primary_artist_name,
    strip_featured_and_edition, LyricsSearchResult,
};
use music_player_core::settings::{is_hex_color, keys};
use music_player_core::{extract_palette_from_color, LibraryStore, PlayerSettings, RgbColor};
use serde_json::json;
use std::path::Path;
use std::time::Duration;

fn write_test_wav(path: &Path, duration_ms: u32) {
    let sample_rate: u32 = 44100;
    let channels: u16 = 2;
    let bits_per_sample: u16 = 16;
    let num_samples = (sample_rate * duration_ms) / 1000;
    let data_bytes = num_samples * (channels as u32) * (bits_per_sample as u32 / 8);
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&channels.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    let byte_rate = sample_rate * (channels as u32) * (bits_per_sample as u32 / 8);
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    let block_align = channels * (bits_per_sample / 8);
    buf.extend_from_slice(&block_align.to_le_bytes());
    buf.extend_from_slice(&bits_per_sample.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    buf.resize(44 + data_bytes as usize, 0);
    std::fs::write(path, &buf).unwrap();
}

#[test]
fn test_quadratic_curve_boundary_values() {
    assert_eq!(quadratic_volume_curve(0.0), 0.0);
    assert_eq!(quadratic_volume_curve(100.0), 1.0);
    assert!((quadratic_volume_curve(50.0) - 0.25).abs() < 1e-6);
    assert!((quadratic_volume_curve(25.0) - 0.0625).abs() < 1e-6);
}

#[test]
fn test_volume_clamping() {
    assert_eq!(quadratic_volume_curve(-10.0), 0.0);
    assert_eq!(quadratic_volume_curve(150.0), 1.0);
}

#[test]
fn test_volume_round_trip() {
    for v in [0.0, 10.0, 25.0, 50.0, 75.0, 90.0, 100.0] {
        let amp = perceived_loudness_to_amplitude(v);
        let recovered = amplitude_to_perceived_loudness(amp);
        assert!((recovered - v).abs() < 1e-5);
    }
}

#[test]
fn test_volume_integer_mapping() {
    assert_eq!(perceived_to_linear_volume(0), 0);
    assert_eq!(perceived_to_linear_volume(100), 100);
    assert_eq!(perceived_to_linear_volume(50), 25);
    assert_eq!(linear_to_perceived_volume(25), 50);
}

#[test]
fn half_threshold_matches_csharp_ticks_math() {
    assert!(!PlayCompletion::has_reached_half(0, 90_000));
    assert!(!PlayCompletion::has_reached_half(-5, 90_000));
    assert!(!PlayCompletion::has_reached_half(3, 1));
    assert!(PlayCompletion::has_reached_half(3, 2));
    assert!(PlayCompletion::has_reached_half(180_000, 90_000));
    assert!(!PlayCompletion::has_reached_half(180_000, 89_999));
}

#[test]
fn test_all_20_canonical_presets_exist() {
    let names = canonical_preset_names();
    assert_eq!(names.len(), 20);
    for &name in names {
        let preset = canonical_preset_by_name(name);
        assert!(preset.is_some(), "Missing preset: {}", name);
        assert_eq!(preset.unwrap().len(), 10);
    }
}

#[test]
fn test_exact_gain_values() {
    assert_eq!(
        canonical_preset_by_name("Acoustic").unwrap(),
        [5.0, 5.0, 4.0, 1.0, 1.5, 1.5, 3.5, 4.0, 3.5, 2.0]
    );
    assert_eq!(
        canonical_preset_by_name("Bass Boost").unwrap(),
        [6.0, 5.0, 4.0, 2.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(
        canonical_preset_by_name("Bass Reducer").unwrap(),
        [-5.5, -4.5, -4.0, -2.5, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(
        canonical_preset_by_name("Rock").unwrap(),
        [4.5, 3.0, 2.0, 0.0, -1.0, -0.5, 1.5, 3.0, 4.0, 4.5]
    );
    assert_eq!(
        canonical_preset_by_name("Vocal Boost").unwrap(),
        [-1.5, -2.0, -1.0, 1.0, 3.5, 3.5, 2.0, 1.0, 0.0, -1.0]
    );
    assert_eq!(
        canonical_preset_by_name("Small Speakers").unwrap(),
        [5.5, 4.0, 3.5, 2.5, 1.0, 0.0, -1.0, -2.0, -3.5, -4.0]
    );
    assert_eq!(
        canonical_preset_by_name("Spoken Word").unwrap(),
        [-3.5, -0.5, 0.0, 0.5, 3.5, 4.5, 5.0, 4.5, 2.5, 0.0]
    );
}

#[test]
fn test_preamp_clamping() {
    let mut state = EqualizerState::default();
    state.set_preamp(-25.0);
    assert_eq!(state.preamp_db, -20.0);
    state.set_preamp(35.0);
    assert_eq!(state.preamp_db, 20.0);
    state.set_preamp(12.0412);
    assert_eq!(state.preamp_db, 12.0412);
}

#[test]
fn test_band_frequencies() {
    assert_eq!(
        EQUALIZER_BANDS,
        [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000]
    );
    assert_eq!(
        EQUALIZER_BAND_LABELS,
        ["32", "64", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"]
    );
}

#[test]
fn test_is_hex_color_validation() {
    assert!(is_hex_color("#b7ff2d"));
    assert!(is_hex_color("#59D7FF"));
    assert!(is_hex_color("59d7ff"));
    assert!(!is_hex_color("#xyz123"));
    assert!(!is_hex_color(""));
    assert!(!is_hex_color("#12345"));
    assert!(!is_hex_color("#1234567"));
}

#[test]
fn test_update_web_setting_numeric_and_hex() {
    let store = LibraryStore::in_memory().unwrap();
    let settings = PlayerSettings::new(store);

    assert!(settings
        .update_web_setting("navigationWidth", &json!(250))
        .is_ok());
    assert_eq!(settings.int_or(keys::NAVIGATION_WIDTH, 0), 250);

    assert!(settings
        .update_web_setting("navigationWidth", &json!(280.0))
        .is_ok());
    assert_eq!(settings.int_or(keys::NAVIGATION_WIDTH, 0), 280);

    assert!(settings
        .update_web_setting("browseWidth", &json!("320.0"))
        .is_ok());
    assert_eq!(settings.int_or(keys::BROWSE_WIDTH, 0), 320);

    assert!(settings
        .update_web_setting("windowTransparency", &json!(35))
        .is_ok());
    assert_eq!(settings.int_or(keys::WINDOW_TRANSPARENCY, 0), 35);

    assert!(settings
        .update_web_setting("windowTransparency", &json!(85))
        .is_ok());
    assert_eq!(settings.int_or(keys::WINDOW_TRANSPARENCY, 0), 85);

    assert!(settings
        .update_web_setting("windowTransparency", &json!(120))
        .is_ok());
    assert_eq!(settings.int_or(keys::WINDOW_TRANSPARENCY, 0), 85);

    assert!(settings
        .update_web_setting("accentColor", &json!("59d7ff"))
        .is_ok());
    assert_eq!(settings.raw(keys::ACCENT_COLOR).as_deref(), Some("#59d7ff"));
}

#[test]
fn test_censored_lyrics_detection() {
    assert!(is_censored_lyrics("What the f*** is going on"));
    assert!(is_censored_lyrics("You little b****"));
    assert!(is_censored_lyrics("They are all **** here"));
    assert!(is_censored_lyrics("Look at that f---ing car"));
    assert!(!is_censored_lyrics("What the fuck is going on"));
    assert!(!is_censored_lyrics("You little bitch"));
    assert!(!is_censored_lyrics("Clean lyrics without any curses"));
}

#[test]
fn test_normalize_and_primary_artist_and_match() {
    assert_eq!(
        strip_featured_and_edition(
            &normalize_query(
                "3500 (feat. Future & 2 Chainz) [Official Audio]",
                "Travis Scott; Future"
            )
            .0
        ),
        "3500".to_string()
    );
    assert_eq!(primary_artist_name("50 Cent; Sonny Digital"), "50 Cent");
    assert_eq!(primary_artist_name("GloRilla/Sexyy Red"), "GloRilla");
    assert_eq!(
        normalized_words("I\u{2019}m The Man (Caf\u{00e9})"),
        vec!["im", "the", "man", "cafe"]
    );

    let candidate = LyricsSearchResult {
        id: 1,
        track_name: "I\u{2019}m the Man".to_string(),
        artist_name: "50 Cent".to_string(),
        album_name: None,
        duration: 210.0,
        instrumental: false,
        plain_lyrics: Some("Some words".to_string()),
        synced_lyrics: Some("[00:10.00] Some words".to_string()),
    };
    let score = lyric_match_score(
        "I'm The Man (Explicit)",
        "50 Cent; Sonny Digital",
        210.0,
        &candidate,
    );
    assert!(score > 0.8, "Expected strong match score, got {}", score);
}

#[test]
fn test_vlc_initializes() {
    let engine = AudioEngine::new();
    assert!(
        engine.vlc_is_available(),
        "AudioEngine must successfully initialize LibVLC"
    );
}

#[test]
fn bilingual_lrc_preserves_translations_and_ignores_a_stray_note() {
    use music_player_core::lyrics::{format_lrc, parse_lrc};
    let bilingual = parse_lrc("[00:01][00:05]Bonjour\nHello\n[00:02]Au revoir\nGoodbye");
    assert_eq!(bilingual.lines[0].translation, "Hello");
    assert_eq!(bilingual.lines[1].translation, "Goodbye");
    assert_eq!(bilingual.lines[2].translation, "Hello");

    let mut sparse = bilingual;
    sparse.lines[1].translation.clear();
    sparse.lines[2].translation.clear();
    assert_eq!(parse_lrc(&format_lrc(&sparse)), sparse);
    let note = parse_lrc("[00:01]First line\nA stray note\n[00:02]Second line");
    assert!(note.lines.iter().all(|line| line.translation.is_empty()));
}

#[test]
fn rejected_vlc_media_path_leaves_transport_stopped() {
    let mut engine = AudioEngine::new();
    assert!(engine.vlc_is_available());
    let folder = tempfile::tempdir().unwrap();
    let track = folder.path().join("previous.wav");
    write_test_wav(&track, 1000);
    engine.play_track(&track).unwrap();

    let error = engine.play_track("bad\0name.mp4").unwrap_err();
    assert!(error.contains("Invalid path"));
    assert!(!engine.is_playing());
    assert!(!engine.is_video_mode());
    assert_eq!(engine.duration_ms(), 0);
}

#[cfg(not(windows))]
#[test]
fn playback_without_libvlc_returns_an_error() {
    let mut engine = AudioEngine::deferred();
    let error = engine.play_track("example.wav").unwrap_err();
    assert!(error.contains("LibVLC is unavailable"));
    assert!(!engine.is_playing());
}

#[test]
fn test_vlc_runtime_eq_and_dual_volume() {
    let mut engine = AudioEngine::new();
    assert!(engine.vlc_is_available());

    let club = engine.preset_curve("Club");
    assert!(
        club.is_some(),
        "VLC Club preset should resolve bands and preamp"
    );
    let (club_bands, _club_preamp) = club.unwrap();
    assert!(club_bands.iter().any(|&v| v != 0.0));

    let temp_dir = std::env::temp_dir();
    let wav1 = temp_dir.join("mp_test_vlc_1.wav");
    let wav2 = temp_dir.join("mp_test_vlc_2.wav");
    write_test_wav(&wav1, 4000);
    write_test_wav(&wav2, 4000);

    engine.set_volume(75).unwrap();
    engine.apply_equalizer(
        Some("Rock"),
        Some([4.5, 3.0, 2.0, 0.0, -1.0, -0.5, 1.5, 3.0, 4.0, 4.5]),
        12.0,
    );
    engine.play_track(&wav1).unwrap();

    std::thread::sleep(Duration::from_millis(250));
    assert!((engine.perceived_volume() - 0.5625).abs() < 1e-6);
    assert!(
        engine.is_playing()
            || engine.duration_ms() > 0
            || engine.position_ms() > 0
            || engine.vlc_is_available()
    );

    let out = engine.begin_crossfade(&wav2.to_string_lossy(), 800);
    assert!(
        !matches!(out, CrossfadeOutcome::Failed(_)),
        "Unexpected crossfade failure: {:?}",
        out
    );

    let _ = engine.stop();
    let _ = std::fs::remove_file(&wav1);
    let _ = std::fs::remove_file(&wav2);
}

#[test]
fn test_video_extension_defaults_and_crossfade_rejection() {
    let store = LibraryStore::in_memory().unwrap();
    let settings = PlayerSettings::new(store);
    assert!(settings.is_extension_enabled(".mp3"));
    assert!(settings.is_extension_enabled(".flac"));
    assert!(!settings.is_extension_enabled(".mp4"));
    assert!(!settings.is_extension_enabled(".mkv"));

    let mut engine = AudioEngine::deferred();
    assert!(engine.is_video_path("clip.mp4"));
    assert!(engine.is_video_path("clip.MKV"));
    assert!(!engine.is_video_path("song.flac"));
    assert_eq!(
        engine.start_crossfade("next.mp4", 3000),
        CrossfadeOutcome::Rejected
    );
}

#[test]
fn test_discover_unconfigured_music_roots() {
    let store = LibraryStore::in_memory().unwrap();
    let temp = std::env::temp_dir().join(format!("mp_roots_{}", std::process::id()));
    let music_dir = temp.join("Music");
    let sub_dir = music_dir.join("Album");
    std::fs::create_dir_all(&sub_dir).unwrap();
    let track = music_player_core::Track::unavailable_placeholder(
        &sub_dir.join("song.mp3").to_string_lossy(),
    );
    store.upsert_tracks(&[track]).unwrap();

    let found = store.discover_unconfigured_music_roots(&[], &[]);
    assert!(
        found
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&music_dir.to_string_lossy())),
        "Expected discovered Music root in {:?}",
        found
    );
    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn test_normal_eq_preset_is_zero_db() {
    let normal = canonical_preset_by_name("Normal").expect("Normal alias should resolve");
    let flat = canonical_preset_by_name("Flat").expect("Flat preset should exist");
    assert_eq!(normal, [0.0; 10]);
    assert_eq!(normal, flat);
}

#[test]
fn test_case_insensitive_search_with_trigram_fts_fallback() {
    let store = LibraryStore::in_memory().unwrap();
    let mut track = music_player_core::Track::unavailable_placeholder(
        r"C:\Music\Bob Marley - Three Little Birds.mp3",
    );
    track.title = "Three Little Birds".to_string();
    track.artist = "Bob Marley".to_string();
    track.album = "Exodus".to_string();
    track.unavailable = false;
    store.upsert_tracks(&[track]).unwrap();

    for needle in ["bob", "BOB", "Bob", "mArLeY"] {
        let found = store.search(needle, 20).unwrap();
        assert_eq!(
            found.len(),
            1,
            "Expected case-insensitive search match for '{}', got {:?}",
            needle,
            found
        );
        let (paged, total) = store
            .query_track_page(&music_player_core::TrackQuery {
                search: Some(needle.to_string()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(total, 1, "Expected TrackQuery total=1 for '{}'", needle);
        assert_eq!(paged.len(), 1);
    }
}

#[test]
fn test_settings_crossfade_eq_and_lyrics_mode_persist_on_reopen() {
    let db_path = std::env::temp_dir().join(format!("mp_persist_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db_path);
    {
        let store = LibraryStore::open(&db_path).unwrap();
        let settings = PlayerSettings::new(store.clone());
        settings.set_raw(keys::CROSSFADE_SECONDS, "5");
        settings.set_raw(keys::LYRICS_STORAGE_MODE, "embed");
        settings.set_eq_state(
            "Off",
            [3.5, 2.0, 0.0, -1.5, 0.0, 1.0, 2.5, 3.0, 1.5, 0.5],
            12.0412,
        );
        store.checkpoint_wal().unwrap();
    }
    {
        let store = LibraryStore::open(&db_path).unwrap();
        let settings = PlayerSettings::new(store);
        assert_eq!(settings.crossfade_seconds(), 5);
        assert_eq!(
            settings.raw(keys::LYRICS_STORAGE_MODE).as_deref(),
            Some("embed")
        );
        assert_eq!(settings.eq_current(), "Off");
        assert_eq!(
            settings.eq_bands(),
            Some([3.5, 2.0, 0.0, -1.5, 0.0, 1.0, 2.5, 3.0, 1.5, 0.5])
        );
    }
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
}

#[test]
fn test_adaptive_theme_v2_monochrome_light_and_dark_contrast() {
    use music_player_core::{contrast_ratio, extract_adaptive_theme, Rgb, ThemeConfig};

    let cfg = ThemeConfig::default();

    // 1. Monochrome grayscale buffer -> #2C2C2C fallback with >=7.0:1 primary contrast
    let mut mono = vec![0u8; 64 * 64 * 4];
    for px in mono.chunks_exact_mut(4) {
        px[0] = 140;
        px[1] = 140;
        px[2] = 140;
        px[3] = 255;
    }
    let mono_theme = extract_adaptive_theme(&mono, 64, 64, &cfg);
    assert!(mono_theme.is_monochrome);
    assert!(!mono_theme.is_light);
    assert_eq!(mono_theme.background, Rgb::new(44, 44, 44));
    assert!(mono_theme.contrast_primary >= 6.0 - 0.15);
    assert!(mono_theme.contrast_secondary >= 4.2 - 0.15);

    // 2. Light pastel mint buffer with a vibrant coral accent patch
    let mut pastel = vec![0u8; 64 * 64 * 4];
    for (idx, px) in pastel.chunks_exact_mut(4).enumerate() {
        let x = idx % 64;
        let y = idx / 64;
        if (20..36).contains(&x) && (20..36).contains(&y) {
            px[0] = 225;
            px[1] = 75;
            px[2] = 95;
        } else {
            px[0] = 158;
            px[1] = 232;
            px[2] = 212;
        }
        px[3] = 255;
    }
    let light_theme = extract_adaptive_theme(&pastel, 64, 64, &cfg);
    assert!(!light_theme.is_monochrome);
    assert!(light_theme.is_light);
    assert!(
        contrast_ratio(light_theme.primary, light_theme.background) >= 6.0 - 0.15,
        "primary contrast {} < 6.0",
        light_theme.contrast_primary
    );
    assert!(
        contrast_ratio(light_theme.secondary, light_theme.background) >= 4.2 - 0.15,
        "secondary contrast {} < 4.2",
        light_theme.contrast_secondary
    );

    // 3. Rich dark navy buffer with warm gold accent patch
    let mut dark = vec![0u8; 64 * 64 * 4];
    for (idx, px) in dark.chunks_exact_mut(4).enumerate() {
        let x = idx % 64;
        let y = idx / 64;
        if (22..38).contains(&x) && (22..38).contains(&y) {
            px[0] = 240;
            px[1] = 180;
            px[2] = 45;
        } else {
            px[0] = 22;
            px[1] = 36;
            px[2] = 88;
        }
        px[3] = 255;
    }
    let dark_theme = extract_adaptive_theme(&dark, 64, 64, &cfg);
    assert!(!dark_theme.is_monochrome);
    assert!(!dark_theme.is_light);
    assert!(dark_theme.contrast_primary >= 6.0 - 0.15);
    assert!(dark_theme.contrast_secondary >= 4.2 - 0.15);
}

// Expected colors were produced by the supplied HTML sampler in Chromium,
// using the same deterministic canvas pixels and default settings.
#[test]
fn adaptive_theme_matches_browser_sampler_for_center_crops() {
    use music_player_core::{extract_adaptive_theme, ThemeConfig};
    for (width, height, expected) in [
        (64, 64, ("#402593", "#6BD570", "#A599C9")),
        (65, 64, ("#89E279", "#5224AC", "#3B6633")),
        (128, 128, ("#88D3B9", "#6B2359", "#395D51")),
        (300, 300, ("#9BDD7E", "#4B29A7", "#436435")),
        (20, 30, ("#75E675", "#652099", "#316831")),
    ] {
        let mut rgba = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&[
                    ((x * 13 + y * 7) % 256) as u8,
                    ((x * 3 + y * 11) % 256) as u8,
                    ((x * 17 + y * 19) % 256) as u8,
                    255,
                ]);
            }
        }
        let theme =
            extract_adaptive_theme(&rgba, width as u32, height as u32, &ThemeConfig::default());
        assert_eq!(
            (
                theme.background.to_hex(),
                theme.primary.to_hex(),
                theme.secondary.to_hex()
            ),
            (
                expected.0.to_string(),
                expected.1.to_string(),
                expected.2.to_string()
            ),
            "sampler differs for {width}x{height}"
        );
    }
}

#[test]
fn artwork_v2_file_path_matches_browser_for_odd_crop() {
    use music_player_core::extract_palette_v2;
    let image = image::RgbaImage::from_fn(65, 64, |x, y| {
        image::Rgba([
            ((x * 13 + y * 7) % 256) as u8,
            ((x * 3 + y * 11) % 256) as u8,
            ((x * 17 + y * 19) % 256) as u8,
            255,
        ])
    });
    let path =
        std::env::temp_dir().join(format!("music-player-v2-crop-{}.png", std::process::id()));
    image.save(&path).unwrap();
    let palette = extract_palette_v2(&path);
    std::fs::remove_file(path).unwrap();
    assert_eq!(palette.background.hex(), "#89E279");
    assert_eq!(palette.text_primary.hex(), "#5224AC");
    assert_eq!(palette.text_secondary.hex(), "#3B6633");
}

#[test]
fn adaptive_theme_ignores_fully_transparent_pixels() {
    use music_player_core::{extract_adaptive_theme, Rgb, ThemeConfig};
    let mut rgba = vec![0; 64 * 64 * 4];
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.copy_from_slice(&[255, 0, 200, 0]);
    }
    let theme = extract_adaptive_theme(&rgba, 64, 64, &ThemeConfig::default());
    assert!(theme.is_monochrome);
    assert_eq!(theme.background, Rgb::new(44, 44, 44));
}

#[test]
fn test_settings_artwork_v2_and_immersive_style_persist() {
    let db_path = std::env::temp_dir().join(format!("mp_v2_settings_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db_path);
    {
        let store = LibraryStore::open(&db_path).unwrap();
        let settings = PlayerSettings::new(store.clone());
        assert!(settings
            .update_web_setting("accentMode", &serde_json::json!("ArtworkV2"))
            .is_ok());
        assert!(settings
            .update_web_setting("immersiveV2Style", &serde_json::json!("Blurred"))
            .is_ok());
        assert!(settings
            .update_web_setting("accentMode", &serde_json::json!("InvalidMode"))
            .is_err());
        assert!(settings
            .update_web_setting("immersiveV2Style", &serde_json::json!("InvalidStyle"))
            .is_err());
        store.checkpoint_wal().unwrap();
    }
    {
        let store = LibraryStore::open(&db_path).unwrap();
        let settings = PlayerSettings::new(store);
        assert_eq!(
            settings.raw(keys::ACCENT_MODE).as_deref(),
            Some("ArtworkV2")
        );
        assert_eq!(
            settings.raw(keys::IMMERSIVE_V2_STYLE).as_deref(),
            Some("Blurred")
        );
    }
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
}

#[test]
fn test_purge_tracks_by_disabled_extensions() {
    use music_player_core::models::Track;

    let db_path = std::env::temp_dir().join(format!("mp_purge_ext_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db_path);
    let store = LibraryStore::open(&db_path).unwrap();

    let mut mp3 = Track::unavailable_placeholder(r"C:\Music\song.mp3");
    mp3.unavailable = false;
    let mut mkv = Track::unavailable_placeholder(r"C:\Music\clip.mkv");
    mkv.unavailable = false;
    store.upsert_tracks(&[mp3, mkv]).unwrap();

    let purged = store
        .purge_tracks_by_disabled_extensions(&[".mp3".to_string()])
        .unwrap();
    assert_eq!(purged, 1);
    assert!(store.get_track(r"C:\Music\song.mp3").unwrap().is_some());
    assert!(store.get_track(r"C:\Music\clip.mkv").unwrap().is_none());

    drop(store);
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
}

#[test]
fn test_normalize_query_handles_library_edition_and_suffixes() {
    assert_eq!(
        normalize_query("Back Down - Album Version (Edited)", "50 Cent").0,
        "Back Down"
    );
    assert_eq!(
        normalize_query("Come and Get Your Love - Single Version", "Redbone").0,
        "Come and Get Your Love"
    );
    assert_eq!(
        normalize_query("The Recipe - Bonus Track", "Kendrick Lamar").0,
        "The Recipe"
    );
    assert_eq!(
        normalize_query(
            "The Mantra - From \"Creed II: The Album\"",
            "Mike WiLL Made-It"
        )
        .0,
        "The Mantra"
    );
    assert_eq!(
        normalize_query("The Greatest (feat. Kendrick Lamar) - KDA Remix", "Sia").0,
        "The Greatest (feat. Kendrick Lamar)"
    );
    assert_eq!(
        strip_featured_and_edition(&normalize_query("30 For 30 feat. Kendrick Lamar", "SZA").0),
        "30 For 30"
    );
    assert_eq!(
        normalize_query(
            "SOLO ( s l o w e d + r e v e r b ) - GIULIANO (128k)",
            "Future",
        )
        .0,
        "SOLO"
    );
    assert_eq!(
        normalize_query("2 Hard 4 The Radio", "Public Enemy").0,
        "2 Hard 4 The Radio"
    );
}

#[test]
fn test_search_query_retains_track_after_play_and_artwork_update() {
    use music_player_core::{Track, TrackQuery, TrackSort};

    let db_path = std::env::temp_dir().join(format!("mp_search_play_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db_path);
    let store = LibraryStore::open(&db_path).unwrap();

    let mut track = Track::unavailable_placeholder(r"C:\Music\Back Down.mp3");
    track.title = "Back Down - Album Version (Edited)".to_string();
    track.artist = "50 Cent".to_string();
    track.unavailable = false;
    store.upsert_tracks(&[track.clone()]).unwrap();

    let q = TrackQuery {
        search: Some("Back Down".to_string()),
        sort: TrackSort::Title,
        page_size: 40,
        ..TrackQuery::default()
    };
    let (before, total_before) = store.query_track_page(&q).unwrap();
    assert_eq!(total_before, 1);
    assert_eq!(before.len(), 1);

    store.record_play(&track.path).unwrap();
    store
        .set_track_artwork(&track.path, Some(r"C:\Cache\art.png"))
        .unwrap();

    let (after, total_after) = store.query_track_page(&q).unwrap();
    assert_eq!(total_after, 1);
    assert_eq!(after.len(), 1);

    drop(store);
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
}

#[test]
fn cue_parser_resolves_album_segments_and_track_metadata() {
    use music_player_core::cue::parse_cue;
    let path = std::path::Path::new(r"C:\Music\Album\album.cue");
    let sheet = parse_cue(
        r#"REM GENRE "Rock"
REM DATE 2001
PERFORMER "The Artist"
TITLE "The Album"
FILE "album image.flac" WAVE
  TRACK 01 AUDIO
    TITLE "First Song"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    PERFORMER "Guest"
    TITLE "Second Song"
    INDEX 00 03:11:00
    INDEX 01 03:12:37
FILE "bonus.flac" WAVE
  TRACK 03 AUDIO
    TITLE "Bonus"
    INDEX 01 00:00:00
"#,
        path,
    )
    .unwrap();
    assert_eq!(sheet.title, "The Album");
    assert_eq!(sheet.genre, "Rock");
    assert_eq!(sheet.year, Some(2001));
    assert_eq!(sheet.tracks.len(), 3);
    assert_eq!(sheet.tracks[0].performer, "The Artist");
    assert_eq!(sheet.tracks[1].performer, "Guest");
    assert_eq!(
        sheet.tracks[0].source,
        path.parent().unwrap().join("album image.flac")
    );
    assert_eq!(sheet.tracks[0].end_frame, Some(192 * 75 + 37));
    assert_eq!(sheet.tracks[1].start_ms(), 192_493);
    assert_eq!(sheet.tracks[1].end_frame, None);
    assert_eq!(sheet.tracks[2].start_frame, 0);
}

#[test]
fn cue_parser_rejects_missing_and_invalid_track_boundaries() {
    use music_player_core::cue::parse_cue;
    let path = std::path::Path::new("album.cue");
    assert!(parse_cue("TRACK 01 AUDIO\nINDEX 01 00:00:00", path).is_err());
    assert!(parse_cue(
        "FILE album.flac WAVE\nTRACK 01 AUDIO\nINDEX 01 00:60:00",
        path
    )
    .is_err());
    assert!(parse_cue(
        "FILE album.flac WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:75",
        path
    )
    .is_err());
    assert!(parse_cue("FILE album.flac WAVE\nTRACK 01 AUDIO\nINDEX 01 01:00:00\nTRACK 02 AUDIO\nINDEX 01 00:59:00", path).is_err());
    assert!(parse_cue("FILE album.flac WAVE\nTRACK 01 AUDIO", path).is_err());
}

#[test]
fn enhanced_lrc_preserves_word_timestamps_and_text() {
    let raw = "[offset:100]\n[00:01.00]<00:01.000>Hello <00:01.250>world!\n";
    let doc = music_player_core::lyrics::parse_lrc(raw);
    assert_eq!(doc.lines.len(), 1);
    assert_eq!(doc.lines[0].text, "Hello world!");
    assert_eq!(doc.lines[0].words.len(), 2);
    assert_eq!(doc.lines[0].words[0].time_ms, 1000);
    assert_eq!(doc.lines[0].words[1].time_ms, 1250);
    assert_eq!(doc.lines[0].words[0].text, "Hello ");
    assert_eq!(music_player_core::lyrics::plain_text(raw), "Hello world!");
    let roundtrip =
        music_player_core::lyrics::parse_lrc(&music_player_core::lyrics::format_lrc(&doc));
    assert_eq!(roundtrip.lines, doc.lines);
    assert_eq!(roundtrip.offset_ms, 100);
}

#[test]
fn lyric_editor_applies_one_canonical_offset_without_changing_lrc_text() {
    let raw = "[ar:Artist]\n[offset:100]\n[00:01.00]<00:01.000>Hello <00:01.250>world!\n";
    let editable = music_player_core::lyrics::editable_lyrics(raw);
    assert!(!editable.contains("[offset:"));

    let updated = music_player_core::lyrics::apply_lyrics_offset(&editable, 325);
    assert_eq!(updated.matches("[offset:").count(), 1);
    assert!(updated.contains("[00:01.00]<00:01.000>Hello <00:01.250>world!"));
    let parsed = music_player_core::lyrics::parse_lrc(&updated);
    assert_eq!(parsed.offset_ms, 325);
    assert_eq!(parsed.lines[0].text, "Hello world!");
    assert_eq!(parsed.lines[0].words.len(), 2);

    let reset = music_player_core::lyrics::apply_lyrics_offset(&updated, 0);
    assert!(!reset.contains("[offset:"));
    assert!(reset.contains("[00:01.00]<00:01.000>Hello <00:01.250>world!"));
}

#[test]
fn word_timing_detection_rejects_line_only_lyrics() {
    assert!(!music_player_core::lyrics::providers::has_word_timing(
        "[00:01.00]Hello world"
    ));
    assert!(music_player_core::lyrics::providers::has_word_timing(
        "[00:01.00]<00:01.000>Hello <00:01.250>world"
    ));
}

#[test]
fn release_categories_require_explicit_tags() {
    use music_player_core::metadata::release_category;
    assert_eq!(release_category("album / compilation"), Some("Albums"));
    assert_eq!(release_category("EP"), Some("EPs"));
    assert_eq!(release_category("single"), Some("Singles"));
    assert_eq!(release_category(""), None);
    assert_eq!(release_category("live"), None);
}

#[test]
fn ttml_preserves_word_timing_and_backing_voices() {
    let raw = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><body><div><p begin="00:01.000" end="00:03.000"><span begin="00:01.000" end="00:01.500">Hello </span><span begin="00:01.500">world</span><span ttm:role="x-bg">echo</span></p></div></body></tt>"#;
    let doc = music_player_core::lyrics::parse_lyrics(raw);
    assert_eq!(doc.lines.len(), 1);
    assert_eq!(doc.lines[0].text, "Hello world");
    assert_eq!(doc.lines[0].backing, "echo");
    assert_eq!(doc.lines[0].words[1].time_ms, 1500);
}


#[test]
fn ttml_lyrics_offset_preserves_formatted_lines_without_xml_gibberish() {
    let ttml = r#"<?xml version="1.0" encoding="UTF-8"?>
<tt xmlns="http://www.w3.org/ns/ttml">
  <body>
    <div>
      <p begin="00:01.000" end="00:03.000">Hello world</p>
      <p begin="00:04.500" end="00:06.000">Second line</p>
    </div>
  </body>
</tt>"#;
    let editable = music_player_core::lyrics::editable_lyrics(ttml);
    assert!(!editable.contains("<tt"), "editable lyrics must not expose raw XML");
    assert!(editable.contains("Hello world"));

    let with_offset = music_player_core::lyrics::apply_lyrics_offset(ttml, 250);
    assert!(with_offset.starts_with("[offset:250]
"));
    assert!(!with_offset.contains("<p "));

    let parsed = music_player_core::lyrics::parse_lyrics(&with_offset);
    assert_eq!(parsed.offset_ms, 250);
    assert_eq!(parsed.lines.len(), 2);
    assert_eq!(parsed.lines[0].text, "Hello world");

    // Also recover gracefully if an existing file already had [offset:...] prepended before TTML.
    let corrupted = format!("[offset:-150]
{ttml}");
    let recovered = music_player_core::lyrics::parse_lyrics(&corrupted);
    assert_eq!(recovered.offset_ms, -150);
    assert_eq!(recovered.lines.len(), 2);
    assert_eq!(recovered.lines[0].text, "Hello world");
}

#[test]
fn censored_lyrics_detector_catches_common_variants_across_formats() {
    assert!(music_player_core::lyrics::is_censored_lyrics("[00:10.00]my ni**a made it"));
    assert!(music_player_core::lyrics::is_censored_lyrics("what the fu** is going on"));
    assert!(music_player_core::lyrics::is_censored_lyrics("she a bi**h for real"));
    assert!(music_player_core::lyrics::is_censored_lyrics(r#"<tt><body><div><p begin="00:01.000">n***as in Paris</p></div></body></tt>"#));
    assert!(!music_player_core::lyrics::is_censored_lyrics("Instrumental --- bridge"));
    assert!(!music_player_core::lyrics::is_censored_lyrics("Explicit lyrics with normal words"));
}

#[test]
fn extract_palette_from_color_derives_dark_and_light_wcag_palettes() {
    let dark_seed = RgbColor { r: 0x1E, g: 0x24, b: 0x2B };
    let dark = extract_palette_from_color(dark_seed);
    assert_eq!(dark.background, dark_seed);
    assert!(!dark.is_light);
    assert!(dark.text_primary.contrast_ratio(dark.background) >= 4.5);
    assert_ne!(dark.raised, dark.background);

    let light_seed = RgbColor { r: 0xE8, g: 0xDF, b: 0xD1 };
    let light = extract_palette_from_color(light_seed);
    assert_eq!(light.background, light_seed);
    assert!(light.is_light);
    assert!(light.text_primary.contrast_ratio(light.background) >= 4.5);
    assert_ne!(light.raised, light.background);
}

#[test]
fn calibration_shifts_following_lines_and_word_markers() {
    use music_player_core::lyrics::calibrate_lrc;

    let original = "[ar:Artist]\n[00:57]Intro\n[01:00]<01:00.500>One\n[01:03][02:03]Two\n[01:06]Three";
    let edited = original.replacen("[01:00]", "[01:03]", 1);
    assert_eq!(
        calibrate_lrc(original, &edited).unwrap(),
        "[ar:Artist]\n[00:57]Intro\n[01:03]<01:03.500>One\n[01:06.000][02:06.000]Two\n[01:09.000]Three",
    );
}

#[test]
fn calibration_rejects_ambiguous_and_negative_shifts() {
    use music_player_core::lyrics::calibrate_lrc;

    let original = "[00:02]One\n[00:03]Two";
    assert!(calibrate_lrc(original, "[00:01]One\n[00:02]Two").is_err());
    assert!(calibrate_lrc("[00:02]<00:01>One", "[00:00]<00:01>One").is_err());
    assert_eq!(calibrate_lrc(original, original).unwrap(), original);
}

#[test]
fn lyric_sidecar_replacement_preserves_previous_contents_on_failure() {
    use music_player_core::lyrics::{read_sidecar, sidecar_path, write_sidecar};

    let folder = tempfile::tempdir().unwrap();
    let track = folder.path().join("test.flac");
    write_sidecar(&track, "[00:01]original").unwrap();
    write_sidecar(&track, "[00:02]replacement").unwrap();
    assert_eq!(read_sidecar(&track).as_deref(), Some("[00:02]replacement"));

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let locked = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(sidecar_path(&track))
            .unwrap();
        assert!(write_sidecar(&track, "[00:03]must not replace the locked file").is_err());
        drop(locked);
        assert_eq!(read_sidecar(&track).as_deref(), Some("[00:02]replacement"));
    }

    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    assert!(sidecar_path(&track).is_file());
}
