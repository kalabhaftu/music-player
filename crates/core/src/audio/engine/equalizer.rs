use super::*;

impl AudioEngine {
    pub fn built_in_preset_names(&self) -> Vec<String> {
        let mut names: Vec<String> = crate::audio::equalizer::canonical_preset_names()
            .iter()
            .map(|s| s.to_string())
            .collect();
        if let Some(ref vlc) = self.vlc {
            unsafe {
                let count = (vlc.fn_equalizer_preset_count)();
                for index in 0..count {
                    let name_ptr = (vlc.fn_equalizer_preset_name)(index);
                    if !name_ptr.is_null() {
                        let name = CStr::from_ptr(name_ptr).to_string_lossy().into_owned();
                        if !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                            names.push(name);
                        }
                    }
                }
            }
        }
        names
    }

    /// Returns `(bands, preamp)` for a built-in preset name: prefers canonical
    /// overrides if defined (using neutral 12.0412 preamp), otherwise queries
    /// LibVLC's built-in equalizer preset at its matching index.
    pub fn preset_curve(&self, preset_name: &str) -> Option<([f32; 10], f32)> {
        if let Some(gains) = crate::audio::equalizer::canonical_preset_by_name(preset_name) {
            let preamp = self
                .vlc
                .as_ref()
                .and_then(|vlc| unsafe { Self::exact_vlc_preset_preamp(vlc, preset_name) })
                .unwrap_or(NEUTRAL_EQUALIZER_PREAMP);
            return Some((gains, preamp));
        }
        let vlc = self.vlc.as_ref()?;
        let index = Self::find_vlc_preset_index(vlc, preset_name)?;
        unsafe {
            let eq = (vlc.fn_equalizer_new_from_preset)(index);
            if eq.is_null() {
                return None;
            }
            let preamp = (vlc.fn_equalizer_get_preamp)(eq);
            let mut bands = [0.0f32; 10];
            let count = (vlc.fn_equalizer_band_count)().min(10);
            for i in 0..count {
                let raw = (vlc.fn_equalizer_get_amp)(eq, i);
                let rounded = (raw * 10.0).round() / 10.0;
                bands[i as usize] = if rounded == 0.0 { 0.0 } else { rounded };
            }
            (vlc.fn_equalizer_release)(eq);
            let rounded_preamp = (preamp * 10000.0).round() / 10000.0;
            Some((bands, rounded_preamp))
        }
    }

    unsafe fn exact_vlc_preset_preamp(vlc: &VlcContext, preset_name: &str) -> Option<f32> {
        let index = Self::find_vlc_preset_index(vlc, preset_name)?;
        let eq = (vlc.fn_equalizer_new_from_preset)(index);
        if eq.is_null() {
            return None;
        }
        let preamp = (vlc.fn_equalizer_get_preamp)(eq);
        (vlc.fn_equalizer_release)(eq);
        Some(preamp)
    }

    fn find_vlc_preset_index(vlc: &VlcContext, preset_name: &str) -> Option<u32> {
        let count = unsafe { (vlc.fn_equalizer_preset_count)() };
        for index in 0..count {
            let name_ptr = unsafe { (vlc.fn_equalizer_preset_name)(index) };
            if name_ptr.is_null() {
                continue;
            }
            let name = unsafe { CStr::from_ptr(name_ptr).to_string_lossy() };
            if name.eq_ignore_ascii_case(preset_name) {
                return Some(index);
            }
        }
        None
    }

    /// Port of `PlaybackService.EqualizerBands` semantics, as raw
    /// frequencies in Hz for the ten VLC equalizer bands.
    pub fn preset_band_frequencies(&self) -> [f32; 10] {
        let Some(ref vlc) = self.vlc else {
            return [
                EQUALIZER_BANDS[0] as f32,
                EQUALIZER_BANDS[1] as f32,
                EQUALIZER_BANDS[2] as f32,
                EQUALIZER_BANDS[3] as f32,
                EQUALIZER_BANDS[4] as f32,
                EQUALIZER_BANDS[5] as f32,
                EQUALIZER_BANDS[6] as f32,
                EQUALIZER_BANDS[7] as f32,
                EQUALIZER_BANDS[8] as f32,
                EQUALIZER_BANDS[9] as f32,
            ];
        };
        unsafe {
            let band_count = (vlc.fn_equalizer_band_count)();
            let mut frequencies = [0.0f32; 10];
            for (index, frequency) in frequencies.iter_mut().enumerate() {
                if (index as u32) < band_count {
                    *frequency = (vlc.fn_equalizer_band_frequency)(index as u32);
                }
            }
            frequencies
        }
    }

    /// Port of `PlaybackService.ApplyEqualizer`.
    ///
    /// A named preset selects one of VLC's built-in curves; explicit bands
    /// override per-band gains. `None`/`None` attaches a neutral equalizer so
    /// later curve changes update coefficients without rebuilding the audio
    /// pipeline. The settings are remembered for future players.
    pub fn apply_equalizer(
        &mut self,
        preset_name: Option<&str>,
        bands: Option<[f32; 10]>,
        preamp: f32,
    ) {
        self.equalizer_preset = preset_name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        let canonical_bands = preset_name.and_then(crate::audio::equalizer::canonical_preset_by_name);
        self.equalizer_bands = bands.or(canonical_bands);
        if self.equalizer_preset.is_some() {
            self.equalizer_preamp = if preamp.is_finite() {
                preamp.clamp(-EQUALIZER_PREAMP_LIMIT, EQUALIZER_PREAMP_LIMIT)
            } else {
                NEUTRAL_EQUALIZER_PREAMP
            };
        } else if preamp.is_finite() {
            self.equalizer_preamp = preamp.clamp(-EQUALIZER_PREAMP_LIMIT, EQUALIZER_PREAMP_LIMIT);
        } else if bands.is_none() {
            self.equalizer_preamp = NEUTRAL_EQUALIZER_PREAMP;
        }

        let Some(ref vlc) = self.vlc else { return };
        let preset = self.equalizer_preset.clone();
        let preamp = self.equalizer_preamp;
        if let Some(ref active) = vlc.active {
            Self::apply_equalizer_to_player(
                vlc,
                &preset,
                &self.equalizer_bands,
                preamp,
                active.player,
            );
        }
        if let Some(ref spare) = vlc.spare {
            Self::apply_equalizer_to_player(
                vlc,
                &preset,
                &self.equalizer_bands,
                preamp,
                spare.player,
            );
        }
    }

    /// Sets the equalizer preamp in real time (-20 dB to +20 dB).
    pub fn set_equalizer_preamp(&mut self, preamp: f32) {
        if preamp.is_finite() {
            self.equalizer_preamp = preamp.clamp(-EQUALIZER_PREAMP_LIMIT, EQUALIZER_PREAMP_LIMIT);
        } else {
            self.equalizer_preamp = NEUTRAL_EQUALIZER_PREAMP;
        }
        let Some(ref vlc) = self.vlc else { return };
        let preset = self.equalizer_preset.clone();
        let preamp = self.equalizer_preamp;
        if let Some(ref active) = vlc.active {
            Self::apply_equalizer_to_player(
                vlc,
                &preset,
                &self.equalizer_bands,
                preamp,
                active.player,
            );
        }
        if let Some(ref spare) = vlc.spare {
            Self::apply_equalizer_to_player(
                vlc,
                &preset,
                &self.equalizer_bands,
                preamp,
                spare.player,
            );
        }
    }

    /// Sets an individual equalizer band gain in real time (-20 dB to +20 dB).
    pub fn set_equalizer_band(&mut self, band_index: usize, gain_db: f32) {
        if band_index >= 10 {
            return;
        }
        let mut bands = self.equalizer_bands.unwrap_or([0.0; 10]);
        bands[band_index] = gain_db.clamp(-EQUALIZER_PREAMP_LIMIT, EQUALIZER_PREAMP_LIMIT);
        self.equalizer_bands = Some(bands);

        let Some(ref vlc) = self.vlc else { return };
        let preset = self.equalizer_preset.clone();
        let preamp = self.equalizer_preamp;
        if let Some(ref active) = vlc.active {
            Self::apply_equalizer_to_player(
                vlc,
                &preset,
                &self.equalizer_bands,
                preamp,
                active.player,
            );
        }
        if let Some(ref spare) = vlc.spare {
            Self::apply_equalizer_to_player(
                vlc,
                &preset,
                &self.equalizer_bands,
                preamp,
                spare.player,
            );
        }
    }

    /// Port of `ApplyEqualizerCore`: always attach an equalizer, even a
    /// neutral one, so the filter exists from stream creation.
    pub(super) fn apply_equalizer_to_player(
        vlc: &VlcContext,
        preset: &Option<String>,
        bands: &Option<[f32; 10]>,
        preamp: f32,
        player: *mut c_void,
    ) {
        if player.is_null() {
            return;
        }
        unsafe {
            let equalizer = match preset {
                Some(preset_name) => {
                    let count = (vlc.fn_equalizer_preset_count)();
                    if count == 0 {
                        (vlc.fn_equalizer_new)()
                    } else {
                        let index =
                            Self::preset_index(vlc, preset_name).min(count.saturating_sub(1));
                        (vlc.fn_equalizer_new_from_preset)(index)
                    }
                }
                None => (vlc.fn_equalizer_new)(),
            };
            if equalizer.is_null() {
                return;
            }
            if let Some(bands) = bands {
                let band_count = (vlc.fn_equalizer_band_count)();
                for (index, gain) in bands.iter().enumerate() {
                    if (index as u32) < band_count {
                        (vlc.fn_equalizer_set_amp)(
                            equalizer,
                            gain.clamp(-EQUALIZER_PREAMP_LIMIT, EQUALIZER_PREAMP_LIMIT),
                            index as u32,
                        );
                    }
                }
            }
            (vlc.fn_equalizer_set_preamp)(
                equalizer,
                preamp.clamp(-EQUALIZER_PREAMP_LIMIT, EQUALIZER_PREAMP_LIMIT),
            );
            (vlc.fn_player_set_equalizer)(player, equalizer);
            (vlc.fn_equalizer_release)(equalizer);
        }
    }

    /// Port of `PresetIndex`: case-insensitive match, falling back to 0.
    fn preset_index(vlc: &VlcContext, preset_name: &str) -> u32 {
        let count = unsafe { (vlc.fn_equalizer_preset_count)() };
        for index in 0..count {
            let name_ptr = unsafe { (vlc.fn_equalizer_preset_name)(index) };
            if name_ptr.is_null() {
                continue;
            }
            let name = unsafe { CStr::from_ptr(name_ptr).to_string_lossy() };
            if name.eq_ignore_ascii_case(preset_name) {
                return index;
            }
        }
        0
    }

    // ------------------------------------------------------------------
    // Crossfade
    // ------------------------------------------------------------------

}
