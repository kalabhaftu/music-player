use crate::*;



impl App {
    pub(crate) fn publish_appearance(&self) {
        use music_player_core::settings::keys as k;
        let theme = self
            .settings
            .raw(k::THEME)
            .unwrap_or_else(|| "System".into());
        let light = match theme.as_str() {
            "Light" => true,
            "Dark" => false,
            _ => native_io::prefers_light_theme(),
        };
        let accent_mode = self
            .settings
            .raw(k::ACCENT_MODE)
            .unwrap_or_else(|| "Artwork".into());
        let is_v2 = accent_mode == "ArtworkV2";
        let is_solid = accent_mode == "Solid";
        let is_adaptive_v2 = is_v2 || is_solid;
        let transparent = self.settings.bool_or(k::TRANSPARENT_WINDOW, false);
        let immersive_v2_style = self
            .settings
            .raw(k::IMMERSIVE_V2_STYLE)
            .unwrap_or_else(|| "Adaptive".into());
        let manual = (!is_v2 || transparent) && self.settings.bool_or(k::ACCENT_MANUAL, false);
        let manual_hex = self
            .settings
            .raw(k::ACCENT_COLOR)
            .unwrap_or_else(|| "#b7ff2d".into());
        let solid_bg_hex = self
            .settings
            .raw(k::SOLID_BG_COLOR)
            .unwrap_or_else(|| k::DEFAULT_SOLID_BG.into());
        // Keep sampling the current cover while acrylic transparency is on so
        // artwork modes still provide a matching accent. Only apply the full
        // artwork/solid palette to window surfaces when transparency is off.
        let artwork_palette = if is_solid {
            let trimmed = solid_bg_hex.trim().trim_start_matches('#');
            let rgb = if trimmed.len() >= 6 {
                music_player_core::RgbColor {
                    r: u8::from_str_radix(&trimmed[0..2], 16).unwrap_or(0x1E),
                    g: u8::from_str_radix(&trimmed[2..4], 16).unwrap_or(0x24),
                    b: u8::from_str_radix(&trimmed[4..6], 16).unwrap_or(0x2B),
                }
            } else {
                music_player_core::RgbColor { r: 0x1E, g: 0x24, b: 0x2B }
            };
            Some(music_player_core::extract_palette_from_color(rgb))
        } else if accent_mode == "Artwork" || is_v2 {
            self.current
                .as_ref()
                .and_then(|track| track.artwork_path.as_deref())
                .and_then(|path| {
                    if is_v2 {
                        crate::native_io::extract_artwork_palette_v2(Path::new(path))
                    } else {
                        crate::native_io::extract_artwork_palette(Path::new(path))
                    }
                })
        } else {
            None
        };
        let native_accent = if light { "#548c00" } else { "#b7ff2d" };
        let accent_hex = if manual {
            manual_hex
        } else {
            artwork_palette
                .as_ref()
                .map(|palette| palette.accent.hex())
                .unwrap_or_else(|| native_accent.to_string())
        };
        let state = self.ui.global::<State>();
        state.set_theme(ss(theme));
        state.set_light_theme(light);
        state.set_accent_mode(ss(&accent_mode));
        state.set_immersive_v2_style(ss(&immersive_v2_style));
        state.set_immersive_layout(ss(self
            .settings
            .raw(k::IMMERSIVE_LAYOUT)
            .unwrap_or_else(|| "Classic".into())));
        state.set_accent_manual_enabled(manual);
        state.set_accent_manual(parse_hex_color(
            &self
                .settings
                .raw(k::ACCENT_COLOR)
                .unwrap_or_else(|| "#b7ff2d".into()),
        ));
        state.set_solid_bg_color(ss(&solid_bg_hex));
        state.set_solid_bg_color_value(parse_hex_color(&solid_bg_hex));
        let apply_artwork_palette = !transparent && artwork_palette.is_some();
        state.set_artwork_palette(apply_artwork_palette);
        state.set_artwork_palette_v2(is_adaptive_v2 && apply_artwork_palette);
        if let Some(palette) = artwork_palette.as_ref().filter(|_| apply_artwork_palette) {
            state.set_art_background(parse_hex_color(&palette.background.hex()));
            state.set_art_sidebar(parse_hex_color(&palette.sidebar.hex()));
            state.set_art_main(parse_hex_color(&palette.main.hex()));
            state.set_art_panel(parse_hex_color(&palette.panel.hex()));
            state.set_art_raised(parse_hex_color(&palette.raised.hex()));
            state.set_art_hover(parse_hex_color(&palette.hover.hex()));
            state.set_art_control(parse_hex_color(&palette.control.hex()));
            state.set_art_text(parse_hex_color(&palette.text_primary.hex()));
            state.set_art_text_secondary(parse_hex_color(&palette.text_secondary.hex()));
            state.set_art_text_muted(parse_hex_color(&palette.text_muted.hex()));
            state.set_art_is_light(is_adaptive_v2 && palette.is_light);
        } else {
            state.set_art_is_light(false);
        }
        state.set_accent(parse_hex_color(&accent_hex));
        state.set_accent_ink(contrasting_ink(&accent_hex));
        let accent_preset = match accent_hex.to_ascii_lowercase().as_str() {
            "#59d7ff" => "Sky",
            "#a878ff" => "Violet",
            "#ff6e91" => "Rose",
            "#ffb04a" => "Amber",
            _ => "Lime",
        };
        state.set_accent_preset_name(ss(accent_preset));

        let immersive_open = self.ui.global::<State>().get_immersive_player_open();
        let custom_caption = if immersive_open {
            if !transparent && is_adaptive_v2 && immersive_v2_style == "Adaptive" {
                artwork_palette
                    .as_ref()
                    .map(|p| (p.background.r, p.background.g, p.background.b))
                    .or(Some((0x10, 0x11, 0x0f)))
            } else {
                Some((0x10, 0x11, 0x0f))
            }
        } else if accent_mode == "Artwork" || is_adaptive_v2 {
            artwork_palette
                .as_ref()
                .map(|p| (p.sidebar.r, p.sidebar.g, p.sidebar.b))
        } else {
            None
        };
        let effective_light = if is_adaptive_v2 {
            artwork_palette
                .as_ref()
                .map(|p| p.is_light)
                .unwrap_or(light)
        } else {
            light
        };
        let hwnd = self
            .ui
            .window()
            .window_handle()
            .window_handle()
            .ok()
            .and_then(|handle| match handle.as_raw() {
                RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
                _ => None,
            });
        if let Some(hwnd) = hwnd {
            self.sync_titlebar_theme(hwnd, effective_light, custom_caption);
        }
    }

    /// Synchronizes window decorations and maximized state across normal,
    /// mini-player, and immersive modes.
    /// Native decorations are kept aligned with `AppWindow.no-frame`.
    pub(crate) fn sync_window_mode(&self) {
        use slint::winit_030::WinitWindowAccessor;
        if !self.ui.window().has_winit_window() {
            return;
        }
        let state = self.ui.global::<State>();
        let immersive_open = state.get_immersive_player_open();
        let fullscreen = state.get_immersive_fullscreen();
        let mini_player = state.get_mini_player_mode();

        self.ui.window().with_winit_window(|win| {
            if !fullscreen {
                win.set_decorations(!immersive_open && !mini_player);
            }
            state.set_window_maximized(win.is_maximized());
        });
        self.ui.window().request_redraw();
    }

    /// Reapplies the native frame after the mini-player changes window style.
    /// Unlike immersive transitions this must not nudge the restored size.
    pub(crate) fn settle_mini_window_mode(&self) {
        self.sync_window_mode();
        if self.ui.global::<State>().get_immersive_fullscreen() {
            return;
        }
        let hwnd = self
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
        native_io::refresh_window_frame(hwnd, false);
        self.ui.window().request_redraw();
    }

    /// Re-synchronizes Win32 non-client frame and OpenGL surface geometry after
    /// winit processes a decoration or fullscreen transition.
    pub(crate) fn settle_window_mode(&self) {
        self.sync_window_mode();
        if self.ui.global::<State>().get_immersive_fullscreen() {
            return;
        }
        let hwnd = self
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
        native_io::refresh_window_frame(hwnd, true);
        self.ui.window().request_redraw();
    }

}
