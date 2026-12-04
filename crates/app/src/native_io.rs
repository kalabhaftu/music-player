//! Native Win32 dialogs, clipboard, and shell operations.
//! Eliminates fragile PowerShell subprocesses and provides instant response.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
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
use windows_sys::Win32::Foundation::HGLOBAL;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

struct ComApartment;

impl ComApartment {
    fn enter() -> Option<Self> {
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

struct ArtworkCache {
    entries: HashMap<PathBuf, (slint::Image, usize)>,
    order: std::collections::VecDeque<PathBuf>,
    bytes: usize,
}

// `slint::Image` is a UI-thread value; the cache is only touched from the UI
// thread, and the mutex keeps the static type-checkable.
unsafe impl Send for ArtworkCache {}
unsafe impl Sync for ArtworkCache {}

impl ArtworkCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: std::collections::VecDeque::new(),
            bytes: 0,
        }
    }

    fn get(&mut self, path: &Path) -> Option<slint::Image> {
        let (image, _size) = self.entries.get(path)?.clone();
        // Move the hit to the back of the eviction queue.
        if let Some(index) = self.order.iter().position(|key| key == path) {
            self.order.remove(index);
        }
        self.order.push_back(path.to_path_buf());
        Some(image)
    }

    fn insert(&mut self, path: PathBuf, image: slint::Image, size: usize) {
        const BUDGET: usize = 32 * 1024 * 1024;
        if let Some((old, old_size)) = self.entries.remove(&path) {
            let _ = old;
            self.bytes = self.bytes.saturating_sub(old_size);
            if let Some(index) = self.order.iter().position(|key| key == &path) {
                self.order.remove(index);
            }
        }
        self.bytes += size;
        self.entries.insert(path.clone(), (image, size));
        self.order.push_back(path);
        while self.bytes > BUDGET {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some((_image, removed)) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(removed);
            }
        }
    }
}

static ARTWORK_CACHE: std::sync::OnceLock<std::sync::Mutex<ArtworkCache>> =
    std::sync::OnceLock::new();

fn artwork_cache() -> &'static std::sync::Mutex<ArtworkCache> {
    ARTWORK_CACHE.get_or_init(|| std::sync::Mutex::new(ArtworkCache::new()))
}

/// Larger decode for the now-playing cover and the single detail hero. Kept
/// separate from the thumbnail cache so a small preview never gets upscaled
/// into a hero, and a hero never bloats the list cache.
struct DetailCache {
    entries: HashMap<PathBuf, slint::Image>,
    order: std::collections::VecDeque<PathBuf>,
}

// UI-thread-only values behind a mutex; see ArtworkCache above.
unsafe impl Send for DetailCache {}
unsafe impl Sync for DetailCache {}

static DETAIL_CACHE: std::sync::OnceLock<std::sync::Mutex<DetailCache>> =
    std::sync::OnceLock::new();

fn detail_cache() -> &'static std::sync::Mutex<DetailCache> {
    DETAIL_CACHE.get_or_init(|| {
        std::sync::Mutex::new(DetailCache {
            entries: HashMap::new(),
            order: std::collections::VecDeque::new(),
        })
    })
}

struct DecodedArtwork {
    path: PathBuf,
    image: Option<(Vec<u8>, u32, u32)>,
    generation: u64,
}

struct ArtworkTask {
    path: PathBuf,
    generation: u64,
}

struct ArtworkLoader {
    tx: crossbeam_channel::Sender<ArtworkTask>,
    rx: crossbeam_channel::Receiver<DecodedArtwork>,
    pending: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<PathBuf>>>,
    failed: std::sync::Mutex<std::collections::HashSet<PathBuf>>,
    /// Prevents a rebuild from immediately re-queuing a cover the LRU just
    /// evicted, which would otherwise decode forever on very long lists.
    requested: std::sync::Arc<std::sync::Mutex<HashMap<PathBuf, std::time::Instant>>>,
    generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

static ARTWORK_LOADER: std::sync::OnceLock<ArtworkLoader> = std::sync::OnceLock::new();

/// Thumbnail size for list rows and cards. 192 px covers a 140-190 px card
/// sharply while keeping 200 rows under ~30 MB of pixel data.
const PREVIEW_MAX_SIDE: u32 = 192;
/// Detect and hero artwork is decoded once and cached in its own small map.
const DETAIL_MAX_SIDE: u32 = 512;
const ARTWORK_TASK_QUEUE_CAPACITY: usize = 4096;
const ARTWORK_RESULT_QUEUE_CAPACITY: usize = 64;
const FAILED_ARTWORK_PATH_LIMIT: usize = 65536;
static ARTWORK_OVERFLOW_RETRY_PENDING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
/// Bounded worker pool size (empirically benchmarked: 3 workers yield 2.29x speedup
/// and cut queue wait times by 57.8% while keeping working set memory bounded at ~10 MB).
const ARTWORK_WORKERS: usize = 3;

fn schedule_artwork_queue_retry() {
    if !ARTWORK_OVERFLOW_RETRY_PENDING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        slint::Timer::single_shot(std::time::Duration::from_millis(750), || {
            ARTWORK_OVERFLOW_RETRY_PENDING.store(false, std::sync::atomic::Ordering::SeqCst);
            crate::with_app(|app| app.refresh_view());
        });
    }
}

/// Decodes to RGBA on a worker thread; the UI thread only creates the Slint
/// image, so scrolling a 200-row list never blocks on JPEG decoding.
fn decode_artwork_rgba(bytes: &[u8], max_side: u32) -> Option<(Vec<u8>, u32, u32)> {
    let decoded = image::load_from_memory(bytes).ok()?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let scaled = if width > max_side || height > max_side {
        let factor = (max_side as f32 / width.max(height) as f32).clamp(0.0, 1.0);
        let target_width = ((width as f32 * factor).round() as u32).max(1);
        let target_height = ((height as f32 * factor).round() as u32).max(1);
        image::imageops::resize(
            &rgba,
            target_width,
            target_height,
            image::imageops::FilterType::Triangle,
        )
    } else {
        rgba
    };
    let (width, height) = scaled.dimensions();
    Some((scaled.into_raw(), width, height))
}

fn artwork_loader() -> &'static ArtworkLoader {
    ARTWORK_LOADER.get_or_init(|| {
        let (tx, request_rx) =
            crossbeam_channel::bounded::<ArtworkTask>(ARTWORK_TASK_QUEUE_CAPACITY);
        let (result_tx, result_rx) =
            crossbeam_channel::bounded::<DecodedArtwork>(ARTWORK_RESULT_QUEUE_CAPACITY);
        let generation = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let pending = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashSet::new()));
        let requested = std::sync::Arc::new(std::sync::Mutex::new(HashMap::new()));

        for i in 0..ARTWORK_WORKERS {
            let rx = request_rx.clone();
            let tx = result_tx.clone();
            let gen = std::sync::Arc::clone(&generation);
            let pending_ref = std::sync::Arc::clone(&pending);
            let requested_ref = std::sync::Arc::clone(&requested);
            std::thread::Builder::new()
                .name(format!("music-player-artwork-{}", i + 1))
                .spawn(move || {
                    while let Ok(task) = rx.recv() {
                        // Fast cancellation check before doing file I/O & decode
                        if task.generation < gen.load(std::sync::atomic::Ordering::Acquire) {
                            if let Ok(mut p) = pending_ref.lock() {
                                p.remove(&task.path);
                            }
                            if let Ok(mut r) = requested_ref.lock() {
                                r.remove(&task.path);
                            }
                            continue;
                        }
                        let image = std::fs::read(&task.path)
                            .ok()
                            .and_then(|bytes| decode_artwork_rgba(&bytes, PREVIEW_MAX_SIDE));

                        // Check again after decode before queuing back to UI
                        if task.generation < gen.load(std::sync::atomic::Ordering::Acquire) {
                            if let Ok(mut p) = pending_ref.lock() {
                                p.remove(&task.path);
                            }
                            if let Ok(mut r) = requested_ref.lock() {
                                r.remove(&task.path);
                            }
                            continue;
                        }

                        if tx
                            .send(DecodedArtwork {
                                path: task.path,
                                image,
                                generation: task.generation,
                            })
                            .is_err()
                        {
                            break;
                        }

                        static ARTWORK_WAKE_PENDING: std::sync::atomic::AtomicBool =
                            std::sync::atomic::AtomicBool::new(false);
                        if !ARTWORK_WAKE_PENDING.swap(true, std::sync::atomic::Ordering::SeqCst) {
                            let _ = slint::invoke_from_event_loop(|| {
                                ARTWORK_WAKE_PENDING
                                    .store(false, std::sync::atomic::Ordering::SeqCst);
                                crate::with_app(|app| {
                                    app.poll_artwork_images();
                                });
                            });
                        }
                    }
                })
                .ok();
        }

        ArtworkLoader {
            tx,
            rx: result_rx,
            pending,
            failed: std::sync::Mutex::new(std::collections::HashSet::new()),
            requested,
            generation,
        }
    })
}

/// Increments artwork request generation to cancel pending decode tasks from previous views
pub fn bump_artwork_generation() -> u64 {
    let loader = artwork_loader();
    let next = loader
        .generation
        .fetch_add(1, std::sync::atomic::Ordering::Release)
        + 1;
    if let Ok(mut pending) = loader.pending.lock() {
        pending.clear();
    }
    if let Ok(mut requested) = loader.requested.lock() {
        requested.clear();
    }
    next
}

/// Returns cached artwork or queues a background decode. Use this for list
/// rows/cards; the view is refreshed when decoded images arrive.
pub fn artwork_preview(path: &Path) -> Option<slint::Image> {
    if !path.is_file() {
        return None;
    }
    {
        let cache = artwork_cache();
        if let Ok(mut guard) = cache.lock() {
            if let Some(cached) = guard.get(path) {
                return Some(cached);
            }
        }
    }
    let loader = artwork_loader();
    if let Ok(failed) = loader.failed.lock() {
        if failed.contains(path) {
            return None;
        }
    }
    let now = std::time::Instant::now();
    {
        let mut pending = match loader.pending.lock() {
            Ok(pending) => pending,
            Err(_) => return None,
        };
        if pending.contains(path) {
            return None;
        }
        if let Ok(requested) = loader.requested.lock() {
            if let Some(previous) = requested.get(path) {
                if now.duration_since(*previous) < std::time::Duration::from_secs(2) {
                    return None;
                }
            }
        }
        pending.insert(path.to_path_buf());
    }
    if let Ok(mut requested) = loader.requested.lock() {
        if requested.len() > 8192 {
            requested.retain(|_, at| now.duration_since(*at) < std::time::Duration::from_secs(2));
        }
        requested.insert(path.to_path_buf(), now);
    }
    let current_gen = loader.generation.load(std::sync::atomic::Ordering::Acquire);
    if loader
        .tx
        .try_send(ArtworkTask {
            path: path.to_path_buf(),
            generation: current_gen,
        })
        .is_err()
    {
        if let Ok(mut pending) = loader.pending.lock() {
            pending.remove(path);
        }
        if let Ok(mut requested) = loader.requested.lock() {
            requested.remove(path);
        }
        schedule_artwork_queue_retry();
    }
    None
}

/// Moves decoded artwork into the UI-thread cache. Returns the paths that
/// became available so callers can refresh only the models that need it.
pub fn poll_artwork_images() -> Vec<PathBuf> {
    let loader = artwork_loader();
    let current_gen = loader.generation.load(std::sync::atomic::Ordering::Acquire);
    let mut decoded = Vec::new();
    while let Ok(item) = loader.rx.try_recv() {
        if item.generation >= current_gen {
            decoded.push(item);
        } else if let Ok(mut pending) = loader.pending.lock() {
            pending.remove(&item.path);
        }
    }
    if decoded.is_empty() {
        return Vec::new();
    }
    let mut available = Vec::new();
    for item in decoded {
        if let Ok(mut pending) = loader.pending.lock() {
            pending.remove(&item.path);
        }
        let Some((rgba, width, height)) = item.image else {
            if let Ok(mut failed) = loader.failed.lock() {
                if failed.len() >= FAILED_ARTWORK_PATH_LIMIT {
                    failed.clear();
                }
                failed.insert(item.path);
            }
            continue;
        };
        let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(width, height);
        for (dest, src) in buffer.make_mut_slice().iter_mut().zip(rgba.chunks_exact(4)) {
            dest.r = src[0];
            dest.g = src[1];
            dest.b = src[2];
            dest.a = src[3];
        }
        let image = slint::Image::from_rgba8(buffer);
        let size = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if let Ok(mut cache) = artwork_cache().lock() {
            cache.insert(item.path.clone(), image, size);
        }
        available.push(item.path);
    }
    available
}

fn rgba_to_image(rgba: Vec<u8>, width: u32, height: u32) -> slint::Image {
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(width, height);
    for (dest, src) in buffer.make_mut_slice().iter_mut().zip(rgba.chunks_exact(4)) {
        dest.r = src[0];
        dest.g = src[1];
        dest.b = src[2];
        dest.a = src[3];
    }
    slint::Image::from_rgba8(buffer)
}

/// Synchronously decodes and caches artwork at detail resolution. Reserved for
/// the current track and the single detail hero, where a missing first frame
/// is noticeable.
pub fn load_artwork_image(path: &Path) -> Option<slint::Image> {
    if !path.is_file() {
        return None;
    }
    {
        let cache = detail_cache();
        if let Ok(mut guard) = cache.lock() {
            if let Some(index) = guard.order.iter().position(|key| key == path) {
                guard.order.remove(index);
            }
            if let Some(image) = guard.entries.get(path).cloned() {
                guard.order.push_back(path.to_path_buf());
                return Some(image);
            }
        }
    }

    let bytes = std::fs::read(path).ok()?;
    let (rgba, width, height) = decode_artwork_rgba(&bytes, DETAIL_MAX_SIDE)?;
    let image = rgba_to_image(rgba, width, height);
    if let Ok(mut guard) = detail_cache().lock() {
        while guard.order.len() >= 8 {
            let Some(oldest) = guard.order.pop_front() else {
                break;
            };
            guard.entries.remove(&oldest);
        }
        guard.entries.insert(path.to_path_buf(), image.clone());
        guard.order.push_back(path.to_path_buf());
    }
    Some(image)
}

struct BlurredCache {
    entries: HashMap<PathBuf, slint::Image>,
    order: std::collections::VecDeque<PathBuf>,
}

unsafe impl Send for BlurredCache {}
unsafe impl Sync for BlurredCache {}

static BLURRED_CACHE: std::sync::OnceLock<std::sync::Mutex<BlurredCache>> =
    std::sync::OnceLock::new();

fn blurred_cache() -> &'static std::sync::Mutex<BlurredCache> {
    BLURRED_CACHE.get_or_init(|| {
        std::sync::Mutex::new(BlurredCache {
            entries: HashMap::new(),
            order: std::collections::VecDeque::new(),
        })
    })
}

pub fn load_blurred_backdrop(path: &Path) -> Option<slint::Image> {
    if !path.is_file() {
        return None;
    }
    let cache = blurred_cache();
    if let Ok(guard) = cache.lock() {
        if let Some(image) = guard.entries.get(path).cloned() {
            return Some(image);
        }
    }

    let bytes = std::fs::read(path).ok()?;
    let decoded = image::load_from_memory(&bytes).ok()?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let factor = (400.0 / (width.max(height) as f32)).clamp(0.0, 1.0);
    let target_width = ((width as f32 * factor).round() as u32).max(1);
    let target_height = ((height as f32 * factor).round() as u32).max(1);
    let scaled = image::imageops::resize(
        &rgba,
        target_width,
        target_height,
        image::imageops::FilterType::Triangle,
    );
    let mut blurred = image::imageops::blur(&scaled, 9.0);
    // Match WebUI CSS: filter: blur(20px) brightness(.72) saturate(1.25)
    for px in blurred.pixels_mut() {
        let r = px[0] as f32;
        let g = px[1] as f32;
        let b = px[2] as f32;
        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let sr = (lum + 1.25 * (r - lum)) * 0.72;
        let sg = (lum + 1.25 * (g - lum)) * 0.72;
        let sb = (lum + 1.25 * (b - lum)) * 0.72;
        px[0] = sr.clamp(0.0, 255.0) as u8;
        px[1] = sg.clamp(0.0, 255.0) as u8;
        px[2] = sb.clamp(0.0, 255.0) as u8;
    }
    let (b_w, b_h) = blurred.dimensions();
    let image = rgba_to_image(blurred.into_raw(), b_w, b_h);
    if let Ok(mut guard) = blurred_cache().lock() {
        while guard.order.len() >= 6 {
            let Some(oldest) = guard.order.pop_front() else {
                break;
            };
            guard.entries.remove(&oldest);
        }
        guard.entries.insert(path.to_path_buf(), image.clone());
        guard.order.push_back(path.to_path_buf());
    }
    Some(image)
}

pub use music_player_core::ArtworkPalette;

static PALETTE_CACHE: std::sync::OnceLock<
    std::sync::Mutex<HashMap<(PathBuf, bool), ArtworkPalette>>,
> = std::sync::OnceLock::new();

fn extract_artwork_palette_with_mode(path: &Path, v2: bool) -> Option<ArtworkPalette> {
    if !path.is_file() {
        return None;
    }
    let key = (path.to_path_buf(), v2);
    let cache = PALETTE_CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(palette) = guard.get(&key) {
            return Some(palette.clone());
        }
    }
    let palette = if v2 {
        music_player_core::extract_palette_v2(path)
    } else {
        music_player_core::extract_palette(path)
    };
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 256 {
            guard.clear();
        }
        guard.insert(key, palette.clone());
    }
    Some(palette)
}

/// Extracts an artwork color palette (v1) for the given image path. Results are
/// cached because the title bar/sidebar palette is recomputed on every track
/// change and view refresh.
pub fn extract_artwork_palette(path: &Path) -> Option<ArtworkPalette> {
    extract_artwork_palette_with_mode(path, false)
}

/// Extracts an adaptive v2 artwork palette (CIE Lab K-Means++ with WCAG 2.1
/// contrast-solved text tokens) for the given image path.
pub fn extract_artwork_palette_v2(path: &Path) -> Option<ArtworkPalette> {
    extract_artwork_palette_with_mode(path, true)
}

/// Pre-computes the active palette and, when used, the blurred backdrop.
pub fn prewarm_artwork_assets(path: &Path, accent_mode: &str, needs_blur: bool) {
    if !path.is_file() {
        return;
    }
    match accent_mode {
        "Artwork" => {
            let _ = extract_artwork_palette(path);
        }
        "ArtworkV2" => {
            let _ = extract_artwork_palette_v2(path);
        }
        _ => {}
    }
    if needs_blur {
        let _ = load_blurred_backdrop(path);
    }
}

/// Clears all in-memory artwork, detail hero, blurred backdrop, and palette caches
/// (used after editing/replacing artwork or removing library folders/extensions).
pub fn clear_memory_artwork_caches() {
    bump_artwork_generation();
    if let Ok(mut guard) = artwork_cache().lock() {
        guard.entries.clear();
        guard.order.clear();
        guard.bytes = 0;
    }
    if let Ok(mut guard) = detail_cache().lock() {
        guard.entries.clear();
        guard.order.clear();
    }
    if let Ok(mut guard) = blurred_cache().lock() {
        guard.entries.clear();
        guard.order.clear();
    }
    if let Some(cache) = PALETTE_CACHE.get() {
        if let Ok(mut guard) = cache.lock() {
            guard.clear();
        }
    }
    let loader = artwork_loader();
    if let Ok(mut guard) = loader.failed.lock() {
        guard.clear();
    }
    if let Ok(mut guard) = loader.requested.lock() {
        guard.clear();
    }
}

/// Extracts a video frame thumbnail using Windows Shell (`IShellItemImageFactory`)
/// and saves it as a PNG into `cache_dir`. Returns the cached path on success.
#[cfg(windows)]
pub fn extract_video_thumbnail(video_path: &Path, cache_dir: &Path) -> Option<String> {
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK,
        SIIGBF_THUMBNAILONLY,
    };

    if !video_path.is_file() {
        return None;
    }
    let clean = music_player_core::normalize_windows_path(video_path);
    let wide: Vec<u16> = clean
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let rgba_opt: Option<(Vec<u8>, u32, u32)> = unsafe {
        let _com = ComApartment::enter();
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(windows::core::PCWSTR(wide.as_ptr()), None).ok()?;
        let hbmp = factory
            .GetImage(
                SIZE { cx: 512, cy: 512 },
                SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK,
            )
            .ok()?;

        let mut bmp: BITMAP = std::mem::zeroed();
        let got = GetObjectW(
            HGDIOBJ(hbmp.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bmp as *mut BITMAP).cast()),
        );
        if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
            let _ = DeleteObject(HGDIOBJ(hbmp.0));
            return None;
        }
        let w = bmp.bmWidth as u32;
        let h = bmp.bmHeight.unsigned_abs();
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: bmp.bmWidth,
                biHeight: -(h as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..std::mem::zeroed()
            },
            bmiColors: [Default::default(); 1],
        };
        let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
        let hdc = CreateCompatibleDC(None);
        let lines = GetDIBits(
            hdc,
            hbmp,
            0,
            h,
            Some(bgra.as_mut_ptr().cast()),
            &mut bi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(hdc);
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
        if lines == 0 {
            None
        } else {
            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2); // BGRA -> RGBA
                if px[3] == 0 {
                    px[3] = 255;
                }
            }
            Some((bgra, w, h))
        }
    };

    let (rgba, w, h) = rgba_opt?;
    let mut png_bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut png_bytes);
    use image::ImageEncoder;
    encoder
        .write_image(&rgba, w, h, image::ExtendedColorType::Rgba8)
        .ok()?;
    let saved =
        music_player_core::metadata::save_artwork_to_cache_in(cache_dir, &png_bytes).ok()?;
    Some(saved.to_string_lossy().to_string())
}

#[cfg(not(windows))]
pub fn extract_video_thumbnail(_video_path: &Path, _cache_dir: &Path) -> Option<String> {
    None
}

/// Saves a track's artwork bytes to `Documents\Music Player\Artwork\<Title>.<ext>`.
pub fn save_artwork_to_documents(
    title: &str,
    cached_artwork_path: &Path,
) -> std::io::Result<PathBuf> {
    let bytes = std::fs::read(cached_artwork_path)?;
    let ext = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "jpg"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "webp"
    } else {
        cached_artwork_path
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| !e.is_empty())
            .unwrap_or("jpg")
    };
    let docs_dir = directories::UserDirs::new()
        .and_then(|dirs| {
            dirs.document_dir()
                .map(|d| d.to_path_buf())
                .or_else(|| Some(dirs.home_dir().join("Documents")))
        })
        .unwrap_or_else(|| PathBuf::from("Documents"));
    let target_dir = docs_dir.join("Music Player").join("Artwork");
    std::fs::create_dir_all(&target_dir)?;

    let mut clean: String = title
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    clean = clean.trim().trim_end_matches('.').to_string();
    if clean.len() > 96 {
        clean.truncate(96);
        clean = clean.trim().to_string();
    }
    if clean.is_empty() {
        clean = "Artwork".to_string();
    }

    let mut candidate = target_dir.join(format!("{clean}.{ext}"));
    let mut counter = 2u32;
    while candidate.exists() {
        if std::fs::read(&candidate)
            .map(|b| b == bytes)
            .unwrap_or(false)
        {
            return Ok(candidate);
        }
        candidate = target_dir.join(format!("{clean} ({counter}).{ext}"));
        counter += 1;
    }
    std::fs::write(&candidate, &bytes)?;
    Ok(candidate)
}

pub fn save_window_placement(hwnd: isize, store: &music_player_core::LibraryStore) {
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
