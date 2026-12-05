//! Native Win32 dialogs, clipboard, and shell operations.
//! Eliminates fragile PowerShell subprocesses and provides instant response.

#[cfg(windows)]
mod imp {

use std::path::Path;
use windows::core::w;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    Common::COMDLG_FILTERSPEC, FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog,
    ShellExecuteW, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
#[cfg(windows)]
use windows_sys::Win32::Foundation::HGLOBAL;
#[cfg(windows)]
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
#[cfg(windows)]
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

pub(crate) struct ComApartment;

impl ComApartment {
    pub(crate) fn enter() -> Option<Self> {
        // S_OK and S_FALSE both require one matching CoUninitialize call. If
        // the UI thread is already initialized with another apartment model,
        // do not invoke shell COM interfaces from the wrong apartment.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()? };
        Some(Self)
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(
        hKey: isize,
        lpSubKey: *const u16,
        ulOptions: u32,
        samDesired: u32,
        phkResult: *mut isize,
    ) -> i32;

    fn RegQueryValueExW(
        hKey: isize,
        lpValueName: *const u16,
        lpReserved: *const u32,
        lpType: *mut u32,
        lpData: *mut u8,
        lpcbData: *mut u32,
    ) -> i32;

    fn RegCloseKey(hKey: isize) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    #[allow(dead_code)]
    fn GetDiskFreeSpaceExW(
        lpDirectoryName: *const u16,
        lpFreeBytesAvailableToCaller: *mut u64,
        lpTotalNumberOfBytes: *mut u64,
        lpTotalNumberOfFreeBytes: *mut u64,
    ) -> i32;
}

const HKEY_CURRENT_USER: isize = -2147483647isize; // 0x80000001 as i32 as isize
const KEY_QUERY_VALUE: u32 = 0x0001;

pub fn prefers_light_theme() -> bool {
    unsafe {
        let subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let value_name = w!("AppsUseLightTheme");
        let mut hkey: isize = 0;
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        ) != 0
        {
            return false;
        }

        let mut data: u32 = 0;
        let mut data_len = std::mem::size_of::<u32>() as u32;
        let res = RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut u8,
            &mut data_len,
        );
        RegCloseKey(hkey);

        res == 0 && data == 1
    }
}

fn display_path(item: windows::Win32::UI::Shell::IShellItem) -> Option<String> {
    unsafe {
        let path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let value = path.to_string().ok();
        CoTaskMemFree(Some(path.0.cast()));
        value
    }
}

pub fn pick_folder() -> Option<String> {
    unsafe {
        let _com = ComApartment::enter()?;
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        let _ = dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        let _ = dialog.SetTitle(w!("Select Music Folder"));
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        display_path(item)
    }
}

pub fn pick_file(filter: &str) -> Option<String> {
    unsafe {
        let _com = ComApartment::enter()?;
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        let _ = dialog.SetOptions(FOS_FORCEFILESYSTEM);

        let (desc, spec) = if let Some((d, s)) = filter.split_once('|') {
            (d, s)
        } else {
            ("All Files (*.*)", "*.*")
        };

        let desc_u16: Vec<u16> = desc.encode_utf16().chain(std::iter::once(0)).collect();
        let spec_u16: Vec<u16> = spec.encode_utf16().chain(std::iter::once(0)).collect();
        let filter_spec = [COMDLG_FILTERSPEC {
            pszName: windows::core::PCWSTR(desc_u16.as_ptr()),
            pszSpec: windows::core::PCWSTR(spec_u16.as_ptr()),
        }];
        let _ = dialog.SetFileTypes(&filter_spec);
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        display_path(item)
    }
}

pub fn save_file(default_name: &str, filter: &str) -> Option<String> {
    unsafe {
        let _com = ComApartment::enter()?;
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL).ok()?;
        let _ = dialog.SetOptions(FOS_FORCEFILESYSTEM);
        let name_u16: Vec<u16> = default_name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let _ = dialog.SetFileName(windows::core::PCWSTR(name_u16.as_ptr()));

        let (desc, spec) = if let Some((d, s)) = filter.split_once('|') {
            (d, s)
        } else {
            ("All Files (*.*)", "*.*")
        };

        let desc_u16: Vec<u16> = desc.encode_utf16().chain(std::iter::once(0)).collect();
        let spec_u16: Vec<u16> = spec.encode_utf16().chain(std::iter::once(0)).collect();
        let filter_spec = [COMDLG_FILTERSPEC {
            pszName: windows::core::PCWSTR(desc_u16.as_ptr()),
            pszSpec: windows::core::PCWSTR(spec_u16.as_ptr()),
        }];
        let _ = dialog.SetFileTypes(&filter_spec);
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        display_path(item)
    }
}

pub fn set_clipboard(text: &str) {
    if text.is_empty() {
        return;
    }
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return;
        }
        EmptyClipboard();
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes_len = wide.len() * std::mem::size_of::<u16>();
        let h_global: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes_len);
        if !h_global.is_null() {
            let ptr = GlobalLock(h_global) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                GlobalUnlock(h_global);
                // CF_UNICODETEXT = 13
                SetClipboardData(13, h_global);
            }
        }
        CloseClipboard();
    }
}

pub fn open_url(url: &str) {
    let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    let op = w!("open");
    unsafe {
        ShellExecuteW(
            None,
            op,
            windows::core::PCWSTR(wide.as_ptr()),
            windows::core::PCWSTR::null(),
            windows::core::PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn open_in_explorer(path: &str) {
    let clean = music_player_core::normalize_windows_path_str(path);
    if clean.is_empty() {
        return;
    }
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};

        let mut wide: Vec<u16> = clean.encode_utf16().collect();
        wide.push(0);
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let pidl = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
            let opened = if !pidl.is_null() {
                let res = SHOpenFolderAndSelectItems(pidl, None, 0);
                ILFree(Some(pidl as *const _));
                res.is_ok()
            } else {
                false
            };
            if com.is_ok() {
                CoUninitialize();
            }
            if opened {
                return;
            }
        }
    }
    let _ = std::process::Command::new("explorer")
        .arg(format!("/select,{}", clean))
        .spawn();
}

pub fn open_folder(path: &Path) {
    let clean = music_player_core::normalize_windows_path(path);
    let _ = std::process::Command::new("explorer").arg(clean).spawn();
}

}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;
    use std::process::Command;

    pub fn prefers_light_theme() -> bool {
        #[cfg(target_os = "macos")]
        {
            // Returns "Dark" when Dark Mode is enabled; empty/error means Light Mode.
            let out = Command::new("defaults")
                .args(["read", "-g", "AppleInterfaceStyle"])
                .output();
            return !matches!(
                out,
                Ok(o) if o.status.success() && String::from_utf8_lossy(&o.stdout).trim().eq_ignore_ascii_case("dark")
            );
        }
        #[cfg(target_os = "linux")]
        {
            if let Ok(out) = Command::new("gsettings")
                .args(["get", "org.gnome.desktop.interface", "color-scheme"])
                .output()
            {
                let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
                if text.contains("prefer-dark") {
                    return false;
                }
                if text.contains("prefer-light") {
                    return true;
                }
            }
            false
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            false
        }
    }

    fn parse_filter_extensions(filter: &str) -> Vec<(String, Vec<String>)> {
        let parts: Vec<&str> = filter.split('|').collect();
        let mut out = Vec::new();
        for pair in parts.chunks(2) {
            if pair.len() == 2 {
                let label = pair[0].trim().to_string();
                let exts: Vec<String> = pair[1]
                    .split(';')
                    .filter_map(|e| {
                        let clean = e.trim().trim_start_matches("*.").trim_start_matches('.');
                        (!clean.is_empty() && clean != "*").then(|| clean.to_string())
                    })
                    .collect();
                if !exts.is_empty() {
                    out.push((label, exts));
                }
            }
        }
        out
    }

    pub fn pick_folder() -> Option<String> {
        rfd::FileDialog::new()
            .pick_folder()
            .map(|p| p.to_string_lossy().into_owned())
    }

    pub fn pick_file(filter: &str) -> Option<String> {
        let mut dialog = rfd::FileDialog::new();
        for (label, exts) in parse_filter_extensions(filter) {
            let ext_refs: Vec<&str> = exts.iter().map(String::as_str).collect();
            dialog = dialog.add_filter(&label, &ext_refs);
        }
        dialog.pick_file().map(|p| p.to_string_lossy().into_owned())
    }

    pub fn save_file(default_name: &str, filter: &str) -> Option<String> {
        let mut dialog = rfd::FileDialog::new().set_file_name(default_name);
        for (label, exts) in parse_filter_extensions(filter) {
            let ext_refs: Vec<&str> = exts.iter().map(String::as_str).collect();
            dialog = dialog.add_filter(&label, &ext_refs);
        }
        dialog.save_file().map(|p| p.to_string_lossy().into_owned())
    }

    pub fn set_clipboard(text: &str) {
        #[cfg(target_os = "macos")]
        {
            if let Ok(mut child) = Command::new("pbcopy")
                .stdin(std::process::Stdio::piped())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = std::io::Write::write_all(&mut stdin, text.as_bytes());
                }
                let _ = child.wait();
            }
        }
        #[cfg(target_os = "linux")]
        {
            for (cmd, args) in [
                ("wl-copy", &[][..]),
                ("xclip", &["-selection", "clipboard"][..]),
                ("xsel", &["--clipboard", "--input"][..]),
            ] {
                if let Ok(mut child) = Command::new(cmd)
                    .args(args)
                    .stdin(std::process::Stdio::piped())
                    .spawn()
                {
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = std::io::Write::write_all(&mut stdin, text.as_bytes());
                    }
                    let _ = child.wait();
                    return;
                }
            }
        }
        let _ = text;
    }

    pub fn open_url(url: &str) {
        #[cfg(target_os = "macos")]
        {
            let _ = Command::new("open").arg(url).spawn();
        }
        #[cfg(target_os = "linux")]
        {
            let _ = Command::new("xdg-open").arg(url).spawn();
        }
        let _ = url;
    }

    pub fn open_in_explorer(path: &str) {
        let p = Path::new(path);
        #[cfg(target_os = "macos")]
        {
            let _ = Command::new("open").args(["-R", path]).spawn();
        }
        #[cfg(target_os = "linux")]
        {
            let target = if p.is_file() {
                p.parent().unwrap_or(p)
            } else {
                p
            };
            let _ = Command::new("xdg-open").arg(target).spawn();
        }
        let _ = p;
    }

    pub fn open_folder(path: &Path) {
        #[cfg(target_os = "macos")]
        {
            let _ = Command::new("open").arg(path).spawn();
        }
        #[cfg(target_os = "linux")]
        {
            let _ = Command::new("xdg-open").arg(path).spawn();
        }
        let _ = path;
    }
}

pub use imp::*;
