# Music Player Design System (Rust + Slint)

This document defines the exact visual tokens, layout geometry, and interaction rules implemented by the primary **Rust + Slint** desktop application (`crates/app/ui/`).

> All UI changes under `crates/app/ui/` must follow these tokens and patterns rather than introducing hardcoded colors or ad-hoc spacing.

---

## 1. Color & Theme System (`Palette` in `crates/app/ui/widgets.slint`)

All surfaces and text colors resolve dynamically through `Palette` based on:
- **Dark mode (default)**
- **Light mode** (`State.light-theme`)
- **Album artwork** (`State.artwork-palette` + `State.art-*`), and **Album artwork v2** (`State.artwork-palette-v2` + `State.art-*`)
- **Optional window transparency** (`State.transparent-window`, `Palette.background-opacity`)

### Core Surface & Text Tokens

| Token | Dark (Default) | Light (`State.light-theme`) | Artwork-Adaptive (`State.artwork-palette`) |
| :--- | :--- | :--- | :--- |
| `Palette.canvas` | `#070807` | `#f0f2ef` | `State.art-background` |
| `Palette.surface` | `#090a09` | `#e7eae6` | `State.art-sidebar` |
| `Palette.main` | `#090a09` | `#f0f2ef` | `State.art-main` |
| `Palette.panel` | `#0e100f` | `#e7eae6` | `State.art-panel` |
| `Palette.panel-2` | `#131614` | `#dfe3de` | `State.art-panel` |
| `Palette.panel-3` | `#181b19` | `#d4d9d3` | `State.art-raised` |
| `Palette.raised` | `#171917` | `#e3e6e2` | `State.art-raised` |
| `Palette.hover` | `#212421` | `#d9ded8` | `State.art-hover` |
| `Palette.control` | `#242724` | `#dfe3de` | `State.art-control` |
| `Palette.row-hover` | `#131613` | `#e5e8e4` | `State.art-hover` |
| `Palette.text` | `#f7f8f6` | `#191d19` | `#f7f6f2` |
| `Palette.text-strong` | `#f2f4f1` | `#191d19` | `#f7f6f2` |
| `Palette.text-subtle` | `#cdd2cc` | `#343b34` | `#e0dfd8` |
| `Palette.muted` | `#a0a79f` | `#545c54` | `#d1d0c9` |
| `Palette.muted-2` | `#717970` | `#747c74` | `#aaa9a2` |
| `Palette.icon-muted` | `#939a93` | `#727a72` | `#939a93` |
| `Palette.disabled` | `#3a403a` | `#aab2aa` | `#3a403a` |
| `Palette.border` | `#ffffff18` | `#12191224` | `#ffffff18` |
| `Palette.border-soft` | `#ffffff0f` | `#12191216` | `#ffffff0f` |
| `Palette.border-hover` | `#ffffff2a` | `#12191234` | `#ffffff2a` |

### Album artwork v2 and immersive player

The Appearance settings offer Lime, Album artwork, and Album artwork v2. V2 derives background, primary and secondary colors from the current cover; `art-is-light` selects contrast behavior independently of the system theme. Primary and secondary colors feed text and controls, and the muted token is an additional contrast-solved shade. V2 derives borders and overlays from the primary text color at 18%, 10%, 32%, 8%, and 14% opacity for border, soft border, hover border, overlay, and strong overlay respectively. The table above lists the original artwork mode; in v2, text, subtle text, muted text, and muted icons use `art-text`, `art-text-secondary`, or `art-text-muted` as defined in `Palette`.

The v2 immersive player offers **Adaptive colors** (solid artwork-derived background and foreground) and **Blurred artwork** (the existing dark backdrop). V2 disables manual accent overrides; a separate custom selection color remains available. Missing artwork falls back to the selected non-artwork theme. The main surfaces use the artwork background and lightness-shifted sidebar, panels, hover, and control colors.

When transparency is enabled, canvas, sidebar and main use `1 - window-transparency / 100` opacity; popups stay at least 90% opaque. Raised, hover, control, and secondary panel surfaces use the translucent variants in `widgets.slint`.

### Accent & Selection

- **Default Accent:** `State.accent` = `#b7ff2d` with `State.accent-ink` = `#101210` (adjusted dynamically when `artwork-palette` is active to maintain readable contrast).
- **Selection:** `Palette.selection` uses `State.selection-color-value` when `State.selection-color-mode == "Custom"`, otherwise falls back to `State.accent`.

### Fallback Artwork Gradients (`Palette.ga / gb / badge`, indices `1..10`)

When artwork is missing, player surfaces use the Music Player headphones fallback; compact list/group badges can use the 10 muted dark gradient pairs from `Palette.ga(i)` -> `Palette.gb(i)` (e.g., `#1b1d26` -> `#3b4358`, `#162124` -> `#30494e`, `#251b1d` -> `#4e373c`), and `Palette.badge(i)` provides the middle stop for compact row thumbnails. Fallback art is purely visual and never written as library metadata.

---

## 2. Window & Layout Geometry

- **Main Window (`AppWindow` in `crates/app/ui/appwindow.slint`):**
  - Preferred size: `1280px × 800px`; minimum size: `720px × 500px`. Saved normal sizes are logical pixels; saved screen positions are restored within the nearest work area, and legacy placements are centered once during migration. The mini player defaults to `320px × 360px` and saves its own logical size and screen position.
  - Standard native OS frame in normal browsing; frameless (`no-frame: true`) with custom `FramelessWindowChrome` only when `State.immersive-player-open` is active.
  - On ultrawide windows, the library view is centered in a `1680px` maximum content area. Grid views add columns as space grows instead of stretching cards; immersive content keeps its own narrower `1440px` cap.
- **Left Navigation Rail (`shell/sidebar.slint`):**
  - `NavEntryRow`: `38px` item height (`65px` when preceded by a `27px` section header), `8px` border radius, `12px` horizontal padding, `13px` icon-to-label spacing.
  - Section headers: `10px`, weight `700`, `letter-spacing: 1.1px`, `Palette.muted-2`.
- **Bottom Player Bar (`shell/player_bar.slint`):**
  - Fixed `88px` height with a `1px` `Palette.border` top hairline.
  - Centered transport column: `clamp(240px, State.window-width * 0.38 * 1px, 480px)`; secondary controls (such as Shuffle) yield gracefully at `window-width <= 650px`.
  - Seek bars use the `Standard` style by default. The optional `Wave` style draws a flowing played segment into a circular thumb while keeping the unplayed track straight; it applies to the main, mini, and immersive playback seek bars, not settings sliders.
  - The A–B loop button is visible by default, can be hidden in Playback settings, and also yields automatically when the player bar is narrow.
- **Right Contextual Panel (`shell/right_panel.slint`):**
  - Hosts **Queue** (`QueueRow`: `52px` height, `6px` radius) and **Track Info** (`InfoRow`: `34px` height, `9px` label / `11px` value).
- **Content Grid Spacing:**
  - `Palette.card-gap(browse-width)` = `clamp(browse-width * 0.05px, 10px, 20px)`.
- **Page status:**
  - Keep headings and controls at the top while data loads, arrives, or fails. Use the shared `EmptyState` below them with a short title, a next step when needed, and existing theme tokens.
  - Show an empty result after the current query succeeds. Avoid displaying a zero count while waiting, and keep header geometry fixed as counts and status text change. Active scans and query errors need their own messages.
- **Embedded Video Host (`video_window.slint` + `video_window.rs`):**
  - Video controls and the LibVLC render surface are hosted as native child windows inside the main player window. Playback does not open a second visible top-level window. The host provides speed, subtitle, repeat, snapshot, and fullscreen (`F11` / `Esc`) controls.

---

## 3. Motion, Tooltips & Accessibility

- **Motion levels:** `Off` resolves decorative motion to `0ms`; `Subtle` is the default (`100ms` fast, `150ms` navigation, `180ms` slow); `Expressive` remains restrained (`140ms` fast, `220ms` navigation, `240ms` slow). Expressive may add a few pixels of travel, but transitions should not feel delayed.
- **Future motion work:** Use `Palette.motion-fast`, `Palette.motion-nav`, or `Palette.motion-slow` for every decorative transition. Do not add fixed animation durations or create a second timing system. Keep movement short, use ease-out for entrances and panel changes, and leave frequently changing playback values and word-timed lyric updates tied to their source timing. For conditionally mounted UI, stage its initial state for one frame before animating in; retain exiting overlays only for the selected token duration. Always check Off, Subtle, and Expressive on the affected surface, including narrow layouts, and confirm Off remains immediate.
- **Tooltips:** `DelayedTooltip` uses a `500ms` hover delay (`widgets.slint`) and cancels immediately on press.
- **Keyboard Navigation:** Global `FocusScope` in `AppWindow` handles `Space`, `Ctrl+K` (search), `F11` (fullscreen), `F1` / `?` (Help & Shortcuts modal), `Esc` (dismiss context menu -> modal -> restore maximized lyrics -> immersive player -> fullscreen -> scan drawer), plus arrow-key seeking/volume and `M`/`S`/`R`/`L`/`I`.
- **Error & Empty States:** Missing files, empty libraries, scan errors, empty queues, and unavailable audio endpoints render inline actionable states within the active view.

## 4. Track conversion

Track context menus offer conversion to FLAC, MP3, WAV, and Opus. The native file dialogs choose FFmpeg when it is not available beside the app or on PATH, then choose an output file. Conversion runs in the background and reports the result through the existing notice system. Outputs must have a new name; the converter does not overwrite files.

Dragging supported files, folders, CUE sheets, or M3U playlists over the window replaces the normal content with two full-height targets: **Play now** and **Add to queue**. The active half uses `Palette.selection`; all other colors and geometry use existing palette tokens. Queue drops use the persisted Playback setting (**Play next** by default or **End of queue**).

## 5. Library and immersive listening

Albums are presented in Albums, EPs, Singles, and Unknown sections using recognized release-type tags. Genre cards use stable genre-family icons over the existing card gradients, with deterministic icon assignment for uncommon genre names. The Songs toolbar exposes a compact column chooser using the same persistent settings as Layout. Track action menus pair their existing commands with icons and keep their scrollable, keyboard-dismissable overlay.

Appearance settings select either the classic immersive layout or V2 independently from the artwork background setting. The wide V2 layout places artwork, seek bar, and centered metadata at left with larger, left-aligned lyrics at right; narrow layouts use the compact stacked arrangement. The lyrics pane has an **Expand lyrics** control that switches to a focused full-width lyric view with cover and track details in its header. A **Player** control returns to the player view; the inward-corners icon or `Esc` restores the split lyrics panel. The top-right outward-corners control still toggles window fullscreen independently. Both layouts keep one active line crisp and soften surrounding timed lines as focus moves.

The lyrics three-dot menu groups **Find lyrics**, **Edit lyrics**, provider choice, and display style. Provider and style choices in this menu apply only until the lyrics view closes; reopening uses the persisted Playback defaults. Changing the Playback default provider refreshes the current track immediately. Automatic lookup tries the chosen provider first and then available fallback sources. Transient HTTPS failures retry on a background worker; failed active-track and upcoming-queue lookups retry with increasing backoff. Session-only provider results stay in memory and do not replace the saved provider's lyrics cache. Word-by-word highlighting uses enhanced LRC word timing, with line timing used for other lyrics. The optional lyrics.ovh provider is disclosed in Playback settings and is disabled by default.

When lyrics are untimed, the lyrics pane advances slowly while playback runs and pauses when the listener scrolls manually; the resume control restarts the gradual scroll. The share action enters line-selection mode, previews the selected-line count, and renders a local 4:5 PNG using the current track artwork and accent. Switching tracks clears the share selection. Saving an LRC offset rewrites one canonical offset header while keeping enhanced word timing intact. Provider ranking prefers explicit results across sources and falls back to censored matches only when no explicit result is available.

The **Find lyrics** dialog has its own provider selector, initialized from the active lyrics provider each time it opens. LRCLIB can show a list of line-synced/plain results; other catalogs can return a best match with enhanced per-word timing. Result badges distinguish **WORD SYNC**, **LINE SYNC**, and **PLAIN**, so the user can see which formats support word highlighting before saving. A provider that only publishes line timings cannot be converted into real word timings by the player.

The Settings page uses dedicated sections for folders and file formats, layout, playback, and system controls. Navigation can be expanded, icon-only, or hidden. A separate compact player keeps playback controls visible in an always-on-top window.

Navigation motion is Off, Subtle, or Expressive. Subtle is the default; it uses quick feedback and short navigation transitions. Expressive adds a small amount of travel while keeping transitions under 240 ms. Off removes decorative transitions for immediate changes. The same preference controls route changes, panels, buttons, menus, dialogs, notices, lyrics layout changes, and immersive-player entry and exit.

Smart playlists have a rule editor for matching all or any rules, sorting and an optional limit. Listening Stats is a local, all-time dashboard with an artwork-led most-played track, play/time/track totals, playable track and artist/genre rankings, and recent history with cover thumbnails. The history list shows the latest 100 plays; date filters and activity charts are not offered until the core query provides period-aware aggregates. Duplicate review shows comparable copies and their audio and metadata details. Playback settings provide individual lyrics provider choices and a combined Lokal provider mode.

## 6. Local diagnostics

The log folder is `%LOCALAPPDATA%\MusicPlayer\Logs`. Daily entries include UTC time, severity, subsystem, and worker thread identity, and retain contextual error details for lyrics networking, library scans, playback, settings exports, and other failed operations. HTTPS lyrics requests log service host and status without writing search queries or response bodies; transient network errors include retry attempts, and exhausted failures retain the Windows transport error code. The log exporter returns filesystem/ZIP errors to the UI instead of producing an empty archive. Unhandled crashes write a location, thread, message, and captured backtrace to `crash.log`; failures to write logs are also reported to stderr and a fallback logger file where possible.

### Playback and lyric motion

The Wave seek bar draws repeated strips of the vector curve only along played progress. Keep phase changes on the strip position and reserve curve geometry changes for the amplitude transition. A moving strip stays vector drawn so the renderer can place it between pixels. The covered main player bar stops its wave and visualizer animations when immersive playback opens. The existing UI clock also suspends decorative playback motion and fast word-timing updates while the main window is hidden or minimized.

Untimed lyrics scroll by moving the viewport over fixed rows. Keep text metrics stable while scrolling and cache the untimed rows so their glyphs move together. Manual scrolling pauses automatic movement until the user resumes it.

### Lyric search and destructive actions

Keep lyric results left aligned with a reserved trailing timing badge. Clip long titles and details to one line each, and show the full value on hover when it is clipped. While a search runs, disable Search and show its progress once in the results area.

Destructive buttons and menu items use the active palette. Stronger borders or label weight can distinguish them, while the verb and confirmation communicate what the action removes. Error and availability indicators retain their status colors.


### Lyrics editing and discovery

- Keep the current line number, playback, stamp, and timing controls together. Stamping advances to the next non-empty line. Nudging stays on the selected line. Shifting later lines is opt-in.
- Keep the focused lyric native and sharp. Reuse bounded alpha masks for visible inactive lines only. Preserve native text when a font, script, or wrap cannot be rendered safely.
- Home recommendations use listening history on the device. Hide empty sections. Keep user-authored queue and playlist repetitions intact when filtering automatic lists.

### Immersive focus and Home mixes

- The Lyrics page is always sharp. In immersive views the same blur policy covers the lead, backing vocals, translation and romanization. Clear hovered, selected, active and untimed text immediately. Keep blur patterns independent of opacity.
- Use filled surfaces for buttons, switches and closed selectors. Preserve focus, selection and input boundaries.
- Show playable mixes before shortcuts. Reuse bounded discovery results, vary the order daily, and omit mixes without enough eligible songs.
- The Artists page can group every credited performer or one primary artist. Prefer the album-artist tag, fall back to the leading artist credit, and never rewrite track metadata. Persist this browse preference locally and keep artist counts and detail pages in the selected mode.
