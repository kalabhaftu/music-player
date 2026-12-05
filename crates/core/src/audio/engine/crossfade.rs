use super::*;

impl AudioEngine {
    /// Ensures freshly opened DirectSound streams pick up the configured
    /// playback volume once VLC creates the audio output after `play()`.
    pub fn reconcile_start_volume(&mut self) {
        let Some((generation, started_at)) = self.reconcile_start else {
            return;
        };
        if self.crossfade_active
            || generation != self.media_generation
            || started_at.elapsed() > Duration::from_secs(3)
        {
            self.reconcile_start = None;
            return;
        }
        let Some(ref vlc) = self.vlc else {
            self.reconcile_start = None;
            return;
        };
        let Some(ref active) = vlc.active else {
            self.reconcile_start = None;
            return;
        };
        let desired = self.volume as i32;
        unsafe {
            let playing = (vlc.fn_player_is_playing)(active.player) != 0;
            if !playing {
                return;
            }
            let current = (vlc.fn_audio_get_volume)(active.player);
            if current != desired {
                let _ = (vlc.fn_audio_set_volume)(active.player, desired);
            }
            let time = (vlc.fn_player_get_time)(active.player);
            if started_at.elapsed() >= Duration::from_millis(120)
                && time > 0
                && (vlc.fn_audio_get_volume)(active.player) == desired
            {
                self.reconcile_start = None;
            }
        }
    }

    /// Initializes a non-blocking crossfade into `next_path` and returns
    /// `CrossfadeOutcome::InProgress` immediately. Drive it forward every
    /// ~20 ms via `poll_crossfade()`.
    pub fn start_crossfade(&mut self, next_path: &str, fade_ms: u64) -> CrossfadeOutcome {
        self.start_transition(next_path, fade_ms, false)
    }

    /// Prepares a very short edge transition for gapless playback. Unlike a
    /// user-requested crossfade, this also supports adjacent CUE chapters.
    pub fn start_gapless_transition(&mut self, next_path: &str, fade_ms: u64) -> CrossfadeOutcome {
        self.start_transition(next_path, fade_ms, true)
    }

    fn start_transition(
        &mut self,
        next_path: &str,
        fade_ms: u64,
        allow_cue: bool,
    ) -> CrossfadeOutcome {
        if fade_ms == 0
            || self.video_track
            || self.is_video_path(next_path)
            || (!allow_cue
                && (self.cue_range.is_some()
                    || crate::cue::entry_identity(next_path).is_some()))
        {
            return CrossfadeOutcome::Rejected;
        }
        if self.vlc.is_none() || self.current_path.is_none() {
            return CrossfadeOutcome::Rejected;
        }

        self.cancel_crossfade_core();

        let remaining = self.remaining_playback_ms(fade_ms);
        let fade_window = fade_ms.min(remaining);
        if fade_window == 0 {
            return CrossfadeOutcome::Rejected;
        }

        let eq_preset = self.equalizer_preset.clone();
        let eq_bands = self.equalizer_bands;
        let eq_preamp = self.equalizer_preamp;
        {
            let Some(vlc) = self.vlc.as_mut() else {
                return CrossfadeOutcome::Rejected;
            };
            unsafe {
                vlc.spare = None;
                let media = match Self::create_media(vlc, next_path, false) {
                    Ok(media) => media,
                    Err(error) => return CrossfadeOutcome::Failed(error),
                };
                let handle = match Self::create_player_handle(vlc, media) {
                    Some(handle) => handle,
                    None => {
                        (vlc.fn_media_release)(media);
                        return CrossfadeOutcome::Failed(
                            "Failed to create LibVLC media player".into(),
                        );
                    }
                };
                self.media_generation += 1;
                handle
                    .flags
                    .generation
                    .store(self.media_generation, Ordering::SeqCst);
                (vlc.fn_player_stop)(handle.player);
                Self::apply_audio_output(vlc, handle.player, &self.audio_output_device, false);
                let _ = (vlc.fn_audio_set_volume)(handle.player, 0);
                (vlc.fn_player_set_rate)(handle.player, self.playback_rate);
                Self::apply_equalizer_to_player(
                    vlc,
                    &eq_preset,
                    &eq_bands,
                    eq_preamp,
                    handle.player,
                );
                if (vlc.fn_player_play)(handle.player) != 0 {
                    drop(handle);
                    self.crossfade_active = false;
                    return CrossfadeOutcome::Failed(format!(
                        "LibVLC refused to play '{}'.",
                        next_path
                    ));
                }
                vlc.spare = Some(handle);
            }
        }
        self.crossfade_active = true;
        self.crossfade_progress = 0.0;
        self.reconcile_start = None;
        self.crossfade_machine = Some(CrossfadeMachine {
            next_path: next_path.to_string(),
            incoming_start_ms: crate::cue::resolve_entry(next_path)
                .map_or(0, |chapter| chapter.start_ms()),
            requested_fade_ms: fade_ms,
            fade_ms: fade_window,
            started_generation: self.media_generation,
            stage: CrossfadeStage::Opening {
                started_at: Instant::now(),
            },
        });
        CrossfadeOutcome::InProgress
    }

    /// Advances an in-progress non-blocking crossfade by one tick. Returns
    /// `None` while still progressing, or the terminal `CrossfadeOutcome` when done.
    pub fn poll_crossfade(&mut self) -> Option<CrossfadeOutcome> {
        let mut machine = self.crossfade_machine.take()?;
        if !self.crossfade_active {
            return Some(CrossfadeOutcome::Canceled);
        }

        match machine.stage {
            CrossfadeStage::Opening { started_at } => {
                if let Some(ref vlc) = self.vlc {
                    if let Some(ref spare) = vlc.spare {
                        unsafe {
                            let _ = (vlc.fn_audio_set_volume)(spare.player, 0);
                        }
                    }
                }
                let (playing, time, failed) = self.spare_playback_snapshot();
                if playing && time > machine.incoming_start_ms as i64 {
                    let remaining = self.remaining_playback_ms(machine.requested_fade_ms);
                    if remaining > machine.requested_fade_ms + 30 {
                        if let Some(vlc) = self.vlc.as_ref() {
                            if let Some(ref spare) = vlc.spare {
                                unsafe {
                                    (vlc.fn_player_set_pause)(spare.player, 1);
                                    (vlc.fn_player_set_time)(
                                        spare.player,
                                        machine.incoming_start_ms as i64,
                                    );
                                    let _ = (vlc.fn_audio_set_volume)(spare.player, 0);
                                }
                            } else {
                                return Some(CrossfadeOutcome::Canceled);
                            }
                        } else {
                            return Some(CrossfadeOutcome::Canceled);
                        }
                        machine.stage = CrossfadeStage::Holding;
                    } else {
                        machine.fade_ms = if remaining > 0 {
                            machine.requested_fade_ms.min(remaining)
                        } else {
                            machine.requested_fade_ms.min(200)
                        };
                        machine.stage = CrossfadeStage::Ramping {
                            ramp_start: Instant::now(),
                        };
                    }
                    self.crossfade_machine = Some(machine);
                    None
                } else if failed || started_at.elapsed() > Duration::from_secs(5) {
                    self.cancel_crossfade_core();
                    Some(CrossfadeOutcome::Failed(
                        "The incoming crossfade track did not become ready.".into(),
                    ))
                } else {
                    self.crossfade_machine = Some(machine);
                    None
                }
            }
            CrossfadeStage::Holding => {
                if let Some(ref vlc) = self.vlc {
                    if let Some(ref spare) = vlc.spare {
                        unsafe {
                            let _ = (vlc.fn_audio_set_volume)(spare.player, 0);
                        }
                    }
                }
                let remaining = self.remaining_playback_ms(machine.requested_fade_ms);
                // Pre-unpause ~500ms before the ramp window so LibVLC/DirectSound
                // refills buffers silently before audible fade-in begins.
                if remaining <= machine.requested_fade_ms + 500 {
                    if let Some(vlc) = self.vlc.as_ref() {
                        if let Some(ref spare) = vlc.spare {
                            unsafe {
                                let _ = (vlc.fn_audio_set_volume)(spare.player, 0);
                                (vlc.fn_player_set_pause)(spare.player, 0);
                            }
                        } else {
                            return Some(CrossfadeOutcome::Canceled);
                        }
                    } else {
                        return Some(CrossfadeOutcome::Canceled);
                    }
                    machine.stage = CrossfadeStage::Resuming {
                        resumed_at: Instant::now(),
                    };
                }
                self.crossfade_machine = Some(machine);
                None
            }
            CrossfadeStage::Resuming { resumed_at } => {
                if let Some(ref vlc) = self.vlc {
                    if let Some(ref spare) = vlc.spare {
                        unsafe {
                            let _ = (vlc.fn_audio_set_volume)(spare.player, 0);
                        }
                    }
                }
                let (playing, time, failed) = self.spare_playback_snapshot();
                if playing && time > machine.incoming_start_ms as i64 {
                    let remaining = self.remaining_playback_ms(machine.requested_fade_ms);
                    if remaining <= machine.requested_fade_ms {
                        machine.fade_ms = if remaining > 0 {
                            machine.requested_fade_ms.min(remaining)
                        } else {
                            machine.requested_fade_ms.min(200)
                        };
                        machine.stage = CrossfadeStage::Ramping {
                            ramp_start: Instant::now(),
                        };
                    }
                    self.crossfade_machine = Some(machine);
                    None
                } else if failed || resumed_at.elapsed() > Duration::from_secs(3) {
                    self.cancel_crossfade_core();
                    Some(CrossfadeOutcome::Failed(
                        "The prepared crossfade track did not resume.".into(),
                    ))
                } else {
                    self.crossfade_machine = Some(machine);
                    None
                }
            }
            CrossfadeStage::Ramping { ramp_start } => {
                let elapsed = ramp_start.elapsed().as_secs_f64() * 1000.0;
                self.crossfade_progress = if machine.fade_ms > 0 {
                    (elapsed / machine.fade_ms as f64).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                self.apply_crossfade_volume_core();
                if self.crossfade_progress < 1.0 {
                    self.crossfade_machine = Some(machine);
                    return None;
                }

                let Some(ref mut vlc) = self.vlc else {
                    return Some(CrossfadeOutcome::Canceled);
                };
                let Some(spare) = vlc.spare.take() else {
                    return Some(CrossfadeOutcome::Canceled);
                };
                let Some(active) = vlc.active.take() else {
                    vlc.spare = Some(spare);
                    return Some(CrossfadeOutcome::Canceled);
                };
                unsafe {
                    (vlc.fn_player_stop)(active.player);
                }
                drop(active);
                unsafe {
                    let _ = (vlc.fn_audio_set_volume)(spare.player, self.volume as i32);
                }
                spare.flags.end_reached.store(false, Ordering::SeqCst);
                vlc.active = Some(spare);

                self.current_path = Some(machine.next_path);
                self.cue_range = self
                    .current_path
                    .as_deref()
                    .and_then(crate::cue::resolve_entry)
                    .map(|chapter| (chapter.start_ms(), chapter.end_ms()));
                self.crossfade_committed_generation = machine.started_generation as i64;
                self.crossfade_active = false;
                self.crossfade_progress = 0.0;
                self.status = PlaybackStatus::Playing;
                self.reconcile_start = Some((machine.started_generation, Instant::now()));
                Some(CrossfadeOutcome::Committed)
            }
        }
    }

    /// Blocking convenience wrapper around `start_crossfade` + `poll_crossfade`
    /// preserved for headless callers and synchronous tests.
    pub fn begin_crossfade(&mut self, next_path: &str, fade_ms: u64) -> CrossfadeOutcome {
        match self.start_crossfade(next_path, fade_ms) {
            CrossfadeOutcome::InProgress => loop {
                std::thread::sleep(Duration::from_millis(20));
                if let Some(outcome) = self.poll_crossfade() {
                    return outcome;
                }
            },
            other => other,
        }
    }

    /// Polls the spare player without touching Rust-owned state transitions:
    /// (is_playing, time_ms, entered terminal error/ended state).
    fn spare_playback_snapshot(&self) -> (bool, i64, bool) {
        let Some(ref vlc) = self.vlc else {
            return (false, 0, true);
        };
        let Some(ref spare) = vlc.spare else {
            return (false, 0, true);
        };
        unsafe {
            let playing = (vlc.fn_player_is_playing)(spare.player) != 0;
            let time = (vlc.fn_player_get_time)(spare.player);
            let state = (vlc.fn_player_get_state)(spare.player);
            (
                playing,
                time,
                state == vlc_state::ERROR || state == vlc_state::ENDED,
            )
        }
    }

    fn remaining_playback_ms(&self, fallback_ms: u64) -> u64 {
        let Some(ref vlc) = self.vlc else {
            return fallback_ms;
        };
        let Some(ref active) = vlc.active else {
            return fallback_ms;
        };
        unsafe {
            // LibVLC can reset Time to zero after the outgoing stream ends;
            // treat Ended/Error as an empty tail so a prepared incoming player
            // is never held paused while the tail suddenly looks full again.
            let state = (vlc.fn_player_get_state)(active.player);
            if state == vlc_state::ENDED || state == vlc_state::ERROR {
                return 0;
            }
            let time = (vlc.fn_player_get_time)(active.player).max(0) as u64;
            if let Some((_, Some(end))) = self.cue_range {
                return end.saturating_sub(time);
            }
            let length = (vlc.fn_player_get_length)(active.player);
            if length > 0 {
                return (length as u64).saturating_sub(time);
            }
        }
        fallback_ms
    }

    /// Port of `CancelCrossfadeCore`: stops the spare, restores the active
    /// volume, rebinds the active flags to the current generation, and
    /// re-queues a synthetic end event when the outgoing player had ended.
    pub fn cancel_crossfade(&mut self) {
        self.cancel_crossfade_core();
    }

    pub(super) fn cancel_crossfade_core(&mut self) {
        let fade_was_active = self.crossfade_active;
        self.crossfade_active = false;
        self.crossfade_progress = 0.0;
        self.crossfade_machine = None;

        let Some(ref mut vlc) = self.vlc else { return };
        let generation = self.media_generation;
        let volume = self.volume;

        unsafe {
            if let Some(spare) = vlc.spare.take() {
                if !spare.player.is_null() {
                    (vlc.fn_player_stop)(spare.player);
                    let _ = (vlc.fn_audio_set_volume)(spare.player, 0);
                }
                drop(spare);
            }
            // A canceled/failed fade keeps the outgoing media alive. Its
            // eventual end/error belongs to the current generation again.
            if fade_was_active {
                if let Some(ref active) = vlc.active {
                    active.flags.generation.store(generation, Ordering::SeqCst);
                    if Self::player_state_is(vlc, active.player, vlc_state::ENDED) {
                        // Its native end may have arrived while the fade
                        // suppressed it.
                        active.flags.end_reached.store(true, Ordering::SeqCst);
                    }
                }
            }
            if let Some(ref active) = vlc.active {
                let _ = (vlc.fn_audio_set_volume)(active.player, volume as i32);
            }
        }
    }

    fn player_state_is(vlc: &VlcContext, player: *mut c_void, expected: i32) -> bool {
        if player.is_null() {
            return false;
        }
        unsafe { (vlc.fn_player_get_state)(player) == expected }
    }

    pub(super) fn apply_crossfade_volume_core(&mut self) {
        let Some(ref vlc) = self.vlc else { return };
        let progress = if self.crossfade_active {
            self.crossfade_progress
        } else {
            0.0
        };
        let (outgoing, incoming) = crossfade_volumes(self.volume, progress);
        unsafe {
            if let Some(ref active) = vlc.active {
                let _ = (vlc.fn_audio_set_volume)(active.player, outgoing as i32);
            }
            if let Some(ref spare) = vlc.spare {
                let _ = (vlc.fn_audio_set_volume)(spare.player, incoming as i32);
            }
        }
    }

}
