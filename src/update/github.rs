//! GitHub release metadata and a bounded, SHA-256-checked download to a caller-owned file.
//! Run on a worker thread: WinHTTP is synchronous and uses Windows TLS validation.
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs::File,
    io::{Seek, Write},
    mem::{size_of, size_of_val},
    ptr,
    time::{Duration, Instant},
};
use url::{Position, Url};
use windows::{
    Win32::Networking::WinHttp::*,
    core::{HSTRING, PCWSTR, w},
};

// Pin both requests to the same repository identity across GitHub renames.
const RELEASES: &str = "https://api.github.com/repositories/1493827030/releases";
const ASSET: &str = "AlderFlow-Update-x64.exe";
const MAX_BYTES: u64 = 256 * 1024 * 1024;
const CANCELLED: &str = "已取消下載。";

pub(crate) enum Check {
    NoRelease,
    Current,
    Available(Release),
}

#[derive(Clone)]
pub(crate) struct Release {
    asset_id: u64,
    pub(crate) version: String,
    pub(crate) notes: String,
    pub(crate) size: u64,
    pub(crate) digest: String,
}

#[derive(Deserialize)]
struct Metadata {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Channel {
    Stable,
    Develop,
}

impl Default for Channel {
    fn default() -> Self {
        Self::installed()
    }
}

impl Channel {
    pub(crate) fn installed() -> Self {
        if env!("CARGO_PKG_VERSION_PRE").starts_with("dev.") {
            Self::Develop
        } else {
            Self::Stable
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Stable => "穩定版",
            Self::Develop => "開發版",
        }
    }

    fn version(self, release: &Metadata) -> Option<Version> {
        if release.draft || release.prerelease != (self == Self::Develop) {
            return None;
        }
        let version = Version::parse(release.tag_name.strip_prefix('v')?).ok()?;
        if !version.build.is_empty() {
            return None;
        }
        match self {
            Self::Stable if version.pre.is_empty() => Some(version),
            Self::Develop => {
                // Only the CI's vX.Y.Z-dev.N series, never unrelated betas or RCs.
                let number = version.pre.as_str().strip_prefix("dev.")?;
                if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                Some(version)
            }
            _ => None,
        }
    }
}

fn metadata<T: serde::de::DeserializeOwned>(
    suffix: &str, deadline: Instant,
) -> Result<Option<T>, String> {
    if Instant::now() >= deadline {
        return Err("查詢版本逾時，請稍後再試。".into());
    }
    let url = Url::parse(&format!("{RELEASES}{suffix}")).expect("fixed GitHub API URL");
    let response = Response::get(&url, true)?;
    if response.status == 404 {
        return Ok(None);
    }
    response.require_success()?;
    let mut json = Vec::new();
    response.read(4 * 1024 * 1024, deadline, |chunk, _| {
        json.extend_from_slice(chunk);
        Ok(())
    })?;
    serde_json::from_slice(&json).map(Some)
        .map_err(|_| "無法讀取 GitHub 的版本資訊，請稍後再試。".into())
}

fn latest_release(channel: Channel, deadline: Instant) -> Result<Option<(Version, Metadata)>, String> {
    if channel == Channel::Stable {
        let Some(release) = metadata::<Metadata>("/latest", deadline)? else {
            return Ok(None);
        };
        let version = channel.version(&release).ok_or("GitHub 回傳的穩定版標籤或發行狀態不正確。")?;
        return Ok(Some((version, release)));
    }

    // GitHub's /latest excludes prereleases. Skip stable releases and other
    // preview series, walking older pages only if no develop build is visible.
    const PAGE: usize = 30;
    for page in 1u32.. {
        let path = format!("?per_page={PAGE}&page={page}");
        let Some(releases) = metadata::<Vec<Metadata>>(&path, deadline)? else {
            return Ok(None);
        };
        let last = releases.len() < PAGE;
        let newest = releases.into_iter().filter_map(|release| {
            channel.version(&release).map(|version| (version, release))
        }).max_by(|a, b| a.0.cmp_precedence(&b.0));
        if newest.is_some() || last {
            return Ok(newest);
        }
    }
    Ok(None)
}

pub(crate) fn check(channel: Channel) -> Result<Check, String> {
    let deadline = Instant::now() + Duration::from_secs(45);
    let Some((version, latest)) = latest_release(channel, deadline)? else {
        return Ok(Check::NoRelease);
    };
    let current = Version::parse(VERSION).map_err(|_| "無法辨識目前版本。")?;
    // An explicit channel switch can intentionally return to an older stable
    // build. Within a channel, never offer the same version or a downgrade.
    if channel == Channel::installed() && !version.cmp_precedence(&current).is_gt() {
        return Ok(Check::Current);
    }

    let asset = latest.assets.into_iter()
        .find(|a| a.id != 0 && a.name == ASSET && a.state == "uploaded")
        .ok_or_else(|| format!("v{version} 尚未提供 Windows x64 更新檔，請稍後再試。"))?;
    if !(1..=MAX_BYTES).contains(&asset.size) {
        return Err("更新檔大小不符合限制，已停止更新。".into());
    }
    let digest = asset.digest.as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("GitHub 未提供有效的 SHA-256 校驗值，已停止更新。")?
        .to_ascii_lowercase();

    let body = latest.body.unwrap_or_default();
    let mut notes: String = body.trim().chars().take(4000).collect();
    if notes.len() < body.trim().len() {
        notes.push('…');
    }
    Ok(Check::Available(Release {
        asset_id: asset.id,
        version: version.to_string(),
        notes,
        size: asset.size,
        digest,
    }))
}

pub(crate) fn download(
    release: &Release,
    out: &mut File,
    progress: impl Fn(u64) -> bool,
) -> Result<(), String> {
    if !(1..=MAX_BYTES).contains(&release.size) {
        return Err("更新檔大小不符合限制。".into());
    }
    let deadline = Instant::now() + Duration::from_secs(15 * 60);
    // Request the exact asset selected above; only the GitHub CDN may receive a redirect.
    let mut url = Url::parse(&format!("{RELEASES}/assets/{}", release.asset_id))
        .map_err(|_| "無法建立更新檔網址。")?;
    let mut redirects = 0;
    let response = loop {
        if !progress(0) {
            return Err(CANCELLED.into());
        }
        let response = Response::get(&url, false)?;
        if !matches!(response.status, 301 | 302 | 303 | 307 | 308) {
            response.require_success()?;
            break response;
        }
        if redirects >= 3 {
            return Err("GitHub 更新檔轉址次數過多。".into());
        }
        url = response.asset_location()?;
        redirects += 1;
    };

    out.set_len(0).and_then(|_| out.rewind())
        .map_err(|e| format!("無法準備更新暫存檔：{e}"))?;
    let mut hasher = Sha256::new();
    let received = response.read(release.size, deadline, |chunk, total| {
        out.write_all(chunk).map_err(|e| format!("無法儲存更新檔：{e}"))?;
        hasher.update(chunk);
        if !progress(total) {
            return Err(CANCELLED.into());
        }
        Ok(())
    })?;
    if received != release.size {
        return Err("更新檔下載不完整，請重新下載。".into());
    }
    let digest: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if digest != release.digest {
        return Err("更新檔的 SHA-256 與 GitHub 發布的校驗值不符，已停止更新。".into());
    }
    out.sync_all().map_err(|e| format!("無法寫入更新檔：{e}"))
}

struct InternetHandle(*mut c_void);

impl InternetHandle {
    fn new(raw: *mut c_void) -> Result<Self, String> {
        if raw.is_null() {
            Err(format!("無法建立 GitHub 連線：{}", std::io::Error::last_os_error()))
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for InternetHandle {
    fn drop(&mut self) {
        unsafe { let _ = WinHttpCloseHandle(self.0); }
    }
}

// Drop the request before its parent handles.
struct Response {
    request: InternetHandle,
    _connection: InternetHandle,
    _session: InternetHandle,
    status: u32,
}

fn network_error(e: windows::core::Error) -> String {
    format!("無法連線至 GitHub，請檢查網路後重試。{e}")
}

impl Response {
    fn get(url: &Url, api: bool) -> Result<Self, String> {
        let host = HSTRING::from(url.host_str().ok_or("更新網址缺少主機名稱。")?);
        let path = HSTRING::from(&url[Position::BeforePath..Position::AfterQuery]);
        let extras = if api {
            "Accept: application/vnd.github+json\r\nCache-Control: no-cache\r\n"
        } else {
            "Accept: application/octet-stream\r\n"
        };
        let headers: Vec<u16> = extras.encode_utf16().collect();
        let none = PCWSTR::null();
        unsafe {
            let session = InternetHandle::new(WinHttpOpen(
                w!("AlderFlow-Updater"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, none, none, 0,
            ))?;
            WinHttpSetTimeouts(session.0, 5000, 8000, 10000, 15000).map_err(network_error)?;
            let connection = InternetHandle::new(WinHttpConnect(
                session.0, &host, INTERNET_DEFAULT_HTTPS_PORT, 0,
            ))?;
            let request = InternetHandle::new(WinHttpOpenRequest(
                connection.0, w!("GET"), &path, none, none, ptr::null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH | WINHTTP_FLAG_ESCAPE_DISABLE_QUERY,
            ))?;
            // Follow only release asset redirects ourselves. Never forward credentials.
            let disabled = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION
                | WINHTTP_DISABLE_COOKIES;
            WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&disabled.to_ne_bytes()))
                .map_err(network_error)?;
            WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0).map_err(network_error)?;
            WinHttpReceiveResponse(request.0, ptr::null_mut()).map_err(network_error)?;
            let mut status = 0u32;
            let mut len = size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, none,
                Some(ptr::from_mut(&mut status).cast()), &mut len, ptr::null_mut(),
            ).map_err(network_error)?;
            Ok(Self { request, _connection: connection, _session: session, status })
        }
    }

    fn require_success(&self) -> Result<(), String> {
        match self.status {
            200 => Ok(()),
            403 | 429 => Err("GitHub 暫時限制存取，請稍後再試。".into()),
            code => Err(format!("無法取得更新，GitHub 回應 HTTP {code}。")),
        }
    }

    fn asset_location(&self) -> Result<Url, String> {
        let mut location = vec![0u16; 8192];
        let mut len = size_of_val(location.as_slice()) as u32;
        unsafe {
            WinHttpQueryHeaders(
                self.request.0, WINHTTP_QUERY_LOCATION, PCWSTR::null(),
                Some(location.as_mut_ptr().cast()), &mut len, ptr::null_mut(),
            ).map_err(|_| "GitHub 回傳的下載位置無效。")?;
        }
        let text = String::from_utf16(&location[..len as usize / 2])
            .map_err(|_| "無法辨識 GitHub 下載位置。")?;
        let url = Url::parse(text.trim_end_matches('\0')).map_err(|_| "更新檔轉址無效。")?;
        if url.scheme() != "https" || url.port_or_known_default() != Some(443)
            || !url.username().is_empty() || url.password().is_some() || url.fragment().is_some()
            || !matches!(url.host_str(), Some("release-assets.githubusercontent.com"
                | "objects.githubusercontent.com" | "github-releases.githubusercontent.com"))
        {
            return Err("更新檔轉址不屬於允許的 GitHub 下載站台。".into());
        }
        Ok(url)
    }

    fn read(
        &self, limit: u64, deadline: Instant,
        mut consume: impl FnMut(&[u8], u64) -> Result<(), String>,
    ) -> Result<u64, String> {
        let mut buffer = vec![0u8; 64 * 1024];
        let mut total = 0;
        loop {
            if Instant::now() >= deadline {
                return Err("下載逾時，請稍後再試。".into());
            }
            let mut count = 0u32;
            unsafe {
                WinHttpReadData(
                    self.request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut count,
                ).map_err(network_error)?;
            }
            if count == 0 {
                return Ok(total);
            }
            total += u64::from(count);
            if total > limit {
                return Err("伺服器傳回的資料超過預期大小，已停止更新。".into());
            }
            consume(&buffer[..count as usize], total)?;
        }
    }
}
