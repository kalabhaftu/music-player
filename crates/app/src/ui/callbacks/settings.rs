use crate::*;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;

pub fn register(ui: &AppWindow, app: Rc<RefCell<App>>) {
    // Settings.
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_set_setting(move |name, value| a.borrow_mut().set_setting(&name, &value));
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_set_sleep_timer(move |choice| {
            let mut app = a.borrow_mut();
            if choice.as_str() == "End of track" {
                app.sleep_deadline = None;
                app.sleep_end_of_track = true;
                let state = app.ui.global::<State>();
                state.set_sleep_timer_choice(ss("End of track"));
                state.set_sleep_timer_remaining(ss("End"));
                app.show_notice(
                    "Playback will pause when this track finishes.".to_string(),
                    NoticeSeverity::Informational,
                );
                return;
            }
            let minutes = match choice.as_str() {
                "5 minutes" => 5,
                "15 minutes" => 15,
                "30 minutes" => 30,
                "45 minutes" => 45,
                "1 hour" => 60,
                "90 minutes" => 90,
                "2 hours" => 120,
                _ => 0,
            };
            app.sleep_end_of_track = false;
            app.sleep_deadline =
                (minutes > 0).then(|| Instant::now() + Duration::from_secs(minutes * 60));
            let state = app.ui.global::<State>();
            state.set_sleep_timer_choice(ss(if minutes == 0 { "Off" } else { choice.as_str() }));
            state.set_sleep_timer_remaining(ss(if minutes == 0 {
                String::new()
            } else {
                format!("{minutes}m")
            }));
            app.show_notice(
                if minutes == 0 {
                    "Sleep timer cancelled.".to_string()
                } else {
                    format!("Playback will pause in {choice}.")
                },
                NoticeSeverity::Informational,
            );
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_move_navigation(move |view, delta| a.borrow_mut().move_navigation(&view, delta));
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_toggle_navigation(move |view| a.borrow_mut().toggle_navigation(&view));
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_export_logs(move || {
            let Some(path) = save_file("music-player-logs.zip", "ZIP log archive (*.zip)|*.zip")
            else {
                return;
            };
            let dest = Path::new(&path);
            if let Some(parent) = dest.parent() {
                if let Some(free) = native_io::available_disk_space_bytes(parent) {
                    if free < 10 * 1024 * 1024 {
                        a.borrow_mut().show_notice(
                            "Not enough free disk space to export logs (less than 10 MB available).",
                            NoticeSeverity::Error,
                        );
                        return;
                    }
                }
            }
            let result = LocalAppLog::shared().export_to(dest);
            match &result {
                Ok(()) => LocalAppLog::shared().info("logs", "Exported diagnostic log archive."),
                Err(error) => LocalAppLog::shared().error(
                    "logs",
                    "Could not export diagnostic log archive.",
                    Some(error),
                ),
            }
            let mut app = a.borrow_mut();
            match result {
                Ok(()) => app.show_notice(
                    "Logs exported. Review the ZIP for local paths before sharing.",
                    NoticeSeverity::Informational,
                ),
                Err(error) => app.show_notice(
                    format!("Could not export logs: {error}"),
                    NoticeSeverity::Error,
                ),
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_export_library_backup(move || {
            let default_name = format!(
                "music-player-library-{}.mpdb",
                chrono::Local::now().format("%Y%m%d-%H%M%S")
            );
            let Some(path) =
                save_file(&default_name, "Music Player library backup (*.mpdb)|*.mpdb")
            else {
                return;
            };
            a.borrow_mut().create_library_backup(PathBuf::from(path));
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_restore_library_backup(move || {
            let Some(path) = pick_file("Music Player library backup (*.mpdb)|*.mpdb") else {
                return;
            };
            let mut app = a.borrow_mut();
            app.confirm_action = Some(ConfirmAction::RestoreLibraryBackup(PathBuf::from(&path)));
            let state = app.ui.global::<State>();
            state.set_confirm_message(ss(
                "Replace this app's playlists, settings, ratings, listening history, and saved queue with the selected backup? Music files are not copied.",
            ));
            state.set_confirm_button_label(ss("Restore library"));
            state.set_confirm_has_choices(false);
            state.set_confirm_danger(true);
            app.open_modal("confirm");
            app.ui
                .global::<State>()
                .set_modal_title(ss("Restore library backup?"));
        });
    }
    {
        ui.global::<Actions>().on_open_default_apps(move || {
            let _ = crate::os_associations::register_associations();
            open_url("ms-settings:defaultapps");
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_check_updates(move || a.borrow_mut().check_updates_manual());
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_open_update_download(move || a.borrow().open_update_download());
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_download_update(move || a.borrow_mut().download_update());
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_install_update(move || a.borrow_mut().install_downloaded_update());
    }
    {
        ui.global::<Actions>().on_open_url(move |url| {
            let allowed = [
                "https://github.com/kalabhaftu/music-player",
                "https://github.com/kalabhaftu/music-player/releases",
                "https://github.com/kalabhaftu/music-player/blob/main/LICENSE",
                "https://github.com/kalabhaftu/music-player/blob/main/ThirdPartyNotices.md",
                "https://github.com/kalabhaftu/music-player/blob/main/LGPL-2.1.txt",
            ];
            if allowed.contains(&url.as_str()) {
                open_url(&url);
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_set_accent_preset(move |name| {
            let mut app = a.borrow_mut();
            if app
                .settings
                .raw(music_player_core::settings::keys::ACCENT_MODE)
                .as_deref()
                == Some("ArtworkV2")
                && !app
                    .settings
                    .bool_or(music_player_core::settings::keys::TRANSPARENT_WINDOW, false)
            {
                return;
            }
            let color = match name.as_str() {
                "Sky" => "#59d7ff",
                "Violet" => "#a878ff",
                "Rose" => "#ff6e91",
                "Amber" => "#ffb04a",
                _ => "#b7ff2d",
            };
            app.settings
                .set_raw(music_player_core::settings::keys::ACCENT_COLOR, color);
            app.settings
                .set_raw(music_player_core::settings::keys::ACCENT_MANUAL, "true");
            app.publish_settings();
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_set_crossfade_label(move |label| a.borrow_mut().set_crossfade_label(&label));
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_reset_settings(move |groups| {
            a.borrow_mut()
                .settings
                .reset_groups(&groups.split(',').map(str::to_string).collect::<Vec<_>>());
            let mut app = a.borrow_mut();
            app.publish_settings();
            app.close_modal();
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_open_settings(move || {
            let mut app = a.borrow_mut();
            app.set_view("Settings", "", "", "");
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_pick_library_root(move || {
            if let Some(path) = pick_folder() {
                a.borrow_mut().add_root(&path);
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_pick_ignored_directory(move || {
            if let Some(path) = pick_folder() {
                let mut app = a.borrow_mut();
                let mut dirs = app.settings.ignored_directories();
                if !dirs.iter().any(|d| d.eq_ignore_ascii_case(&path)) {
                    dirs.push(path.clone());
                }
                app.settings.set_ignored_directories(&dirs);
                let _ = app.store.purge_tracks_under_directory(&path);
                app.prune_removed_media_caches();
                app.publish_exclusions();
                let roots = app.settings.library_roots();
                app.reconfigure_watcher(&roots);
                app.invalidate_view_caches();
                app.refresh_playlists();
                app.refresh_view();
                app.load_roots();
                app.publish_about();
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_set_extension_enabled(move |ext, enabled| {
                let mut app = a.borrow_mut();
                let enable_video = enabled
                    && app
                        .all_video_extensions()
                        .iter()
                        .any(|video_ext| video_ext.eq_ignore_ascii_case(&ext));
                let mut map = app.settings.extension_enabled();
                map.insert(ext.to_lowercase(), enabled);
                app.settings.set_extension_enabled(&map);
                apply_extension_change(&mut app, enabled, enable_video);
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_set_extension_kind_all(move |kind, enabled| {
                let mut app = a.borrow_mut();
                let mut map = app.settings.extension_enabled();
                let kinds = app.settings.extension_types();
                let target_video = kind.eq_ignore_ascii_case("Video");
                let mut all_exts: Vec<String> = music_player_core::AUDIO_EXTENSIONS
                    .iter()
                    .map(|e| e.to_string())
                    .collect();
                for ext in [".mp4", ".m4v", ".mkv", ".avi", ".mov", ".wmv", ".webm"] {
                    if !all_exts.contains(&ext.to_string()) {
                        all_exts.push(ext.to_string());
                    }
                }
                for ext in map.keys().chain(kinds.keys()) {
                    if !all_exts.contains(ext) {
                        all_exts.push(ext.clone());
                    }
                }
                for ext in all_exts {
                    let is_video = kinds
                        .get(&ext)
                        .map(|k| k.eq_ignore_ascii_case("Video"))
                        .unwrap_or_else(|| {
                            music_player_core::settings::is_video_extension_default(&ext)
                        });
                    if is_video == target_video {
                        map.insert(ext, enabled);
                    }
                }
                app.settings.set_extension_enabled(&map);
                apply_extension_change(&mut app, enabled, target_video && enabled);
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_remove_extension(move |ext| {
            let mut app = a.borrow_mut();
            let lower = ext.trim().to_lowercase();
            let mut map = app.settings.extension_enabled();
            let mut kinds = app.settings.extension_types();
            // Built-in extensions can't disappear from default list cleanly unless disabled;
            // disable built-ins and delete custom entries from maps.
            let is_builtin = music_player_core::AUDIO_EXTENSIONS
                .iter()
                .any(|e| e.eq_ignore_ascii_case(&lower))
                || music_player_core::settings::is_video_extension_default(&lower);
            if is_builtin {
                map.insert(lower, false);
            } else {
                map.remove(&lower);
                kinds.remove(&lower);
            }
            app.settings.set_extension_enabled(&map);
            app.settings.set_extension_types(&kinds);
            apply_extension_change(&mut app, false, false);
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_add_extension(move || {
            let mut app = a.borrow_mut();
            let state = app.ui.global::<State>();
            let ext = state
                .get_exclusion_new_extension()
                .to_string()
                .trim()
                .to_lowercase();
            let kind = state.get_exclusion_new_kind().to_string();
            let enable_video = kind.eq_ignore_ascii_case("Video");
            drop(state);
            let valid = ext.starts_with('.')
                && ext.len() >= 2
                && ext.len() <= 13
                && ext[1..]
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
            if !valid {
                app.show_notice(
                    "Use an extension like .mkv (letters and digits only).",
                    NoticeSeverity::Warning,
                );
                return;
            }
            let mut enabled = app.settings.extension_enabled();
            let mut kinds = app.settings.extension_types();
            enabled.insert(ext.clone(), true);
            kinds.insert(ext, kind);
            app.settings.set_extension_enabled(&enabled);
            app.settings.set_extension_types(&kinds);
            app.ui.global::<State>().set_exclusion_new_extension(ss(""));
            apply_extension_change(&mut app, true, enable_video);
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_remove_ignored_directory(move |dir| {
                let mut app = a.borrow_mut();
                let dirs: Vec<String> = app
                    .settings
                    .ignored_directories()
                    .into_iter()
                    .filter(|d| d.as_str() != dir.as_str())
                    .collect();
                app.settings.set_ignored_directories(&dirs);
                app.publish_exclusions();
                let roots = app.settings.library_roots();
                app.reconfigure_watcher(&roots);
                if !roots.is_empty() && !app.scan.is_running() {
                    app.start_scan(&roots, false);
                }
            });
    }

    // Window / overlays / misc.
    {
        let a = app.clone();
        ui.global::<Actions>().on_close_window(move || {
            let mut app = a.borrow_mut();
            if app.ui.global::<State>().get_mini_player_mode() {
                app.toggle_mini_player();
            } else {
                app.flush_pending_persistence();
                let _ = app.ui.hide();
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_toggle_mini_player(move || a.borrow_mut().toggle_mini_player());
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_minimize_window(move || {
            use slint::winit_030::WinitWindowAccessor;
            let app = a.borrow();
            if app
                .ui
                .window()
                .with_winit_window(|win| win.set_minimized(true))
                .is_none()
            {
                app.ui.window().set_minimized(true);
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_toggle_maximize_window(move || {
            use slint::winit_030::WinitWindowAccessor;
            let app = a.borrow();
            app.ui.window().with_winit_window(|win| {
                let next = !win.is_maximized();
                win.set_maximized(next);
                app.ui.global::<State>().set_window_maximized(next);
            });
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_drag_window(move || {
            use slint::winit_030::WinitWindowAccessor;
            let app = a.borrow();
            app.ui.window().with_winit_window(|win| {
                let _ = win.drag_window();
            });
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_drag_resize_window(move |dir| {
            use slint::winit_030::winit::window::ResizeDirection;
            use slint::winit_030::WinitWindowAccessor;
            let direction = match dir.as_str() {
                "n" => ResizeDirection::North,
                "s" => ResizeDirection::South,
                "e" => ResizeDirection::East,
                "w" => ResizeDirection::West,
                "nw" => ResizeDirection::NorthWest,
                "ne" => ResizeDirection::NorthEast,
                "sw" => ResizeDirection::SouthWest,
                "se" => ResizeDirection::SouthEast,
                _ => return,
            };
            let app = a.borrow();
            app.ui.window().with_winit_window(|win| {
                let _ = win.drag_resize_window(direction);
            });
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_toggle_immersive(move |kind| {
            let mut app = a.borrow_mut();
            let state = app.ui.global::<State>();
            let open = state.get_immersive_open();
            let same_view = state.get_immersive_kind() == kind;
            state.set_immersive_open(!(open && same_view));
            state.set_immersive_kind(ss(&kind));
            drop(state);
            app.publish_queue(true);
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_close_immersive(move || {
            let mut app = a.borrow_mut();
            app.ui.global::<State>().set_immersive_open(false);
            app.publish_queue(true);
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_toggle_right_panel(move || {
            let app = a.borrow_mut();
            let state = app.ui.global::<State>();
            let open = !state.get_right_panel_open();
            state.set_right_panel_open(open);
            drop(state);
            app.settings.set_raw(
                music_player_core::settings::keys::RIGHT_PANEL_OPEN,
                &open.to_string(),
            );
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_toggle_tools_menu(move || {
            let app = a.borrow();
            let state = app.ui.global::<State>();
            state.set_tools_menu_open(!state.get_tools_menu_open());
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_toggle_scan_details(move || {
            let app = a.borrow();
            let state = app.ui.global::<State>();
            state.set_scan_details_open(!state.get_scan_details_open());
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_toggle_sidebar(move || {
            let app = a.borrow();
            let state = app.ui.global::<State>();
            let (collapsed, icon_only, mode) = if state.get_navigation_collapsed() {
                (false, false, "Expanded")
            } else if state.get_navigation_icon_only() {
                (true, false, "Hidden")
            } else {
                (false, true, "Icons")
            };
            state.set_navigation_collapsed(collapsed);
            state.set_navigation_icon_only(icon_only);
            app.settings
                .set_raw(music_player_core::settings::keys::NAVIGATION_MODE, mode);
            app.settings.set_raw(
                music_player_core::settings::keys::SIDEBAR_COLLAPSED,
                &collapsed.to_string(),
            );
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_open_immersive_player(move || {
            let mut app = a.borrow_mut();
            let state = app.ui.global::<State>();
            let was_lyrics_open = state.get_view() == "Lyrics";
            state.set_immersive_player_open(true);
            state.set_immersive_lyrics_open(was_lyrics_open);
            let blurred = app
                .current
                .as_ref()
                .and_then(|t| t.artwork_path.as_deref())
                .and_then(|p| native_io::load_blurred_backdrop(Path::new(p)))
                .unwrap_or_else(slint::Image::default);
            state.set_current_blurred_backdrop(blurred);
            drop(state);
            if was_lyrics_open && app.lyrics_doc.is_none() && app.lyrics_raw.is_none() {
                if let Some(track) = app.current.clone() {
                    app.load_lyrics(&track);
                }
            }
            app.sync_window_mode();
            app.publish_appearance();
            let a2 = a.clone();
            slint::Timer::single_shot(std::time::Duration::from_millis(30), move || {
                a2.borrow().settle_window_mode();
            });
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_close_immersive_player(move || {
            let mut app = a.borrow_mut();
            let was_fullscreen = app.ui.window().is_fullscreen()
                || app.ui.global::<State>().get_immersive_fullscreen();
            let state = app.ui.global::<State>();
            let was_lyrics_open = state.get_immersive_lyrics_open();
            let return_to_lyrics_view = state.get_view() == "Lyrics";
            state.set_immersive_fullscreen(false);
            state.set_immersive_player_open(false);
            state.set_immersive_lyrics_open(false);
            state.set_immersive_lyrics_maximized(false);
            drop(state);
            if was_lyrics_open
                || app.lyrics_session_provider.is_some()
                || app.lyrics_session_style.is_some()
            {
                app.clear_lyrics_session_overrides();
                if return_to_lyrics_view {
                    if let Some(track) = app.current.clone() {
                        app.load_lyrics(&track);
                    }
                }
            }
            if was_fullscreen {
                app.ui.window().set_fullscreen(false);
            }
            app.sync_window_mode();
            app.publish_appearance();
            let a2 = a.clone();
            slint::Timer::single_shot(std::time::Duration::from_millis(35), move || {
                a2.borrow().settle_window_mode();
            });
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_toggle_immersive_fullscreen(move || {
                let mut app = a.borrow_mut();
                let state = app.ui.global::<State>();
                let fullscreen = !state.get_immersive_fullscreen();
                drop(state);
                app.set_video_fullscreen(fullscreen);
                if !fullscreen {
                    let a2 = a.clone();
                    slint::Timer::single_shot(std::time::Duration::from_millis(35), move || {
                        a2.borrow().settle_window_mode();
                    });
                }
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_toggle_immersive_lyrics(move || {
            let mut app = a.borrow_mut();
            let state = app.ui.global::<State>();
            let open = !state.get_immersive_lyrics_open();
            let return_to_lyrics_view = state.get_view() == "Lyrics";
            state.set_immersive_lyrics_open(open);
            state.set_immersive_lyrics_maximized(false);
            drop(state);
            if open {
                if let Some(track) = app.current.clone() {
                    app.load_lyrics(&track);
                }
            } else {
                app.clear_lyrics_session_overrides();
                if return_to_lyrics_view {
                    if let Some(track) = app.current.clone() {
                        app.load_lyrics(&track);
                    }
                }
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_set_right_tab(move |tab| {
            a.borrow()
                .ui
                .global::<State>()
                .set_right_panel_tab(ss(&tab));
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_ui_ready(move || a.borrow().ui.global::<State>().set_page_loading(true));
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_close_notice(move || {
            a.borrow().ui.global::<State>().set_notice_visible(false);
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_open_release(move || {
            let app = a.borrow();
            // The About row is the release history; the update dialog targets
            // the exact cached release. Both reject anything outside GitHub.
            let url = if app.ui.global::<State>().get_modal() == "update" {
                app.settings
                    .raw(music_player_core::settings::keys::UPDATE_RELEASE_URL)
                    .filter(|url| {
                        updates::is_release_page(url) || updates::is_repository_info_page(url)
                    })
                    .unwrap_or_else(|| updates::RELEASES_URL.to_string())
            } else {
                updates::RELEASES_URL.to_string()
            };
            drop(app);
            open_url(&url);
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_cleanup_tag_backups(move || {
            let mut app = a.borrow_mut();
            let removed = music_player_core::clear_backup_directory(&tag_backups_dir());
            app.publish_settings();
            let message = if removed == 0 {
                "Tag backup cache is already clean.".to_string()
            } else {
                format!(
                    "Removed {} tag backup {}.",
                    removed,
                    if removed == 1 { "file" } else { "files" }
                )
            };
            app.show_notice(message, NoticeSeverity::Informational);
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_restart_app(move || {
            let exe = match std::env::current_exe() {
                Ok(p) => p,
                Err(err) => {
                    a.borrow_mut().show_notice(
                        format!("Could not locate executable to restart: {err}"),
                        NoticeSeverity::Error,
                    );
                    return;
                }
            };
            {
                let mut app = a.borrow_mut();
                app.save_session();
                app.close_video_window(false);
                let _ = app.engine.stop();
            }
            crate::os::release_single_instance();
            match std::process::Command::new(exe).spawn() {
                Ok(_) => {
                    let _ = slint::quit_event_loop();
                }
                Err(err) => {
                    let _ = crate::os::acquire_single_instance(&[]);
                    a.borrow_mut().show_notice(
                        format!("Could not restart Music Player: {err}"),
                        NoticeSeverity::Error,
                    );
                }
            }
        });
    }
}

fn apply_extension_change(app: &mut App, trigger_scan: bool, enable_video: bool) {
    app.publish_exclusions();
    let video_exts = app.all_video_extensions();
    app.engine.set_video_extensions(&video_exts);
    let enabled_exts: Vec<String> = app.extension_set().into_iter().collect();
    let purged = app
        .store
        .purge_tracks_by_disabled_extensions(&enabled_exts)
        .unwrap_or(0);
    if purged > 0 {
        app.prune_removed_media_caches();
    }
    let mut roots = app.settings.library_roots();
    if trigger_scan && enable_video {
        let ignored = app.settings.ignored_directories();
        let mut added_video_root = false;
        for video_root in music_player_core::scanner::scan::default_video_roots() {
            let video_root = music_player_core::normalize_windows_path(video_root);
            if !video_root.is_dir() {
                continue;
            }
            let video_path = video_root.to_string_lossy().to_string();
            let excluded = ignored.iter().any(|ignored_path| {
                music_player_core::db::availability::is_within_root(ignored_path, &video_path)
            });
            let already_covered = roots.iter().any(|root| {
                music_player_core::db::availability::is_within_root(root, &video_path)
                    || music_player_core::db::availability::is_within_root(&video_path, root)
            });
            if !excluded && !already_covered {
                roots.push(video_path);
                added_video_root = true;
            }
        }
        if added_video_root {
            app.settings.set_library_roots(&roots);
            music_player_core::LocalAppLog::shared().info(
                "library-scan",
                "Added the standard Videos folder to library roots after video indexing was enabled.",
            );
        }
    }
    app.reconfigure_watcher(&roots);
    app.invalidate_view_caches();
    app.refresh_playlists();
    app.refresh_view();
    app.load_roots();
    app.publish_about();
    if trigger_scan {
        if roots.is_empty() {
            app.pending_extension_rescan = false;
        } else if app.scan.is_running() {
            app.pending_extension_rescan = true;
            LocalAppLog::shared().info(
                "library-scan",
                "Queued an extension rescan because a library scan is already running.",
            );
        } else {
            app.pending_extension_rescan = false;
            app.start_scan(&roots, false);
        }
    }
}
