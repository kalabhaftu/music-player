use super::*;

impl AudioEngine {
    pub(super) fn try_init_vlc(replay_gain_mode: &str) -> Option<VlcContext> {
        let mut candidates = Vec::new();

        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(parent) = exe_path.parent() {
                candidates.push(parent.join("libvlc.dll"));
                candidates.push(parent.join("libvlc").join("win-x64").join("libvlc.dll"));
                candidates.push(parent.join("libvlc").join("libvlc.dll"));

                let mut cur = parent.to_path_buf();
                for _ in 0..6 {
                    if let Some(p) = cur.parent() {
                        cur = p.to_path_buf();
                        candidates.push(cur.join("libvlc.dll"));
                        candidates.push(
                            cur.join("artifacts")
                                .join("local-installer")
                                .join("payload-x64")
                                .join("libvlc")
                                .join("win-x64")
                                .join("libvlc.dll"),
                        );
                        candidates.push(cur.join("libvlc").join("win-x64").join("libvlc.dll"));
                    } else {
                        break;
                    }
                }
            }
        }

        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join("libvlc.dll"));
            candidates.push(
                cwd.join("artifacts")
                    .join("local-installer")
                    .join("payload-x64")
                    .join("libvlc")
                    .join("win-x64")
                    .join("libvlc.dll"),
            );

            let mut cur = cwd;
            for _ in 0..6 {
                if let Some(p) = cur.parent() {
                    cur = p.to_path_buf();
                    candidates.push(cur.join("libvlc.dll"));
                    candidates.push(
                        cur.join("artifacts")
                            .join("local-installer")
                            .join("payload-x64")
                            .join("libvlc")
                            .join("win-x64")
                            .join("libvlc.dll"),
                    );
                    candidates.push(cur.join("libvlc").join("win-x64").join("libvlc.dll"));
                } else {
                    break;
                }
            }
        }

        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            candidates.push(
                PathBuf::from(local_app_data)
                    .join("Programs")
                    .join("Music Player")
                    .join("libvlc")
                    .join("win-x64")
                    .join("libvlc.dll"),
            );
        }
        if let Ok(pf) = std::env::var("ProgramFiles") {
            candidates.push(
                PathBuf::from(pf)
                    .join("VideoLAN")
                    .join("VLC")
                    .join("libvlc.dll"),
            );
        }
        if let Ok(pfx86) = std::env::var("ProgramFiles(x86)") {
            candidates.push(
                PathBuf::from(pfx86)
                    .join("VideoLAN")
                    .join("VLC")
                    .join("libvlc.dll"),
            );
        }

        candidates.push(PathBuf::from("libvlc.dll"));
        candidates.push(PathBuf::from(
            "artifacts/local-installer/payload-x64/libvlc/win-x64/libvlc.dll",
        ));
        candidates.push(PathBuf::from(
            "../artifacts/local-installer/payload-x64/libvlc/win-x64/libvlc.dll",
        ));
        candidates.push(PathBuf::from(
            "../../artifacts/local-installer/payload-x64/libvlc/win-x64/libvlc.dll",
        ));
        candidates.push(PathBuf::from(
            "../../../artifacts/local-installer/payload-x64/libvlc/win-x64/libvlc.dll",
        ));

        #[cfg(target_os = "macos")]
        {
            if let Ok(exe_path) = std::env::current_exe() {
                if let Some(parent) = exe_path.parent() {
                    candidates.push(parent.join("libvlc.dylib"));
                    candidates.push(parent.join("../Frameworks/libvlc.dylib"));
                    candidates.push(parent.join("../Frameworks/vlc/lib/libvlc.dylib"));
                }
            }
            candidates.push(PathBuf::from("/Applications/VLC.app/Contents/MacOS/lib/libvlc.dylib"));
            candidates.push(PathBuf::from("/opt/homebrew/lib/libvlc.dylib"));
            candidates.push(PathBuf::from("/usr/local/lib/libvlc.dylib"));
        }
        #[cfg(target_os = "linux")]
        {
            if let Ok(exe_path) = std::env::current_exe() {
                if let Some(parent) = exe_path.parent() {
                    candidates.push(parent.join("libvlc.so.5"));
                    candidates.push(parent.join("libvlc.so"));
                    candidates.push(parent.join("../lib/libvlc.so.5"));
                    candidates.push(parent.join("../lib/libvlc.so"));
                }
            }
            candidates.push(PathBuf::from("/usr/lib/x86_64-linux-gnu/libvlc.so.5"));
            candidates.push(PathBuf::from("/usr/lib/aarch64-linux-gnu/libvlc.so.5"));
            candidates.push(PathBuf::from("/usr/lib64/libvlc.so.5"));
            candidates.push(PathBuf::from("/usr/lib/libvlc.so.5"));
            candidates.push(PathBuf::from("/usr/local/lib/libvlc.so.5"));
            candidates.push(PathBuf::from("/usr/lib/x86_64-linux-gnu/libvlc.so"));
            candidates.push(PathBuf::from("/usr/lib/libvlc.so"));
        }

        let mut dll_path = None;
        for c in candidates {
            if c.exists() {
                dll_path = Some(c);
                break;
            }
        }

        let Some(dll_path) = dll_path else {
            crate::log::LocalAppLog::shared()
                .warning("audio-engine", "No candidate for libvlc.dll found");
            return None;
        };

        // On Windows, set DLL directory so libvlccore.dll and dependencies resolve
        #[cfg(windows)]
        if let Some(parent) = dll_path.parent() {
            use std::os::windows::ffi::OsStrExt;
            let mut wide: Vec<u16> = parent.as_os_str().encode_wide().collect();
            wide.push(0);
            #[link(name = "kernel32")]
            extern "system" {
                fn SetDllDirectoryW(lpPathName: *const u16) -> i32;
            }
            unsafe {
                SetDllDirectoryW(wide.as_ptr());
            }
        }

        // Set VLC_PLUGIN_PATH if plugins directory exists next to dll
        if let Some(parent) = dll_path.parent() {
            let plugins_dir = parent.join("plugins");
            if plugins_dir.exists() {
                std::env::set_var("VLC_PLUGIN_PATH", &plugins_dir);
            }
        }

        unsafe {
            let lib = match libloading::Library::new(&dll_path) {
                Ok(l) => l,
                Err(e) => {
                    crate::log::LocalAppLog::shared().warning(
                        "audio-engine",
                        &format!("Failed to load {:?}: {:?}", dll_path, e),
                    );
                    return None;
                }
            };
            macro_rules! get_sym {
                ($lib:expr, $name:literal) => {
                    match $lib.get($name) {
                        Ok(s) => *s,
                        Err(e) => {
                            crate::log::LocalAppLog::shared().warning(
                                "audio-engine",
                                &format!(
                                    "Missing symbol {:?}: {:?}",
                                    String::from_utf8_lossy($name),
                                    e
                                ),
                            );
                            return None;
                        }
                    }
                };
            }

            let fn_new: unsafe extern "C" fn(i32, *const *const c_char) -> *mut c_void =
                get_sym!(lib, b"libvlc_new");
            let fn_release: unsafe extern "C" fn(*mut c_void) = get_sym!(lib, b"libvlc_release");
            let fn_media_new_path: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void =
                get_sym!(lib, b"libvlc_media_new_path");
            let fn_media_release: unsafe extern "C" fn(*mut c_void) =
                get_sym!(lib, b"libvlc_media_release");
            let fn_media_add_option: unsafe extern "C" fn(*mut c_void, *const c_char) =
                get_sym!(lib, b"libvlc_media_add_option");
            let fn_player_new_from_media: unsafe extern "C" fn(*mut c_void) -> *mut c_void =
                get_sym!(lib, b"libvlc_media_player_new_from_media");
            let fn_player_play: unsafe extern "C" fn(*mut c_void) -> i32 =
                get_sym!(lib, b"libvlc_media_player_play");
            let fn_player_pause: unsafe extern "C" fn(*mut c_void) =
                get_sym!(lib, b"libvlc_media_player_pause");
            let fn_player_set_pause: unsafe extern "C" fn(*mut c_void, i32) =
                get_sym!(lib, b"libvlc_media_player_set_pause");
            let fn_player_stop: unsafe extern "C" fn(*mut c_void) =
                get_sym!(lib, b"libvlc_media_player_stop");
            let fn_player_release: unsafe extern "C" fn(*mut c_void) =
                get_sym!(lib, b"libvlc_media_player_release");
            let fn_player_get_time: unsafe extern "C" fn(*mut c_void) -> i64 =
                get_sym!(lib, b"libvlc_media_player_get_time");
            let fn_player_set_time: unsafe extern "C" fn(*mut c_void, i64) =
                get_sym!(lib, b"libvlc_media_player_set_time");
            let fn_player_get_length: unsafe extern "C" fn(*mut c_void) -> i64 =
                get_sym!(lib, b"libvlc_media_player_get_length");
            let fn_player_is_playing: unsafe extern "C" fn(*mut c_void) -> i32 =
                get_sym!(lib, b"libvlc_media_player_is_playing");
            let fn_player_get_state: unsafe extern "C" fn(*mut c_void) -> i32 =
                get_sym!(lib, b"libvlc_media_player_get_state");
            let fn_audio_set_volume: unsafe extern "C" fn(*mut c_void, i32) -> i32 =
                get_sym!(lib, b"libvlc_audio_set_volume");
            let fn_audio_get_volume: unsafe extern "C" fn(*mut c_void) -> i32 =
                get_sym!(lib, b"libvlc_audio_get_volume");
            let fn_audio_output_set: Option<
                unsafe extern "C" fn(*mut c_void, *const c_char) -> i32,
            > = lib
                .get(b"libvlc_audio_output_set")
                .ok()
                .map(|symbol| *symbol);
            let fn_audio_output_device_set: Option<
                unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char),
            > = lib
                .get(b"libvlc_audio_output_device_set")
                .ok()
                .map(|symbol| *symbol);
            let fn_event_manager: unsafe extern "C" fn(*mut c_void) -> *mut c_void =
                get_sym!(lib, b"libvlc_media_player_event_manager");
            let fn_event_attach: unsafe extern "C" fn(
                *mut c_void,
                i32,
                VlcEventCallback,
                *mut c_void,
            ) -> i32 = get_sym!(lib, b"libvlc_event_attach");
            let fn_event_detach: unsafe extern "C" fn(
                *mut c_void,
                i32,
                VlcEventCallback,
                *mut c_void,
            ) = get_sym!(lib, b"libvlc_event_detach");
            let fn_event_type_name: Option<unsafe extern "C" fn(i32) -> *const c_char> = lib
                .get(b"libvlc_event_type_name")
                .ok()
                .map(|symbol| *symbol);

            let fn_equalizer_new: unsafe extern "C" fn() -> *mut c_void =
                get_sym!(lib, b"libvlc_audio_equalizer_new");
            let fn_equalizer_new_from_preset: unsafe extern "C" fn(u32) -> *mut c_void =
                get_sym!(lib, b"libvlc_audio_equalizer_new_from_preset");
            let fn_equalizer_get_preamp: unsafe extern "C" fn(*mut c_void) -> f32 =
                get_sym!(lib, b"libvlc_audio_equalizer_get_preamp");
            let fn_equalizer_set_preamp: unsafe extern "C" fn(*mut c_void, f32) -> i32 =
                get_sym!(lib, b"libvlc_audio_equalizer_set_preamp");
            let fn_equalizer_get_amp: unsafe extern "C" fn(*mut c_void, u32) -> f32 =
                get_sym!(lib, b"libvlc_audio_equalizer_get_amp_at_index");
            let fn_equalizer_set_amp: unsafe extern "C" fn(*mut c_void, f32, u32) -> i32 =
                get_sym!(lib, b"libvlc_audio_equalizer_set_amp_at_index");
            let fn_equalizer_release: unsafe extern "C" fn(*mut c_void) =
                get_sym!(lib, b"libvlc_audio_equalizer_release");
            let fn_player_set_equalizer: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32 =
                get_sym!(lib, b"libvlc_media_player_set_equalizer");
            let fn_equalizer_preset_count: unsafe extern "C" fn() -> u32 =
                get_sym!(lib, b"libvlc_audio_equalizer_get_preset_count");
            let fn_equalizer_preset_name: unsafe extern "C" fn(u32) -> *const c_char =
                get_sym!(lib, b"libvlc_audio_equalizer_get_preset_name");
            let fn_equalizer_band_count: unsafe extern "C" fn() -> u32 =
                get_sym!(lib, b"libvlc_audio_equalizer_get_band_count");
            let fn_equalizer_band_frequency: unsafe extern "C" fn(u32) -> f32 =
                get_sym!(lib, b"libvlc_audio_equalizer_get_band_frequency");
            let fn_player_set_rate: unsafe extern "C" fn(*mut c_void, f32) -> i32 =
                get_sym!(lib, b"libvlc_media_player_set_rate");
            let fn_player_get_rate: unsafe extern "C" fn(*mut c_void) -> f32 =
                get_sym!(lib, b"libvlc_media_player_get_rate");

            let fn_media_player_set_hwnd: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)> =
                lib.get(b"libvlc_media_player_set_hwnd")
                    .ok()
                    .map(|symbol| *symbol);
            let fn_video_get_spu: Option<unsafe extern "C" fn(*mut c_void) -> i32> =
                lib.get(b"libvlc_video_get_spu").ok().map(|symbol| *symbol);
            let fn_video_set_spu: Option<unsafe extern "C" fn(*mut c_void, i32) -> i32> =
                lib.get(b"libvlc_video_set_spu").ok().map(|symbol| *symbol);
            let fn_video_get_spu_description: Option<
                unsafe extern "C" fn(*mut c_void) -> *mut VlcTrackDescription,
            > = lib
                .get(b"libvlc_video_get_spu_description")
                .ok()
                .map(|symbol| *symbol);
            let fn_track_description_list_release: Option<
                unsafe extern "C" fn(*mut VlcTrackDescription),
            > = lib
                .get(b"libvlc_track_description_list_release")
                .ok()
                .map(|symbol| *symbol);
            let fn_video_take_snapshot: Option<
                unsafe extern "C" fn(*mut c_void, u32, *const c_char, u32, u32) -> i32,
            > = lib
                .get(b"libvlc_video_take_snapshot")
                .ok()
                .map(|symbol| *symbol);

            const ARGS: &[&[u8]] = &[
                #[cfg(windows)]
                b"--aout=directsound\0",
                #[cfg(windows)]
                b"--directx-volume=0\0",
                b"--no-video-title-show\0",
                b"--no-volume-save\0",
                b"--no-equalizer-2pass\0",
                b"--no-equalizer-vlcfreqs\0",
            ];
            let replay_gain = match replay_gain_mode {
                "Track" => "track",
                "Album" => "album",
                _ => "none",
            };
            let replay_gain_arg = CString::new(format!("--audio-replay-gain-mode={replay_gain}"))
                .ok()?;
            let mut argv: Vec<*const c_char> =
                ARGS.iter().map(|s| s.as_ptr() as *const c_char).collect();
            argv.push(replay_gain_arg.as_ptr());
            let mut actual_replay_gain = replay_gain;
            let mut instance = fn_new(argv.len() as i32, argv.as_ptr());
            if instance.is_null() {
                actual_replay_gain = "none";
                instance = fn_new(0, std::ptr::null());
            }
            if instance.is_null() {
                eprintln!("[AudioEngine] fn_new returned null instance!");
                return None;
            }

            Some(VlcContext {
                _lib: lib,
                replay_gain_mode: match actual_replay_gain {
                    "track" => "Track",
                    "album" => "Album",
                    _ => "Off",
                }
                .into(),
                active: None,
                spare: None,
                instance,
                fn_release,
                fn_media_new_path,
                fn_media_release,
                fn_media_add_option,
                fn_player_new_from_media,
                fn_player_play,
                fn_player_pause,
                fn_player_set_pause,
                fn_player_stop,
                fn_player_release,
                fn_player_get_time,
                fn_player_set_time,
                fn_player_get_length,
                fn_player_is_playing,
                fn_player_get_state,
                fn_audio_set_volume,
                fn_audio_get_volume,
                fn_audio_output_set,
                fn_audio_output_device_set,
                fn_event_manager,
                fn_event_attach,
                fn_event_detach,
                fn_event_type_name,
                fn_equalizer_new,
                fn_equalizer_new_from_preset,
                fn_equalizer_get_preamp,
                fn_equalizer_set_preamp,
                fn_equalizer_get_amp,
                fn_equalizer_set_amp,
                fn_equalizer_release,
                fn_player_set_equalizer,
                fn_equalizer_preset_count,
                fn_equalizer_preset_name,
                fn_equalizer_band_count,
                fn_equalizer_band_frequency,
                fn_player_set_rate,
                fn_player_get_rate,
                fn_media_player_set_hwnd,
                fn_video_get_spu,
                fn_video_set_spu,
                fn_video_get_spu_description,
                fn_track_description_list_release,
                fn_video_take_snapshot,
            })
        }
    }

    /// Applies the DirectSound (audio) or MMDevice (video) output/device
    /// selection to a freshly created player, mirroring `ConfigureAudioOutputCore`.
    pub(super) unsafe fn apply_audio_output(
        vlc: &VlcContext,
        player: *mut c_void,
        device: &str,
        is_video: bool,
    ) {
        if !cfg!(windows) {
            // Let LibVLC select the native audio output on Linux and macOS.
            return;
        }
        if is_video {
            if let Some(output_set) = vlc.fn_audio_output_set {
                let name = CString::new("mmdevice").unwrap();
                let _ = (output_set)(player, name.as_ptr());
            }
            return;
        }
        if let Some(device_set) = vlc.fn_audio_output_device_set {
            let module = CString::new("directx").unwrap();
            let device = CString::new(device).unwrap_or_default();
            (device_set)(player, module.as_ptr(), device.as_ptr());
        }
        if let Some(output_set) = vlc.fn_audio_output_set {
            let name = CString::new("directsound").unwrap();
            let _ = (output_set)(player, name.as_ptr());
        }
    }

    fn find_nearby_subtitle_files(video_path: &str) -> Vec<PathBuf> {
        let p = Path::new(video_path);
        let Some(dir) = p.parent() else {
            return Vec::new();
        };
        let Some(media_name) = p.file_stem().and_then(|s| s.to_str()) else {
            return Vec::new();
        };
        if media_name.trim().is_empty() || !dir.is_dir() {
            return Vec::new();
        }
        let media_lower = media_name.to_ascii_lowercase();
        let dot_prefix = format!("{media_lower}.");
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut exact = Vec::new();
        let mut prefixed = Vec::new();
        for entry in entries.flatten() {
            let candidate = entry.path();
            if !candidate.is_file() {
                continue;
            }
            let Some(ext) = candidate.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !matches!(
                ext.to_ascii_lowercase().as_str(),
                "srt" | "ass" | "ssa" | "vtt"
            ) {
                continue;
            }
            let Some(sub_stem) = candidate.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let sub_lower = sub_stem.to_ascii_lowercase();
            if sub_lower == media_lower {
                exact.push(candidate);
            } else if sub_lower.starts_with(&dot_prefix) {
                prefixed.push(candidate);
            }
        }
        exact.sort_by(|a, b| {
            a.to_string_lossy()
                .to_lowercase()
                .cmp(&b.to_string_lossy().to_lowercase())
        });
        prefixed.sort_by(|a, b| {
            a.to_string_lossy()
                .to_lowercase()
                .cmp(&b.to_string_lossy().to_lowercase())
        });
        exact.extend(prefixed);
        exact.truncate(8);
        exact
    }

    /// Creates a player for `media` and attaches EndReached, EncounteredError,
    /// and Playing callbacks whose retained `Arc<EventFlags>` is reclaimed in
    /// `PlayerHandle::drop` after the listeners are detached.
    pub(super) unsafe fn create_player_handle(vlc: &VlcContext, media: *mut c_void) -> Option<PlayerHandle> {
        let player = (vlc.fn_player_new_from_media)(media);
        if player.is_null() {
            return None;
        }
        let event_manager = (vlc.fn_event_manager)(player);
        let flags = Arc::new(EventFlags::default());
        // Keep one strong reference alive for native callbacks; Drop reclaims
        // it after detaching all listeners.
        let user_data = Arc::into_raw(flags.clone()) as *mut c_void;
        if !event_manager.is_null() {
            (vlc.fn_event_attach)(
                event_manager,
                vlc_event::MEDIA_PLAYER_END_REACHED,
                vlc_end_reached_callback,
                user_data,
            );
            (vlc.fn_event_attach)(
                event_manager,
                vlc_event::MEDIA_PLAYER_ENCOUNTERED_ERROR,
                vlc_encountered_error_callback,
                user_data,
            );
            (vlc.fn_event_attach)(
                event_manager,
                vlc_event::MEDIA_PLAYER_PLAYING,
                vlc_playing_callback,
                user_data,
            );
        }
        Some(PlayerHandle {
            player,
            event_manager,
            media,
            user_data,
            flags,
            fn_event_detach: vlc.fn_event_detach,
            fn_player_stop: vlc.fn_player_stop,
            fn_player_release: vlc.fn_player_release,
            fn_media_release: vlc.fn_media_release,
        })
    }

    /// Creates media for a path; `.ogg`/`.oga` get VLC's bundled FFmpeg
    /// demuxer because the native Ogg reader can report EOF right after a
    /// time seek (mirrors `SetMedia`).
    pub(super) unsafe fn create_media(
        vlc: &VlcContext,
        path: &str,
        is_video: bool,
    ) -> Result<*mut c_void, String> {
        let chapter = if crate::cue::entry_identity(path).is_some() {
            Some(
                crate::cue::resolve_entry(path)
                    .filter(|chapter| chapter.source.is_file())
                    .ok_or_else(|| "The CUE track or its audio file is missing.".to_string())?,
            )
        } else {
            None
        };
        let physical_path = chapter
            .as_ref()
            .map(|chapter| chapter.source.to_string_lossy());
        let path = physical_path.as_deref().unwrap_or(path);
        let c_path = CString::new(path.as_bytes()).map_err(|e| format!("Invalid path: {}", e))?;
        let media = (vlc.fn_media_new_path)(vlc.instance, c_path.as_ptr());
        if media.is_null() {
            return Err("Failed to create LibVLC media".into());
        }
        if let Some(ref chapter) = chapter {
            let start = CString::new(format!(
                ":start-time={:.3}",
                chapter.start_ms() as f64 / 1000.0
            ))
            .unwrap();
            (vlc.fn_media_add_option)(media, start.as_ptr());
            if let Some(end) = chapter.end_ms() {
                let stop = CString::new(format!(":stop-time={:.3}", end as f64 / 1000.0)).unwrap();
                (vlc.fn_media_add_option)(media, stop.as_ptr());
            }
        }
        if matches!(
            Path::new(path)
                .extension()
                .map(|ext| ext.to_string_lossy().to_ascii_lowercase()),
            Some(ref ext) if ext == "ogg" || ext == "oga"
        ) {
            let option = CString::new(":demux=avformat").unwrap();
            (vlc.fn_media_add_option)(media, option.as_ptr());
        }
        if is_video {
            for sub in Self::find_nearby_subtitle_files(path) {
                if let Ok(opt) = CString::new(format!(":sub-file={}", sub.to_string_lossy())) {
                    (vlc.fn_media_add_option)(media, opt.as_ptr());
                }
            }
        } else {
            // A local audio queue entry does not need a video decoder or output.
            (vlc.fn_media_add_option)(media, c":no-video".as_ptr());
        }
        Ok(media)
    }

}
