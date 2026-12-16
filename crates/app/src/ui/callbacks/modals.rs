use crate::*;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;

pub fn register(ui: &AppWindow, app: Rc<RefCell<App>>) {
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_edit_smart_playlist(move |id| a.borrow_mut().edit_smart_playlist(&id));
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_change_smart_rule(move |index, property, value| {
                a.borrow()
                    .change_smart_rule(index as usize, &property, value);
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_add_smart_rule(move || a.borrow().resize_smart_rules(None));
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_remove_smart_rule(move |index| a.borrow().resize_smart_rules(Some(index as usize)));
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_save_smart_playlist(move || a.borrow_mut().save_smart_playlist());
    }
    // Metadata / tags / files.
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_open_details(move |id| a.borrow_mut().open_details(&id));
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_open_tags(move |id| a.borrow_mut().open_tags(&id));
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_save_tags(move || a.borrow_mut().save_tags());
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_pick_artwork(move || {
            if let Some(path) = pick_file("Images (*.png;*.jpg;*.jpeg)|*.png;*.jpg;*.jpeg") {
                let mut app = a.borrow_mut();
                let state = app.ui.global::<State>();
                state.set_tags_artwork_name(ss(file_name(&path)));
                state.set_tags_has_artwork(true);
                drop(state);
                app.tags_pending_artwork = Some(path);
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_edit_tags_from_details(move || a.borrow_mut().edit_tags_from_details());
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_save_track_artwork(move |id| a.borrow_mut().save_track_artwork(&id));
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_get_tag_backups(move |_id| {
            let app = a.borrow_mut();
            if let Some(path) = app.tags_target.clone() {
                let backups: Vec<BackupItem> = TagEditor::new(tag_backups_dir())
                    .list_backups(&path)
                    .into_iter()
                    .map(|b| BackupItem {
                        label: ss(file_name(&b.backup_path)),
                    })
                    .collect();
                app.ui
                    .global::<State>()
                    .set_detail_backups(ui_model(backups).into());
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_open_log_folder(move || {
            let folder = a.borrow().log_folder.clone();
            open_folder(&folder);
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_open_file_location(move |id| {
            if let Some(track) = a.borrow().track_by_id(&id) {
                open_in_explorer(&track.path);
            }
        });
    }
    {
        let _a = app.clone();
        ui.global::<Actions>()
            .on_open_file_location_at(move |path| open_in_explorer(&path));
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_copy_track_path(move |id| {
            if let Some(track) = a.borrow().track_by_id(&id) {
                set_clipboard(&track.path);
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_confirm_restore_backup(move |label| {
                let mut app = a.borrow_mut();
                app.confirm_action = Some(ConfirmAction::RestoreBackup(label.to_string()));
                app.ui
                    .global::<State>()
                    .set_confirm_message(ss(format!("Restore tag backup {}?", file_name(&label))));
                app.ui
                    .global::<State>()
                    .set_confirm_button_label(ss("Restore"));
                app.ui.global::<State>().set_confirm_danger(true);
                app.open_modal("confirm");
                app.ui
                    .global::<State>()
                    .set_modal_title(ss("Restore previous tags?"));
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_restore_tags(move |id, path| {
            let mut app = a.borrow_mut();
            app.context_target = Some(id.to_string());
            app.restore_backup(&path);
        });
    }

    // Lyrics.
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_select_lyrics_session_provider(move |profile| {
                a.borrow_mut().select_lyrics_session_provider(&profile);
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_select_lyrics_session_style(move |style| {
                a.borrow_mut().select_lyrics_session_style(&style);
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_select_lyrics_search_provider(move |profile| {
                a.borrow_mut().select_lyrics_search_provider(&profile);
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_open_find_lyrics(move |id| a.borrow_mut().open_find_lyrics(&id));
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_find_lyrics(move || a.borrow_mut().find_lyrics());
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_use_lyric_result(move |id, timed| a.borrow_mut().use_lyric_result(&id, timed));
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_open_edit_lyrics(move || a.borrow_mut().open_edit_lyrics());
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_save_lyrics_modal(move || a.borrow_mut().save_lyrics_modal());
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_save_lyrics(move |text, sidecar, offset| {
                let mut app = a.borrow_mut();
                let state = app.ui.global::<State>();
                state.set_edit_lyrics_text(ss(text));
                state.set_edit_lyrics_sidecar(sidecar);
                state.set_edit_lyrics_offset(ss(offset));
                drop(state);
                app.save_lyrics_modal();
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_remove_lyrics(move || {
            let mut app = a.borrow_mut();
            app.confirm_action = Some(ConfirmAction::RemoveLyrics);
            app.ui.global::<State>().set_confirm_message(ss(
                "Remove lyrics from the audio file, sidecar, and library?",
            ));
            app.ui
                .global::<State>()
                .set_confirm_button_label(ss("Remove"));
            app.ui.global::<State>().set_confirm_danger(true);
            app.open_modal("confirm");
            app.ui
                .global::<State>()
                .set_modal_title(ss("Remove lyrics?"));
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_stamp_lyric_position(move |caret, delta, shift| a.borrow_mut().stamp_lyric_position(caret, delta, shift));
    }
    ui.global::<Actions>().on_lyric_mask(crate::lyric_mask::render);
    ui.global::<Actions>().on_lyric_cursor(|text, caret, direction| {
        let at = text.floor_char_boundary((caret.max(0) as usize).min(text.len()));
        let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
        match direction {
            -1 => text[..start.saturating_sub(1)].rfind('\n').map_or(0, |i| i + 1) as i32,
            1 => text[at..].find('\n').map_or(start, |i| at + i + 1) as i32,
            _ => 1 + text[..at].bytes().filter(|&b| b == b'\n').count() as i32,
        }
    });
    {
        let a = app.clone();
        ui.global::<Actions>().on_lyric_history(move |direction, caret| a.borrow_mut().lyric_history(direction, caret));
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_preview_lyric_calibration(move || {
            a.borrow_mut().preview_lyric_calibration();
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_find_from_lyric_editor(move || {
            let mut app = a.borrow_mut();
            if let Some(path) = app.edit_target.take() {
                app.open_find_lyrics(&path);
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_clear_saved_lyrics(move || {
            let mut app = a.borrow_mut();
            if app.ui.global::<State>().get_clearing_saved_lyrics() {
                return;
            }
            app.confirm_action = Some(ConfirmAction::ClearSavedLyrics);
            let state = app.ui.global::<State>();
            state.set_confirm_message(ss(
                "Clear saved lyrics for indexed songs? This deletes .lrc and .ttml sidecars and removes embedded lyrics when supported. Audio is kept.",
            ));
            state.set_confirm_button_label(ss("Clear all saved lyrics"));
            state.set_confirm_danger(true);
            app.open_modal("confirm");
            app.ui.global::<State>().set_modal_title(ss("Clear all saved lyrics?"));
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_seek_to_lyric(move |index| a.borrow_mut().seek_to_lyric(index as usize));
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_lyrics_scroll_changed(move |paused| {
                let app = a.borrow_mut();
                let state = app.ui.global::<State>();
                state.set_lyrics_scroll_paused(paused);
                if !paused {
                    state.set_lyrics_scroll_nonce(state.get_lyrics_scroll_nonce() + 1);
                }
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_toggle_lyrics_share_mode(move || a.borrow_mut().toggle_lyrics_share_mode());
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_toggle_lyrics_share_line(move |index| {
                a.borrow_mut()
                    .toggle_lyrics_share_line(index.max(0) as usize);
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_export_lyrics_share_card(move || a.borrow_mut().export_lyrics_share_card());
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_open_share_lyrics_modal(move || a.borrow_mut().open_share_lyrics_modal());
    }

    // Playlists.
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_create_playlist(move |name| a.borrow_mut().create_playlist(&name));
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_rename_playlist(move |id, name| a.borrow_mut().rename_playlist(&id, &name));
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_delete_playlist(move |id| {
            let mut app = a.borrow_mut();
            let playlist_info = app
                .store
                .get_playlist(&id)
                .ok()
                .flatten()
                .map(|p| (p.name, p.paths.len()))
                .or_else(|| {
                    app.playlists
                        .iter()
                        .find(|p| p.id == id.as_str())
                        .map(|p| (p.name.clone(), p.track_count as usize))
                });
            let message = match playlist_info {
                Some((name, count)) => format!(
                    "Delete playlist “{}” ({} {})? Your music files and library remain untouched.",
                    name,
                    count,
                    if count == 1 { "song" } else { "songs" }
                ),
                None => "Delete this playlist? Your music files and library remain untouched."
                    .to_string(),
            };
            app.confirm_action = Some(ConfirmAction::DeletePlaylist(id.to_string()));
            {
                let state = app.ui.global::<State>();
                state.set_confirm_message(ss(message));
                state.set_confirm_button_label(ss("Delete"));
                state.set_confirm_danger(true);
            }
            app.open_modal("confirm");
            app.ui
                .global::<State>()
                .set_modal_title(ss("Delete playlist?"));
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_add_track_to_playlist(move |track_id, playlist_name| {
                let mut app = a.borrow_mut();
                let Some(id) = app
                    .playlists
                    .iter()
                    .find(|p| playlist_name == p.name)
                    .map(|p| p.id.clone())
                else {
                    return;
                };
                if let Some(track) = app.track_by_id(&track_id) {
                    if app.store.add_tracks_to_playlist(&id, &[track.path]).is_ok() {
                        app.invalidate_view_caches();
                        app.refresh_playlists();
                        app.close_modal();
                        app.show_notice("Added to playlist.", NoticeSeverity::Success);
                    }
                }
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_remove_from_playlist(move |position| {
                let mut app = a.borrow_mut();
                let id = app.ui.global::<State>().get_view_playlist_id().to_string();
                if app
                    .store
                    .remove_from_playlist(&id, position as u32)
                    .unwrap_or(false)
                {
                    app.invalidate_view_caches();
                    app.refresh_view();
                }
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_playlist_move(move |from, to| {
            let mut app = a.borrow_mut();
            let id = app.ui.global::<State>().get_view_playlist_id().to_string();
            if app
                .store
                .move_playlist_track(&id, from as u32, to as u32)
                .unwrap_or(false)
            {
                app.invalidate_view_caches();
                app.refresh_view();
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_import_m3u(move || {
            if let Some(path) = pick_file("M3U playlists (*.m3u;*.m3u8)|*.m3u;*.m3u8") {
                let name = file_stem(&path);
                match music_player_core::import_m3u8(Path::new(&path), |p| {
                    music_player_core::is_supported_audio(Path::new(p))
                }) {
                    Ok(paths) if paths.is_empty() => {
                        a.borrow_mut().show_notice(
                            "No supported audio tracks found in that playlist file.",
                            NoticeSeverity::Warning,
                        );
                    }
                    Ok(paths) => {
                        let count = paths.len();
                        let mut app = a.borrow_mut();
                        let id = app.new_playlist_id();
                        if app.store.create_playlist(&id, &name).is_ok() {
                            let _ = app.store.add_tracks_to_playlist(&id, &paths);
                            app.invalidate_view_caches();
                            app.refresh_playlists();
                            app.show_notice(
                                format!("Imported \"{name}\" ({count} tracks)."),
                                NoticeSeverity::Success,
                            );
                        }
                    }
                    Err(error) => {
                        a.borrow_mut().show_notice(
                            format!("Could not import playlist: {error}"),
                            NoticeSeverity::Error,
                        );
                    }
                }
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_export_m3u(move |id| {
            let Some(playlist) = a.borrow().store.get_playlist(&id).ok().flatten() else {
                return;
            };
            let tracks: Vec<Track> = playlist
                .paths
                .iter()
                .filter_map(|p| a.borrow().store.get_track(p).ok().flatten())
                .collect();
            let default_name = format!("{}.m3u8", playlist.name);
            if let Some(path) = save_file(&default_name, "M3U8 playlist (*.m3u8)|*.m3u8") {
                let mut dest = PathBuf::from(path);
                if dest.extension().is_none() {
                    dest.set_extension("m3u8");
                }
                match music_player_core::export_m3u8(&playlist, &tracks, &dest) {
                    Ok(()) => a.borrow_mut().show_notice(
                        format!("Exported {} tracks to {}.", tracks.len(), dest.display()),
                        NoticeSeverity::Success,
                    ),
                    Err(error) => a.borrow_mut().show_notice(
                        format!("Could not export playlist: {error}"),
                        NoticeSeverity::Error,
                    ),
                }
            }
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_open_add_to_playlist(move |id| {
            a.borrow_mut().open_add_to_playlist(&id);
        });
    }

    // Context menu.
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_open_context_menu(move |id, x, y| a.borrow_mut().open_context_menu(&id, x, y));
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_context_action(move |index| a.borrow_mut().context_action(index as usize));
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_close_context_menu(move || {
            a.borrow().ui.global::<State>().set_context_visible(false);
        });
    }

    // Modals.
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_open_modal(move |name| a.borrow_mut().open_modal(&name));
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_close_modal(move || a.borrow_mut().close_modal());
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_confirm_action(move || a.borrow_mut().confirm_action());
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_confirm_remove_root(move |path| {
            let mut app = a.borrow_mut();
            app.confirm_action = Some(ConfirmAction::RemoveRoot(path.to_string()));
            app.ui
                .global::<State>()
                .set_confirm_message(ss(format!("Stop scanning {} and remove its unshared tracks from the index? Music files and playlist entries remain.", path)));
            app.ui
                .global::<State>()
                .set_confirm_button_label(ss("Remove"));
            app.ui.global::<State>().set_confirm_danger(true);
            app.open_modal("confirm");
            app.ui
                .global::<State>()
                .set_modal_title(ss("Remove folder?"));
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_rate_track(move |rating| a.borrow_mut().rate_track(rating));
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_tags_field_changed(move |index, value| {
                let mut app = a.borrow_mut();
                if let Some(field) = app.tags_additional.get_mut(index as usize) {
                    field.1 = value.to_string();
                }
                app.publish_tag_fields();
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_tags_custom_key_changed(move |index, value| {
                let mut app = a.borrow_mut();
                if let Some(field) = app.tags_custom.get_mut(index as usize) {
                    field.0 = value.to_string();
                }
                app.publish_tag_fields();
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_tags_custom_value_changed(move |index, value| {
                let mut app = a.borrow_mut();
                if let Some(field) = app.tags_custom.get_mut(index as usize) {
                    field.1 = value.to_string();
                }
                app.publish_tag_fields();
            });
    }
    {
        let a = app.clone();
        ui.global::<Actions>().on_tags_remove_custom(move |index| {
            let mut app = a.borrow_mut();
            if (index as usize) < app.tags_custom.len() {
                app.tags_custom.remove(index as usize);
            }
            app.publish_tag_fields();
        });
    }
    {
        let a = app.clone();
        ui.global::<Actions>()
            .on_tags_add_custom_field(move |key, value| {
                let mut app = a.borrow_mut();
                app.tags_custom.push((key.to_string(), value.to_string()));
                app.publish_tag_fields();
            });
    }
}
