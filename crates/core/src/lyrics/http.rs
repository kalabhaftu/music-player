//! Minimal blocking HTTPS GET built on WinHTTP.
//!
//! The original app uses `HttpClient` for LRCLIB. The shipping binary already
//! links WinHTTP for update checks, so lyrics searches use the same stack
//! instead of spawning PowerShell (which can be blocked by execution policy or
//! endpoint security and masked the real network error).

use std::time::Duration;
#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use windows_sys::Win32::Foundation::GetLastError;
#[cfg(windows)]
use windows_sys::Win32::Networking::WinHttp as wh;

pub struct HttpResponse {
    pub status: u32,
    pub body: Vec<u8>,
}

#[cfg(windows)]
struct Handle(*mut c_void);

#[cfg(windows)]
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                wh::WinHttpCloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn wide(value: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn split_https_url(url: &str) -> Result<(&str, &str), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "Only HTTPS URLs are supported.".to_string())?;
    let split = rest
        .find('/')
        .ok_or_else(|| "The request URL is missing a path.".to_string())?;
    let host = &rest[..split];
    let path = &rest[split..];
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        return Err("The request URL is missing a host.".to_string());
    }
    Ok((host, path))
}

#[cfg(windows)]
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

#[cfg(windows)]
fn winhttp_failure(message: &str) -> String {
    format!("{message} (Windows error {}).", unsafe { GetLastError() })
}

#[cfg(windows)]
fn read_body(request: *mut c_void, timeout: Duration) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if std::time::Instant::now() > deadline {
            return Err("The lyrics request timed out.".to_string());
        }
        let mut available = 0u32;
        if unsafe { wh::WinHttpQueryDataAvailable(request, &mut available) } == 0 {
            return Err(winhttp_failure("Could not query lyrics response bytes"));
        }
        if available == 0 {
            break;
        }
        const MAX_LYRICS_RESPONSE: usize = 2 * 1024 * 1024;
        if available as usize > MAX_LYRICS_RESPONSE.saturating_sub(body.len()) {
            return Err("The lyrics response was too large.".to_string());
        }
        let mut chunk = vec![0u8; available as usize];
        let mut read = 0u32;
        if unsafe {
            wh::WinHttpReadData(
                request,
                chunk.as_mut_ptr() as *mut c_void,
                available,
                &mut read,
            )
        } == 0
        {
            return Err(winhttp_failure("Could not read lyrics response bytes"));
        }
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }
    Ok(body)
}

/// Performs a blocking HTTPS GET using WinHTTP.
pub fn get(url: &str, user_agent: &str, timeout: Duration) -> Result<HttpResponse, String> {
    get_with_headers(url, user_agent, timeout, "application/json", None)
}

pub fn get_with_headers(
    url: &str,
    user_agent: &str,
    timeout: Duration,
    accept: &str,
    bearer: Option<&str>,
) -> Result<HttpResponse, String> {
    let (host, _) = split_https_url(url)?;
    // Some public mirrors require credentials or have exhausted their quota.
    // Do not repeat a known rejection for every track in a prefetch batch.
    use std::sync::{LazyLock, Mutex};
    use std::time::Instant;
    static DENIED: LazyLock<Mutex<std::collections::HashMap<String, Instant>>> =
        LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));
    let endpoint = url.split('?').next().unwrap_or(url);
    if bearer.is_none() && DENIED.lock().unwrap_or_else(|e| e.into_inner())
        .get(endpoint).is_some_and(|at| at.elapsed() < Duration::from_secs(300)) {
        return Err(format!("{host} recently denied access. Trying other sources."));
    }
    // Keep provider requests on the same bounded recovery policy. LRCLIB is
    // often used for the first lookup, so giving it fewer attempts made weak
    // connections look like an immediate no-match while fallbacks kept going.
    let max_retries = 2;
    if bearer.is_some_and(|token| token.bytes().any(|byte| !byte.is_ascii_graphic())) {
        return Err("Invalid lyrics service token.".to_string());
    }

    for attempt in 0..=max_retries {
        match get_once(url, user_agent, timeout, accept, bearer, attempt > 0) {
            Ok(response) if retryable_status(response.status) && attempt < max_retries => {
                let delay = retry_delay(attempt);
                crate::log::LocalAppLog::shared().warning(
                    "lyrics-network",
                    &format!(
                        "HTTP {} from {host}; retry {}/{} in {:.1}s.",
                        response.status,
                        attempt + 1,
                        max_retries,
                        delay.as_secs_f32()
                    ),
                );
                std::thread::sleep(delay);
            }
            Ok(response) => {
                if bearer.is_none() && matches!(response.status, 401 | 402) {
                    let mut denied = DENIED.lock().unwrap_or_else(|e| e.into_inner());
                    denied.retain(|_, at| at.elapsed() < Duration::from_secs(300));
                    if denied.len() < 32 { denied.insert(endpoint.to_owned(), Instant::now()); }
                }
                if response.status == 429 {
                    crate::log::LocalAppLog::shared().warning(
                        "lyrics-network",
                        &format!(
                            "{host} rate-limited a lyrics request; automatic retry was skipped."
                        ),
                    );
                } else if retryable_status(response.status) {
                    crate::log::LocalAppLog::shared().error(
                        "lyrics-network",
                        &format!(
                            "{host} returned HTTP {} after {} attempt(s).",
                            response.status,
                            attempt + 1
                        ),
                        None,
                    );
                } else if matches!(response.status, 204 | 404) {
                    crate::log::LocalAppLog::shared().info(
                        "lyrics-network",
                        &format!(
                            "{host} had no lyrics result for this request (HTTP {}).",
                            response.status
                        ),
                    );
                } else if response.status >= 400 {
                    crate::log::LocalAppLog::shared().warning(
                        "lyrics-network",
                        &format!(
                            "{host} returned HTTP {} for a lyrics request.",
                            response.status
                        ),
                    );
                } else if attempt > 0 {
                    crate::log::LocalAppLog::shared().info(
                        "lyrics-network",
                        &format!(
                            "Recovered connection to {host} after {} attempt(s).",
                            attempt + 1
                        ),
                    );
                }
                return Ok(response);
            }
            Err(error)
                if attempt < max_retries && error != "The lyrics response was too large." =>
            {
                let delay = retry_delay(attempt);
                crate::log::LocalAppLog::shared().warning(
                    "lyrics-network",
                    &format!(
                        "Transient request failure at {host}; retry {}/{} in {:.1}s: {error}",
                        attempt + 1,
                        max_retries,
                        delay.as_secs_f32()
                    ),
                );
                std::thread::sleep(delay);
            }
            Err(error) => {
                crate::log::LocalAppLog::shared().error(
                    "lyrics-network",
                    &format!(
                        "Lyrics request to {host} failed after {} attempt(s).",
                        attempt + 1
                    ),
                    Some(&error),
                );
                return Err(error);
            }
        }
    }

    unreachable!("the retry loop always returns or performs a retry")
}

fn retryable_status(status: u32) -> bool {
    matches!(status, 408 | 425 | 500 | 502 | 503 | 504)
}

fn retry_delay(attempt: usize) -> Duration {
    match attempt {
        0 => Duration::from_millis(350),
        1 => Duration::from_millis(900),
        _ => Duration::from_millis(1_800),
    }
}

#[cfg(windows)]
fn get_once(
    url: &str,
    user_agent: &str,
    timeout: Duration,
    accept: &str,
    bearer: Option<&str>,
    bypass_auto_proxy: bool,
) -> Result<HttpResponse, String> {
    let (host, path) = split_https_url(url)?;
    let agent = wide(user_agent);
    let primary_access = if bypass_auto_proxy {
        wh::WINHTTP_ACCESS_TYPE_NO_PROXY
    } else {
        wh::WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    };
    let mut raw_session = unsafe {
        wh::WinHttpOpen(
            agent.as_ptr(),
            primary_access,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if raw_session.is_null() {
        raw_session = unsafe {
            wh::WinHttpOpen(
                agent.as_ptr(),
                wh::WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
    }
    if raw_session.is_null() {
        return Err(winhttp_failure("Could not open an HTTPS session"));
    }
    let session = Handle(raw_session);
    let millis = timeout.as_millis().min(i32::MAX as u128) as i32;
    unsafe {
        wh::WinHttpSetTimeouts(session.0, millis, millis, millis, millis);
    }

    let host = wide(host);
    let connect = Handle(unsafe { wh::WinHttpConnect(session.0, host.as_ptr(), 443, 0) });
    if connect.0.is_null() {
        return Err(winhttp_failure("Could not connect to the lyrics service"));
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
        return Err(winhttp_failure("Could not create the lyrics request"));
    }

    let policy = if bearer.is_some() {
        wh::WINHTTP_OPTION_REDIRECT_POLICY_NEVER
    } else {
        wh::WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP
    };
    unsafe {
        wh::WinHttpSetOption(
            request.0,
            wh::WINHTTP_OPTION_REDIRECT_POLICY,
            &policy as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }

    let mut headers = format!("Accept: {accept}\r\n");
    if let Some(token) = bearer {
        headers.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    let headers = wide(&headers);
    if unsafe {
        wh::WinHttpSendRequest(
            request.0,
            headers.as_ptr(),
            headers.len().saturating_sub(1) as u32,
            std::ptr::null(),
            0,
            0,
            0,
        )
    } == 0
    {
        return Err(winhttp_failure("Could not send the lyrics request"));
    }
    if unsafe { wh::WinHttpReceiveResponse(request.0, std::ptr::null_mut()) } == 0 {
        return Err(winhttp_failure("The lyrics service did not respond"));
    }

    let status = query_u32(
        request.0,
        wh::WINHTTP_QUERY_STATUS_CODE | wh::WINHTTP_QUERY_FLAG_NUMBER,
    )
    .ok_or_else(|| winhttp_failure("Could not read the lyrics HTTP status"))?;
    let body = read_body(request.0, timeout)?;
    Ok(HttpResponse { status, body })
}

#[cfg(not(windows))]
fn get_once(
    url: &str,
    user_agent: &str,
    timeout: Duration,
    accept: &str,
    bearer: Option<&str>,
    _bypass_auto_proxy: bool,
) -> Result<HttpResponse, String> {
    let _ = split_https_url(url)?;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(timeout)
        .timeout_read(timeout)
        .timeout_write(timeout)
        .build();
    let mut req = agent
        .get(url)
        .set("User-Agent", user_agent)
        .set("Accept", accept);
    if let Some(token) = bearer {
        req = req.set("Authorization", &format!("Bearer {token}"));
    }
    let response = match req.call() {
        Ok(resp) => resp,
        Err(ureq::Error::Status(_code, resp)) => resp,
        Err(ureq::Error::Transport(err)) => {
            return Err(format!("Could not reach the lyrics service: {err}"));
        }
    };
    let status = response.status() as u32;
    let mut reader = response.into_reader();
    let mut body = Vec::new();
    const MAX_LYRICS_RESPONSE: usize = 2 * 1024 * 1024;
    let mut buf = [0u8; 16 * 1024];
    loop {
        match std::io::Read::read(&mut reader, &mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if body.len().saturating_add(n) > MAX_LYRICS_RESPONSE {
                    return Err("The lyrics response was too large.".to_string());
                }
                body.extend_from_slice(&buf[..n]);
            }
            Err(err) => return Err(format!("Could not read lyrics response bytes: {err}")),
        }
    }
    Ok(HttpResponse { status, body })
}
