//! Port of `GitHubUpdates.cs` and `ReleaseVersion.cs`.
//!
//! The original app uses `HttpClient`; this port keeps the same request shape
//! (user agent, GitHub media type, ETag revalidation, 8 second timeout) but
//! talks to WinHTTP so the shipping binary does not gain an HTTP stack.
//! Blocking calls run on a worker thread owned by `App`.

use serde_json::Value;
#[cfg(windows)]
use std::ffi::c_void;
use std::time::Duration;
#[cfg(windows)]
use std::time::Instant;
#[cfg(windows)]
use windows_sys::Win32::Foundation::{GetLastError, ERROR_INSUFFICIENT_BUFFER};
#[cfg(windows)]
use windows_sys::Win32::Networking::WinHttp as wh;

pub const REPOSITORY: &str = "kalabhaftu/music-player";
pub const REPOSITORY_URL: &str = "https://github.com/kalabhaftu/music-player";
pub const RELEASES_URL: &str = "https://github.com/kalabhaftu/music-player/releases";

const RELEASES_API_HOST: &str = "api.github.com";
const RELEASES_API_PATH: &str = "/repos/kalabhaftu/music-player/releases?per_page=10";
const RELEASES_PAGE_HOST: &str = "github.com";
#[cfg_attr(not(windows), allow(dead_code))]
const LATEST_STABLE_PATH: &str = "/kalabhaftu/music-player/releases/latest";
const RELEASE_TAG_PATH_PREFIX: &str = "/kalabhaftu/music-player/releases/tag/";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(18);
const RESPONSE_BODY_TIMEOUT: Duration = Duration::from_secs(24);
#[cfg_attr(not(windows), allow(dead_code))]
const UPDATE_RETRY_DELAY: Duration = Duration::from_millis(650);

// ---------------------------------------------------------------------------
// ReleaseVersion (1:1 with MusicPlayer.Core/ReleaseVersion.cs)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReleaseVersion {
    pub major: i32,
    pub minor: i32,
    pub patch: i32,
    pub preview: Option<i32>,
}

impl ReleaseVersion {
    pub fn is_prerelease(self) -> bool {
        self.preview.is_some()
    }

    /// Mirrors `int.TryParse(..., NumberStyles.None, InvariantCulture, ...)`:
    /// digits only, no sign, no whitespace, no overflow.
    fn parse_number(text: &str) -> Option<i32> {
        if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        text.parse::<i32>().ok()
    }

    pub fn parse(value: &str) -> Option<Self> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return None;
        }
        let mut value = trimmed;
        if let Some(rest) = value.strip_prefix('v').or_else(|| value.strip_prefix('V')) {
            value = rest;
        }
        if let Some(index) = value.find('+') {
            value = &value[..index];
        }

        // C# uses IndexOf(..., OrdinalIgnoreCase) on the ASCII marker; scan on
        // bytes so slicing stays valid even for non-ASCII tag text.
        let marker = "-preview.";
        let mut preview = None;
        if let Some(index) = find_ascii_case_insensitive(value, marker) {
            let suffix = &value[index + marker.len()..];
            if suffix.contains('-') {
                return None;
            }
            let number = Self::parse_number(suffix)?;
            if number < 0 {
                return None;
            }
            preview = Some(number);
            value = &value[..index];
        } else if value.contains('-') {
            return None;
        }

        let mut parts = value.split('.');
        let major = Self::parse_number(parts.next()?)?;
        let minor = Self::parse_number(parts.next()?)?;
        let patch = Self::parse_number(parts.next()?)?;
        if parts.next().is_some() || major < 0 || minor < 0 || patch < 0 {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
            preview,
        })
    }

    fn cmp_preview(self, other: Self) -> std::cmp::Ordering {
        match (self.preview, other.preview) {
            (None, None) => std::cmp::Ordering::Equal,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
            (Some(left), Some(right)) => left.cmp(&right),
        }
    }
}

impl Ord for ReleaseVersion {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| self.cmp_preview(*other))
    }
}

impl PartialOrd for ReleaseVersion {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let bytes = haystack.as_bytes();
    let target = needle.as_bytes();
    if target.is_empty() || bytes.len() < target.len() {
        return None;
    }
    bytes
        .windows(target.len())
        .position(|window| window.eq_ignore_ascii_case(target))
}

// ---------------------------------------------------------------------------
// Release records and URL validation (GitHubUpdates.cs)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Release {
    pub tag: String,
    pub url: String,
    pub draft: bool,
    pub prerelease: bool,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub installer_url: Option<String>,
}

#[derive(Clone, Debug)]
pub struct UpdateCheck {
    pub release: Option<Release>,
    pub releases: Vec<Release>,
    pub etag: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum UpdateErrorKind {
    RateLimited,
    Timeout,
    Network,
    InvalidData,
}

#[derive(Clone, Debug)]
pub struct UpdateError {
    pub kind: UpdateErrorKind,
    pub message: String,
}

impl UpdateError {
    fn new(kind: UpdateErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

pub fn read_cached_release(tag: Option<&str>, url: Option<&str>) -> Option<Release> {
    let tag = tag?;
    let url = url?;
    ReleaseVersion::parse(tag)?;
    if !is_release_page(url) {
        return None;
    }
    Some(Release {
        tag: tag.to_string(),
        url: url.to_string(),
        draft: false,
        prerelease: tag.to_ascii_lowercase().contains("-preview."),
        body: String::new(),
        installer_url: None,
    })
}

/// Only the project's x64 Inno Setup package is eligible for an in-app update.
/// This keeps arbitrary release assets and external URLs out of the installer path.
pub fn is_installer_url(value: &str) -> bool {
    let Some((host, path)) = split_https_url(value) else {
        return false;
    };
    if !host.eq_ignore_ascii_case(RELEASES_PAGE_HOST) {
        return false;
    }
    let Some(path) = path.strip_prefix("/kalabhaftu/music-player/releases/download/") else {
        return false;
    };
    let mut parts = path.split('/');
    let Some(tag) = parts.next() else {
        return false;
    };
    let Some(name) = parts.next() else {
        return false;
    };
    parts.next().is_none()
        && ReleaseVersion::parse(tag).is_some()
        && name == "MusicPlayer-Setup-x64.exe"
}

fn split_https_url(value: &str) -> Option<(&str, &str)> {
    let rest = value.strip_prefix("https://")?;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port) = authority
        .split_once(':')
        .map(|(host, port)| (host, Some(port)))
        .unwrap_or((authority, None));
    if port.is_some_and(|port| port != "443") {
        return None;
    }
    if !host.eq_ignore_ascii_case(RELEASES_PAGE_HOST) {
        return None;
    }
    let path = &rest[authority_end..];
    let path_end = path.find(['?', '#']).unwrap_or(path.len());
    Some((host, &path[..path_end]))
}

pub fn is_release_page(value: &str) -> bool {
    let Some((_, path)) = split_https_url(value) else {
        return false;
    };
    path.get(..RELEASE_TAG_PATH_PREFIX.len())
        .map(|prefix| prefix.eq_ignore_ascii_case(RELEASE_TAG_PATH_PREFIX))
        .unwrap_or(false)
}

pub fn is_repository_info_page(value: &str) -> bool {
    let Some((_, path)) = split_https_url(value) else {
        return false;
    };
    let path = path.trim_end_matches('/');
    path.eq_ignore_ascii_case(&format!("/{REPOSITORY}"))
        || path.eq_ignore_ascii_case(&format!("/{REPOSITORY}/releases"))
}

fn is_eligible(release: Option<&Release>, include_prerelease: bool) -> bool {
    release
        .map(|release| {
            !release.draft
                && (include_prerelease || !release.prerelease)
                && ReleaseVersion::parse(&release.tag).is_some()
                && is_release_page(&release.url)
        })
        .unwrap_or(false)
}

fn is_entity_tag(value: &str) -> bool {
    let value = value.trim();
    let value = value.strip_prefix("W/").unwrap_or(value);
    value.len() >= 2 && value.starts_with('"') && value.ends_with('"')
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(windows)]
mod win_http {
    use super::*;
// ---------------------------------------------------------------------------
// WinHTTP client
// ---------------------------------------------------------------------------

pub(super) struct Handle(pub(super) *mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { wh::WinHttpCloseHandle(self.0) };
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn http_error(kind: UpdateErrorKind, action: &str) -> UpdateError {
    let code = unsafe { GetLastError() };
    let kind = match code {
        wh::ERROR_WINHTTP_TIMEOUT => UpdateErrorKind::Timeout,
        wh::ERROR_WINHTTP_NAME_NOT_RESOLVED
        | wh::ERROR_WINHTTP_CANNOT_CONNECT
        | wh::ERROR_WINHTTP_CONNECTION_ERROR
        | wh::ERROR_WINHTTP_SECURE_FAILURE => UpdateErrorKind::Network,
        _ => kind,
    };
    UpdateError::new(kind, format!("{action} failed (WinHTTP error {code})"))
}

pub(super) struct Response {
    pub(super) status: u32,
    pub(super) etag: Option<String>,
    pub(super) body: Vec<u8>,
    pub(super) final_url: Option<String>,
}

impl Response {
    pub(super) fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub(super) fn is_rate_limited(&self) -> bool {
        self.status == 403 || self.status == 429
    }
}

pub(super) fn open_session_with_proxy(access_type: u32) -> Result<Handle, UpdateError> {
    let agent = wide(&format!("MusicPlayer/{}", current_version()));
    let mut session = unsafe {
        wh::WinHttpOpen(
            agent.as_ptr(),
            access_type,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if session.is_null() && access_type != wh::WINHTTP_ACCESS_TYPE_DEFAULT_PROXY {
        session = unsafe {
            wh::WinHttpOpen(
                agent.as_ptr(),
                wh::WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
    }
    if session.is_null() {
        return Err(http_error(UpdateErrorKind::Network, "Opening WinHTTP"));
    }
    let session = Handle(session);
    let timeout = REQUEST_TIMEOUT.as_millis() as i32;
    unsafe {
        wh::WinHttpSetTimeouts(session.0, timeout, timeout, timeout, timeout);
    }
    Ok(session)
}

fn open_session() -> Result<Handle, UpdateError> {
    open_session_with_proxy(wh::WINHTTP_ACCESS_TYPE_NO_PROXY)
}

fn query_u32(handle: *mut c_void, info: u32) -> Option<u32> {
    let mut value = 0u32;
    let mut length = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        wh::WinHttpQueryHeaders(
            handle,
            info,
            std::ptr::null(),
            &mut value as *mut u32 as *mut c_void,
            &mut length,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(value)
}

fn query_string(handle: *mut c_void, info: u32) -> Option<String> {
    let mut length = 0u32;
    unsafe {
        wh::WinHttpQueryHeaders(
            handle,
            info,
            std::ptr::null(),
            std::ptr::null_mut(),
            &mut length,
            std::ptr::null_mut(),
        );
    }
    if length == 0 || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
        return None;
    }
    let mut buffer = vec![0u8; length as usize];
    let ok = unsafe {
        wh::WinHttpQueryHeaders(
            handle,
            info,
            std::ptr::null(),
            buffer.as_mut_ptr() as *mut c_void,
            &mut length,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let units: Vec<u16> = buffer
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    let text = String::from_utf16_lossy(&units);
    Some(text.trim().to_string())
}

fn query_option_string(handle: *mut c_void, option: u32) -> Option<String> {
    let mut length = 0u32;
    unsafe {
        wh::WinHttpQueryOption(handle, option, std::ptr::null_mut(), &mut length);
    }
    if length == 0 || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
        return None;
    }
    let mut buffer = vec![0u8; length as usize];
    if unsafe {
        wh::WinHttpQueryOption(
            handle,
            option,
            buffer.as_mut_ptr() as *mut c_void,
            &mut length,
        )
    } == 0
    {
        return None;
    }
    let units: Vec<u16> = buffer
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    Some(String::from_utf16_lossy(&units).trim().to_owned())
}

fn read_body(request: *mut c_void) -> Result<Vec<u8>, UpdateError> {
    let mut body = Vec::new();
    let deadline = Instant::now() + RESPONSE_BODY_TIMEOUT;
    loop {
        if Instant::now() > deadline {
            return Err(UpdateError::new(
                UpdateErrorKind::Timeout,
                "Reading GitHub response timed out",
            ));
        }
        let mut available = 0u32;
        if unsafe { wh::WinHttpQueryDataAvailable(request, &mut available) } == 0 {
            return Err(http_error(
                UpdateErrorKind::Network,
                "Reading GitHub response",
            ));
        }
        if available == 0 {
            break;
        }
        let mut chunk = vec![0u8; available.min(64 * 1024) as usize];
        let requested = chunk.len() as u32;
        let mut read = 0u32;
        if unsafe {
            wh::WinHttpReadData(
                request,
                chunk.as_mut_ptr() as *mut c_void,
                requested,
                &mut read,
            )
        } == 0
        {
            return Err(http_error(
                UpdateErrorKind::Network,
                "Reading GitHub response",
            ));
        }
        if read == 0 {
            break;
        }
        if body.len().saturating_add(read as usize) > 8 * 1024 * 1024 {
            return Err(UpdateError::new(
                UpdateErrorKind::InvalidData,
                "GitHub release metadata exceeded the supported size.",
            ));
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }
    Ok(body)
}

struct OpenResponse {
    _connect: Handle,
    request: Handle,
    status: u32,
    etag: Option<String>,
    final_url: Option<String>,
}

fn open_response(
    session: &Handle,
    host: &str,
    path: &str,
    headers: &str,
    follow_redirects: bool,
) -> Result<OpenResponse, UpdateError> {
    let host = wide(host);
    let connect = Handle(unsafe { wh::WinHttpConnect(session.0, host.as_ptr(), 443, 0) });
    if connect.0.is_null() {
        return Err(http_error(UpdateErrorKind::Network, "Connecting to GitHub"));
    }

    let verb = wide("GET");
    let target = wide(path);
    let request = Handle(unsafe {
        wh::WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            wh::WINHTTP_FLAG_SECURE,
        )
    });
    if request.0.is_null() {
        return Err(http_error(
            UpdateErrorKind::Network,
            "Opening GitHub request",
        ));
    }

    if follow_redirects {
        let policy = wh::WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
        unsafe {
            wh::WinHttpSetOption(
                request.0,
                wh::WINHTTP_OPTION_REDIRECT_POLICY,
                &policy as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }

    let header_text = wide(headers);
    let send = unsafe {
        wh::WinHttpSendRequest(
            request.0,
            header_text.as_ptr(),
            header_text.len().saturating_sub(1) as u32,
            std::ptr::null(),
            0,
            0,
            0,
        )
    };
    if send == 0 {
        return Err(http_error(
            UpdateErrorKind::Network,
            "Sending GitHub request",
        ));
    }
    if unsafe { wh::WinHttpReceiveResponse(request.0, std::ptr::null_mut()) } == 0 {
        return Err(http_error(UpdateErrorKind::Network, "Waiting for GitHub"));
    }

    let status = query_u32(
        request.0,
        wh::WINHTTP_QUERY_STATUS_CODE | wh::WINHTTP_QUERY_FLAG_NUMBER,
    )
    .unwrap_or(0);
    let etag = query_string(request.0, wh::WINHTTP_QUERY_ETAG).filter(|value| is_entity_tag(value));
    let final_url = follow_redirects
        .then(|| query_option_string(request.0, wh::WINHTTP_OPTION_URL))
        .flatten();
    Ok(OpenResponse {
        _connect: connect,
        request,
        status,
        etag,
        final_url,
    })
}

pub(super) fn get(
    session: &Handle,
    host: &str,
    path: &str,
    headers: &str,
    follow_redirects: bool,
) -> Result<Response, UpdateError> {
    let response = open_response(session, host, path, headers, follow_redirects)?;
    let body = read_body(response.request.0)?;
    Ok(Response {
        status: response.status,
        etag: response.etag,
        body,
        final_url: response.final_url,
    })
}

fn trusted_asset_redirect(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("https://") else {
        return false;
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let (host, port) = authority
        .split_once(':')
        .map(|(host, port)| (host, Some(port)))
        .unwrap_or((authority, None));
    if port.is_some_and(|port| port != "443") {
        return false;
    }
    host.eq_ignore_ascii_case("github.com")
        || host.eq_ignore_ascii_case("release-assets.githubusercontent.com")
        || host.eq_ignore_ascii_case("objects.githubusercontent.com")
        || host
            .to_ascii_lowercase()
            .ends_with(".githubusercontent.com")
}

/// Stream the GitHub release installer to a temporary file. The release URL
/// is restricted to this repository's x64 setup asset and the
/// final redirect must remain on GitHub's release asset hosts.
pub fn download_installer(
    url: &str,
    destination: &std::path::Path,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<(), UpdateError> {
    use std::io::Write;

    if !is_installer_url(url) {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidData,
            "The release does not contain a valid Music Player installer URL.",
        ));
    }
    let (host, path) = split_https_url(url).ok_or_else(|| {
        UpdateError::new(
            UpdateErrorKind::InvalidData,
            "Invalid installer download URL.",
        )
    })?;
    let session = open_session()?;
    let download_timeout = Duration::from_secs(60).as_millis() as i32;
    unsafe {
        wh::WinHttpSetTimeouts(
            session.0,
            download_timeout,
            download_timeout,
            download_timeout,
            download_timeout,
        );
    }
    let response = open_response(&session, host, path, "", true)?;
    if !(200..300).contains(&response.status) {
        return Err(UpdateError::new(
            UpdateErrorKind::Network,
            format!(
                "GitHub returned HTTP {} for the installer download",
                response.status
            ),
        ));
    }
    if !response
        .final_url
        .as_deref()
        .is_some_and(trusted_asset_redirect)
    {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidData,
            "The installer download redirected outside GitHub's release asset service.",
        ));
    }

    const MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;
    let total = query_string(response.request.0, wh::WINHTTP_QUERY_CONTENT_LENGTH)
        .and_then(|length| length.parse::<u64>().ok());
    if total.is_some_and(|length| length == 0 || length > MAX_INSTALLER_BYTES) {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidData,
            "The installer size is invalid or exceeds 512 MiB.",
        ));
    }

    let parent = destination.parent().ok_or_else(|| {
        UpdateError::new(
            UpdateErrorKind::InvalidData,
            "Invalid installer destination.",
        )
    })?;
    std::fs::create_dir_all(parent).map_err(|error| {
        UpdateError::new(
            UpdateErrorKind::Network,
            format!("Could not create the update download folder: {error}"),
        )
    })?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = destination.with_file_name(format!(
        ".MusicPlayer-Setup-{}-{nonce}.partial",
        std::process::id()
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|error| {
            UpdateError::new(
                UpdateErrorKind::Network,
                format!("Could not prepare the installer file: {error}"),
            )
        })?;

    let result = (|| {
        let mut downloaded = 0u64;
        let mut last_reported = 0u64;
        let mut buffer = vec![0u8; 64 * 1024];
        let deadline = Instant::now() + Duration::from_secs(30 * 60);
        loop {
            if Instant::now() > deadline {
                return Err(UpdateError::new(
                    UpdateErrorKind::Timeout,
                    "The installer download timed out.",
                ));
            }
            let mut available = 0u32;
            if unsafe { wh::WinHttpQueryDataAvailable(response.request.0, &mut available) } == 0 {
                return Err(http_error(
                    UpdateErrorKind::Network,
                    "Checking installer download",
                ));
            }
            if available == 0 {
                break;
            }
            let requested = available.min(buffer.len() as u32);
            let mut read = 0u32;
            if unsafe {
                wh::WinHttpReadData(
                    response.request.0,
                    buffer.as_mut_ptr() as *mut c_void,
                    requested,
                    &mut read,
                )
            } == 0
            {
                return Err(http_error(
                    UpdateErrorKind::Network,
                    "Reading installer download",
                ));
            }
            if read == 0 {
                break;
            }
            downloaded = downloaded.saturating_add(read as u64);
            if downloaded > MAX_INSTALLER_BYTES || total.is_some_and(|length| downloaded > length) {
                return Err(UpdateError::new(
                    UpdateErrorKind::InvalidData,
                    "The installer download exceeded its declared size.",
                ));
            }
            file.write_all(&buffer[..read as usize]).map_err(|error| {
                UpdateError::new(
                    UpdateErrorKind::Network,
                    format!("Could not save the installer download: {error}"),
                )
            })?;
            if downloaded.saturating_sub(last_reported) >= 512 * 1024 {
                progress(downloaded, total);
                last_reported = downloaded;
            }
        }
        if downloaded < 1024 || total.is_some_and(|length| downloaded != length) {
            return Err(UpdateError::new(
                UpdateErrorKind::InvalidData,
                "The installer download was incomplete.",
            ));
        }
        file.flush().map_err(|error| {
            UpdateError::new(
                UpdateErrorKind::Network,
                format!("Could not finish saving the installer: {error}"),
            )
        })?;
        file.sync_all().map_err(|error| {
            UpdateError::new(
                UpdateErrorKind::Network,
                format!("Could not finish saving the installer: {error}"),
            )
        })?;
        Ok(downloaded)
    })();
    drop(file);

    let downloaded = match result {
        Ok(downloaded) => downloaded,
        Err(error) => {
            let _ = std::fs::remove_file(&temporary);
            return Err(error);
        }
    };
    let mut header = [0u8; 2];
    let is_pe_executable = std::fs::File::open(&temporary)
        .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut header))
        .is_ok()
        && header == *b"MZ";
    if !is_pe_executable {
        let _ = std::fs::remove_file(&temporary);
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidData,
            "The downloaded file is not a Windows installer executable.",
        ));
    }
    if destination.exists() {
        std::fs::remove_file(destination).map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            UpdateError::new(
                UpdateErrorKind::Network,
                format!("Could not replace the previous installer: {error}"),
            )
        })?;
    }
    std::fs::rename(&temporary, destination).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        UpdateError::new(
            UpdateErrorKind::Network,
            format!("Could not finish saving the installer: {error}"),
        )
    })?;
    progress(downloaded, total);
    Ok(())
}


}
#[cfg(windows)]
pub use win_http::download_installer;

#[cfg(not(windows))]
mod unix_http {
    use super::*;
    use std::io::{Read, Write};

    pub(super) struct Response {
        pub status: u32,
        pub etag: Option<String>,
        pub body: Vec<u8>,
        #[allow(dead_code)]
        pub final_url: Option<String>,
    }

    impl Response {
        pub fn is_success(&self) -> bool {
            (200..300).contains(&self.status)
        }
        pub fn is_rate_limited(&self) -> bool {
            self.status == 403 || self.status == 429
        }
    }

    pub(super) fn get_url(
        url: &str,
        etag: Option<&str>,
    ) -> Result<Response, UpdateError> {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(REQUEST_TIMEOUT)
            .timeout_read(RESPONSE_BODY_TIMEOUT)
            .timeout_write(REQUEST_TIMEOUT)
            .build();
        let mut req = agent
            .get(url)
            .set("User-Agent", &format!("MusicPlayer/{}", current_version()))
            .set("Accept", "application/vnd.github+json")
            .set("X-GitHub-Api-Version", "2022-11-28");
        if let Some(tag) = etag {
            req = req.set("If-None-Match", tag.trim());
        }
        let resp = match req.call() {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(e)) => {
                return Err(UpdateError::new(
                    UpdateErrorKind::Network,
                    format!("GitHub request failed: {e}"),
                ));
            }
        };
        let status = resp.status() as u32;
        let etag = resp.header("etag").map(str::to_owned).filter(|v| is_entity_tag(v));
        let final_url = Some(resp.get_url().to_string());
        let mut body = Vec::new();
        let mut reader = resp.into_reader();
        let mut buf = [0u8; 32 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if body.len().saturating_add(n) > 8 * 1024 * 1024 {
                        return Err(UpdateError::new(
                            UpdateErrorKind::InvalidData,
                            "GitHub release metadata exceeded the supported size.",
                        ));
                    }
                    body.extend_from_slice(&buf[..n]);
                }
                Err(e) => {
                    return Err(UpdateError::new(
                        UpdateErrorKind::Network,
                        format!("Reading GitHub response failed: {e}"),
                    ));
                }
            }
        }
        Ok(Response {
            status,
            etag,
            body,
            final_url,
        })
    }

    pub(super) fn download_file(
        url: &str,
        destination: &std::path::Path,
        mut progress: impl FnMut(u64, Option<u64>),
    ) -> Result<(), UpdateError> {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(30))
            .timeout_read(Duration::from_secs(60))
            .build();
        let resp = agent
            .get(url)
            .set("User-Agent", &format!("MusicPlayer/{}", current_version()))
            .call()
            .map_err(|e| UpdateError::new(UpdateErrorKind::Network, format!("Download failed: {e}")))?;
        let total = resp
            .header("content-length")
            .and_then(|v| v.parse::<u64>().ok());
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                UpdateError::new(UpdateErrorKind::Network, format!("Could not create folder: {e}"))
            })?;
        }
        let mut file = std::fs::File::create(destination).map_err(|e| {
            UpdateError::new(UpdateErrorKind::Network, format!("Could not create file: {e}"))
        })?;
        let mut reader = resp.into_reader();
        let mut buf = [0u8; 64 * 1024];
        let mut downloaded = 0u64;
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    file.write_all(&buf[..n]).map_err(|e| {
                        UpdateError::new(UpdateErrorKind::Network, format!("Write failed: {e}"))
                    })?;
                    downloaded += n as u64;
                    progress(downloaded, total);
                }
                Err(e) => {
                    return Err(UpdateError::new(
                        UpdateErrorKind::Network,
                        format!("Download read failed: {e}"),
                    ));
                }
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn download_installer(
    url: &str,
    destination: &std::path::Path,
    progress: impl FnMut(u64, Option<u64>),
) -> Result<(), UpdateError> {
    if !is_installer_url(url) {
        return Err(UpdateError::new(
            UpdateErrorKind::InvalidData,
            "The release does not contain a valid Music Player installer URL.",
        ));
    }
    unix_http::download_file(url, destination, progress)
}

fn parse_releases(body: &[u8]) -> Result<Vec<Release>, UpdateError> {
    let values: Vec<Value> = serde_json::from_slice(body).map_err(|error| {
        UpdateError::new(
            UpdateErrorKind::InvalidData,
            format!("GitHub returned invalid release data: {error}"),
        )
    })?;
    Ok(values
        .iter()
        .map(|value| Release {
            tag: value
                .get("tag_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            url: value
                .get("html_url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            draft: value.get("draft").and_then(Value::as_bool).unwrap_or(false),
            prerelease: value
                .get("prerelease")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            body: value
                .get("body")
                .and_then(Value::as_str)
                .map(sanitize_release_notes)
                .unwrap_or_default(),
            installer_url: value
                .get("assets")
                .and_then(Value::as_array)
                .and_then(|assets| {
                    assets.iter().find_map(|asset| {
                        let name = asset.get("name").and_then(Value::as_str)?;
                        if name != "MusicPlayer-Setup-x64.exe" {
                            return None;
                        }
                        asset
                            .get("browser_download_url")
                            .and_then(Value::as_str)
                            .filter(|url| is_installer_url(url))
                            .map(str::to_owned)
                    })
                }),
        })
        .collect())
}

fn sanitize_release_notes(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))
        .take(32_000)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn select_latest(releases: &[Release], include_prerelease: bool) -> Option<Release> {
    let mut best: Option<(ReleaseVersion, &Release)> = None;
    for release in releases {
        if release.draft || (!include_prerelease && release.prerelease) {
            continue;
        }
        if !is_release_page(&release.url) {
            continue;
        }
        let Some(version) = ReleaseVersion::parse(&release.tag) else {
            continue;
        };
        if best.map(|(current, _)| version > current).unwrap_or(true) {
            best = Some((version, release));
        }
    }
    best.map(|(_, release)| release.clone())
}

#[cfg(windows)]
fn stable_release_from_redirect(session: &win_http::Handle) -> Result<Option<Release>, UpdateError> {
    let response = win_http::get(session, RELEASES_PAGE_HOST, LATEST_STABLE_PATH, "", true)?;
    if !response.is_success() {
        return Err(UpdateError::new(
            UpdateErrorKind::Network,
            format!(
                "GitHub returned HTTP {} for the stable release page",
                response.status
            ),
        ));
    }
    let Some(final_url) = response.final_url else {
        return Ok(None);
    };
    let Some((_, path)) = split_https_url(&final_url) else {
        return Ok(None);
    };
    if !path
        .get(..RELEASE_TAG_PATH_PREFIX.len())
        .map(|prefix| prefix.eq_ignore_ascii_case(RELEASE_TAG_PATH_PREFIX))
        .unwrap_or(false)
    {
        return Ok(None);
    }
    let tag = percent_decode(&path[RELEASE_TAG_PATH_PREFIX.len()..]);
    let Some(version) = ReleaseVersion::parse(&tag) else {
        return Ok(None);
    };
    if version.is_prerelease() {
        return Ok(None);
    }
    let url = format!("{REPOSITORY_URL}/releases/tag/{tag}");
    if !is_release_page(&url) {
        return Ok(None);
    }
    let installer_url =
        format!("{REPOSITORY_URL}/releases/download/{tag}/MusicPlayer-Setup-x64.exe");
    Ok(Some(Release {
        tag,
        url,
        draft: false,
        prerelease: false,
        body: String::new(),
        installer_url: is_installer_url(&installer_url).then_some(installer_url),
    }))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let digits = &value[index + 1..index + 3];
            if let Ok(byte) = u8::from_str_radix(digits, 16) {
                output.push(byte);
                index += 3;
                continue;
            }
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

/// Blocking port of `GitHubUpdates.GetLatestAsync`. Call from a worker thread.
/// A single retry handles transient WinHTTP timeouts and connection resets,
/// which are common on slower TLS/proxy paths. Rate limits and malformed
/// responses are returned immediately rather than retried.
#[cfg(windows)]
pub fn get_latest(
    include_prerelease: bool,
    etag: Option<&str>,
    cached_release: Option<&Release>,
    channel_is_current: bool,
) -> Result<UpdateCheck, UpdateError> {
    // Try direct HTTPS first (avoids 15-20s Windows WPAD auto-proxy hangs on
    // home/mobile/VPN networks), then fall back to automatic system proxy.
    let proxy_modes = [
        wh::WINHTTP_ACCESS_TYPE_NO_PROXY,
        wh::WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    ];
    let mut last_error = None;
    for (index, access_type) in proxy_modes.iter().copied().enumerate() {
        match get_latest_once(
            include_prerelease,
            etag,
            cached_release,
            channel_is_current,
            access_type,
        ) {
            Ok(check) => return Ok(check),
            Err(error)
                if matches!(
                    error.kind,
                    UpdateErrorKind::Timeout | UpdateErrorKind::Network
                ) =>
            {
                last_error = Some(error);
                if index + 1 < proxy_modes.len() {
                    std::thread::sleep(UPDATE_RETRY_DELAY);
                }
            }
            Err(error) => return Err(error),
        }
    }
    // If api.github.com timed out or failed on the stable channel, try the
    // lightweight github.com/releases/latest redirect before reporting offline.
    if !include_prerelease {
        for access_type in proxy_modes {
            if let Ok(session) = win_http::open_session_with_proxy(access_type) {
                if let Ok(release) = stable_release_from_redirect(&session) {
                    return Ok(UpdateCheck {
                        releases: release.iter().cloned().collect(),
                        release,
                        etag: None,
                    });
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| {
        UpdateError::new(
            UpdateErrorKind::Network,
            "Could not reach GitHub to check for updates.",
        )
    }))
}

#[cfg(windows)]
fn get_latest_once(
    include_prerelease: bool,
    etag: Option<&str>,
    cached_release: Option<&Release>,
    channel_is_current: bool,
    access_type: u32,
) -> Result<UpdateCheck, UpdateError> {
    let session = win_http::open_session_with_proxy(access_type)?;
    let cached_eligible = channel_is_current && is_eligible(cached_release, include_prerelease);
    let conditional = cached_eligible && etag.map(|value| is_entity_tag(value)).unwrap_or(false);

    let mut headers =
        String::from("Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n");
    if conditional {
        headers.push_str("If-None-Match: ");
        headers.push_str(etag.unwrap_or_default().trim());
        headers.push_str("\r\n");
    }

    let response = win_http::get(
        &session,
        RELEASES_API_HOST,
        RELEASES_API_PATH,
        &headers,
        false,
    )?;
    if response.status == 304 {
        let release = if cached_eligible {
            cached_release.cloned()
        } else {
            None
        };
        return Ok(UpdateCheck {
            releases: release.iter().cloned().collect(),
            release,
            etag: response.etag.or_else(|| etag.map(str::to_string)),
        });
    }

    // GitHub occasionally rate-limits unauthenticated clients. The stable
    // `releases/latest` page is a narrow fallback: the final redirect must
    // identify this repository and a tagged stable release.
    if response.is_rate_limited() && !include_prerelease {
        let release = stable_release_from_redirect(&session)?;
        return Ok(UpdateCheck {
            releases: release.iter().cloned().collect(),
            release,
            etag: None,
        });
    }

    if !response.is_success() {
        let kind = if response.is_rate_limited() {
            UpdateErrorKind::RateLimited
        } else {
            UpdateErrorKind::Network
        };
        return Err(UpdateError::new(
            kind,
            format!(
                "GitHub returned HTTP {} for the release listing",
                response.status
            ),
        ));
    }

    let mut releases = parse_releases(&response.body)?;
    releases.retain(|release| is_eligible(Some(release), include_prerelease));
    releases.sort_by(|left, right| {
        let left = ReleaseVersion::parse(&left.tag).unwrap_or_default();
        let right = ReleaseVersion::parse(&right.tag).unwrap_or_default();
        right.cmp(&left)
    });
    releases.dedup_by(|left, right| left.tag.eq_ignore_ascii_case(&right.tag));
    Ok(UpdateCheck {
        release: select_latest(&releases, include_prerelease),
        releases,
        etag: response.etag,
    })
}

#[cfg(not(windows))]
pub fn get_latest(
    include_prerelease: bool,
    etag: Option<&str>,
    cached_release: Option<&Release>,
    channel_is_current: bool,
) -> Result<UpdateCheck, UpdateError> {
    let cached_eligible = channel_is_current && is_eligible(cached_release, include_prerelease);
    let conditional_etag = if cached_eligible { etag } else { None };
    let url = format!("https://{RELEASES_API_HOST}{RELEASES_API_PATH}");
    let response = unix_http::get_url(&url, conditional_etag)?;
    if response.status == 304 {
        let release = if cached_eligible {
            cached_release.cloned()
        } else {
            None
        };
        return Ok(UpdateCheck {
            releases: release.iter().cloned().collect(),
            release,
            etag: response.etag.or_else(|| etag.map(str::to_string)),
        });
    }
    if !response.is_success() {
        let kind = if response.is_rate_limited() {
            UpdateErrorKind::RateLimited
        } else {
            UpdateErrorKind::Network
        };
        return Err(UpdateError::new(
            kind,
            format!("GitHub returned HTTP {} for the release listing", response.status),
        ));
    }
    let mut releases = parse_releases(&response.body)?;
    releases.retain(|release| is_eligible(Some(release), include_prerelease));
    releases.sort_by(|left, right| {
        let left = ReleaseVersion::parse(&left.tag).unwrap_or_default();
        let right = ReleaseVersion::parse(&right.tag).unwrap_or_default();
        right.cmp(&left)
    });
    releases.dedup_by(|left, right| left.tag.eq_ignore_ascii_case(&right.tag));
    Ok(UpdateCheck {
        release: select_latest(&releases, include_prerelease),
        releases,
        etag: response.etag,
    })
}
