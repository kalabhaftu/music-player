use std::path::Path;
#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetDiskFreeSpaceExW(
        lpDirectoryName: *const u16,
        lpFreeBytesAvailableToCaller: *mut u64,
        lpTotalNumberOfBytes: *mut u64,
        lpTotalNumberOfFreeBytes: *mut u64,
    ) -> i32;
}

pub fn save_window_placement(hwnd: isize, store: &music_player_core::LibraryStore) {
    #[cfg(not(windows))]
    let _ = store;
    if hwnd == 0 {
        return;
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsZoomed};
        if IsIconic(hwnd as _) != 0 {
            return;
        }
        let maximized = IsZoomed(hwnd as _) != 0;
        let _ = store.set_setting(
            "window-maximized",
            if maximized { "true" } else { "false" },
        );
        let _ = store.set_setting("window-placement-version", "2");
        if !maximized {
            let mut rect: RECT = std::mem::zeroed();
            if GetWindowRect(hwnd as _, &mut rect) != 0 {
                // Size is stored in logical pixels by the Slint resize callback.
                // Keep only screen position here; Win32 placement rectangles
                // are workspace-relative and physical-size based.
                let _ = store.set_setting("window-pos-x", &rect.left.to_string());
                let _ = store.set_setting("window-pos-y", &rect.top.to_string());
            }
        }
    }
}

#[cfg(windows)]
unsafe fn fit_window_rect_to_nearest_monitor(
    rect: &windows_sys::Win32::Foundation::RECT,
    min_width: i32,
    min_height: i32,
    max_width: i32,
    max_height: i32,
) -> Option<windows_sys::Win32::Foundation::RECT> {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };

    let monitor = MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST);
    if monitor.is_null() {
        return None;
    }

    let mut info: MONITORINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return None;
    }

    let area = info.rcWork;
    let available_width = area.right.saturating_sub(area.left).max(1);
    let available_height = area.bottom.saturating_sub(area.top).max(1);
    let max_width = max_width.max(1).min(available_width);
    let max_height = max_height.max(1).min(available_height);
    let min_width = min_width.max(1).min(max_width);
    let min_height = min_height.max(1).min(max_height);
    let width = rect
        .right
        .saturating_sub(rect.left)
        .clamp(min_width, max_width);
    let height = rect
        .bottom
        .saturating_sub(rect.top)
        .clamp(min_height, max_height);
    let max_left = area.right.saturating_sub(width);
    let max_top = area.bottom.saturating_sub(height);
    let left = rect.left.clamp(area.left, max_left);
    let top = rect.top.clamp(area.top, max_top);

    Some(windows_sys::Win32::Foundation::RECT {
        left,
        top,
        right: left.saturating_add(width),
        bottom: top.saturating_add(height),
    })
}

pub fn restore_window_placement(hwnd: isize, store: &music_player_core::LibraryStore) -> bool {
    if hwnd == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        unsafe {
            use windows_sys::Win32::Foundation::{HWND, RECT};
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                GetWindowRect, SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOZORDER,
                SW_SHOWMAXIMIZED,
            };

            let x = store
                .get_setting("window-pos-x")
                .ok()
                .flatten()
                .and_then(|s| s.parse::<i32>().ok());
            let y = store
                .get_setting("window-pos-y")
                .ok()
                .flatten()
                .and_then(|s| s.parse::<i32>().ok());
            let placement_v2 = store
                .get_setting("window-placement-version")
                .ok()
                .flatten()
                .as_deref()
                == Some("2");
            let is_maximized = store
                .get_setting("window-maximized")
                .ok()
                .flatten()
                .as_deref()
                == Some("true");

            let mut current: RECT = std::mem::zeroed();
            if GetWindowRect(hwnd as HWND, &mut current) == 0 {
                return false;
            }
            let width = current.right.saturating_sub(current.left).max(1);
            let height = current.bottom.saturating_sub(current.top).max(1);
            // Older builds saved workspace-relative offsets and mixed physical
            // dimensions into Slint's logical size. Center once when migrating
            // so a bad legacy position cannot strand the window off-screen.
            let restore_saved_position = placement_v2 && x.is_some() && y.is_some();
            let left = if restore_saved_position { x.unwrap() } else { current.left };
            let top = if restore_saved_position { y.unwrap() } else { current.top };
            let requested = RECT {
                left,
                top,
                right: left.saturating_add(width),
                bottom: top.saturating_add(height),
            };
            let mut target = fit_window_rect_to_nearest_monitor(&requested, 1, 1, 3840, 2160)
                .unwrap_or(requested);
            if !restore_saved_position {
                if let Some(centered) = center_rect_on_nearest_monitor(&target) {
                    target = centered;
                }
            }
            let moved = SetWindowPos(
                hwnd as HWND,
                std::ptr::null_mut(),
                target.left,
                target.top,
                target.right.saturating_sub(target.left),
                target.bottom.saturating_sub(target.top),
                SWP_NOZORDER | SWP_NOACTIVATE,
            ) != 0;
            let _ = store.set_setting("window-placement-version", "2");
            if is_maximized {
                ShowWindow(hwnd as _, SW_SHOWMAXIMIZED);
            }
            moved
        }
    }
    #[cfg(not(windows))]
    {
        let _ = store;
        false
    }
}

#[cfg(windows)]
unsafe fn center_rect_on_nearest_monitor(
    rect: &windows_sys::Win32::Foundation::RECT,
) -> Option<windows_sys::Win32::Foundation::RECT> {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let monitor = MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST);
    if monitor.is_null() {
        return None;
    }
    let mut info: MONITORINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return None;
    }
    let area = info.rcWork;
    let width = rect.right.saturating_sub(rect.left).max(1);
    let height = rect.bottom.saturating_sub(rect.top).max(1);
    let left = area.left + area.right.saturating_sub(area.left).saturating_sub(width).max(0) / 2;
    let top = area.top + area.bottom.saturating_sub(area.top).saturating_sub(height).max(0) / 2;
    Some(windows_sys::Win32::Foundation::RECT {
        left,
        top,
        right: left.saturating_add(width),
        bottom: top.saturating_add(height),
    })
}

pub fn save_mini_window_placement(hwnd: isize, store: &music_player_core::LibraryStore) {
    #[cfg(not(windows))]
    let _ = store;
    if hwnd == 0 {
        return;
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic};
        if IsIconic(hwnd as _) != 0 {
            return;
        }
        let mut rect: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd as _, &mut rect) != 0 {
            let _ = store.set_setting("mini-window-pos-x", &rect.left.to_string());
            let _ = store.set_setting("mini-window-pos-y", &rect.top.to_string());
            let _ = store.set_setting("mini-window-placement-version", "2");
        }
    }
}

pub fn restore_mini_window_placement(hwnd: isize, store: &music_player_core::LibraryStore) {
    #[cfg(not(windows))]
    let _ = store;
    if hwnd == 0 {
        return;
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::{HWND, RECT};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER,
        };

        let get = |key| {
            store
                .get_setting(key)
                .ok()
                .flatten()
                .and_then(|value| value.parse::<i32>().ok())
        };
        let mut current: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd as HWND, &mut current) == 0 {
            return;
        }
        let width = current.right.saturating_sub(current.left).max(1);
        let height = current.bottom.saturating_sub(current.top).max(1);
        let placement_v2 = store
            .get_setting("mini-window-placement-version")
            .ok()
            .flatten()
            .as_deref()
            == Some("2");
        let saved_x = get("mini-window-pos-x");
        let saved_y = get("mini-window-pos-y");
        let restore_saved_position = placement_v2 && saved_x.is_some() && saved_y.is_some();
        let left = if restore_saved_position { saved_x.unwrap() } else { current.left };
        let top = if restore_saved_position { saved_y.unwrap() } else { current.top };
        let requested = RECT {
            left,
            top,
            right: left.saturating_add(width),
            bottom: top.saturating_add(height),
        };
        let mut target = fit_window_rect_to_nearest_monitor(&requested, 1, 1, 1600, 1200)
            .unwrap_or(requested);
        if !restore_saved_position {
            if let Some(centered) = center_rect_on_nearest_monitor(&target) {
                target = centered;
            }
        }
        let _ = SetWindowPos(
            hwnd as HWND,
            std::ptr::null_mut(),
            target.left,
            target.top,
            target.right.saturating_sub(target.left),
            target.bottom.saturating_sub(target.top),
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let _ = store.set_setting("mini-window-placement-version", "2");
    }
}

/// Forces Win32/DWM and the OpenGL window surface to re-evaluate the client rectangle
/// after toggling native window decorations (`WM_NCCALCSIZE`), preventing a stale
/// top-edge offset or viewport size mismatch.
pub fn refresh_window_frame(hwnd: isize, nudge_size: bool) {
    #[cfg(not(windows))]
    let _ = nudge_size;
    if hwnd == 0 {
        return;
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, IsZoomed, SetWindowPos, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SWP_NOZORDER,
        };
        let hwnd = hwnd as _;
        if nudge_size && IsZoomed(hwnd) == 0 {
            let mut rect: RECT = std::mem::zeroed();
            if GetWindowRect(hwnd, &mut rect) != 0 {
                let w = rect.right - rect.left;
                let h = rect.bottom - rect.top;
                if w > 0 && h > 0 {
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        rect.left,
                        rect.top,
                        w,
                        h + 1,
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    );
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        rect.left,
                        rect.top,
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    );
                    return;
                }
            }
        }
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// Returns the free bytes available to the user on the drive containing `path`.
pub fn available_disk_space_bytes(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    unsafe {
        let mut wide: Vec<u16> = path.to_string_lossy().encode_utf16().collect();
        wide.push(0);
        let mut free: u64 = 0;
        let mut total: u64 = 0;
        let mut total_free: u64 = 0;
        if GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, &mut total_free) != 0 {
            Some(free)
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}
