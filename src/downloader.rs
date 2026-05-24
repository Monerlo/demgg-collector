//! Download `.meta.bz2` files from Valve's replay CDN.
//!
//! These URLs work without any authentication once you know the salt —
//! the salt itself is the capability. The collector obtains salts by
//! observing Steam's HTTP cache; the actual download is just an anonymous
//! GET request to `replay<N>.valve.net`.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use crate::url_parser::ReplayInfo;

/// Shared HTTP agent. Pooled inside the agent — TCP/TLS connections are
/// reused across downloads. Initialized lazily on first use.
static HTTP_CLIENT: OnceLock<ureq::Agent> = OnceLock::new();

fn client() -> &'static ureq::Agent {
    HTTP_CLIENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .new_agent()
    })
}

/// Errors that can occur during a download attempt.
#[derive(Debug)]
pub enum DownloadError {
    /// The URL had no metadata_salt (it was a dem URL). We don't download dems.
    NoMetadataSalt,
    /// HTTP transport, TLS, or non-2xx response.
    Http(String),
    /// Local file I/O failed (disk full, permission denied, etc.).
    Io(std::io::Error),
}

impl core::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NoMetadataSalt => write!(f, "no metadata_salt in URL (skipping)"),
            Self::Http(s) => write!(f, "HTTP error: {s}"),
            Self::Io(e) => write!(f, "I/O error: {e}"),
        }
    }
}

/// Download a match's `.meta.bz2` file from Valve into `out_dir`.
///
/// Returns `(filename, size_in_bytes)` on success. The file is named
/// `{match_id}.meta.bz2`.
///
/// Implements simple retry: up to 3 attempts with a short backoff.
/// Writes atomically via a `.tmp` file + rename, so partial downloads
/// from crashes or interrupted runs never appear as completed files.
pub fn download_meta(
    info: &ReplayInfo,
    out_dir: &Path,
) -> Result<(String, usize), DownloadError> {
    let url = info.meta_url().ok_or(DownloadError::NoMetadataSalt)?;
    let filename = format!("{}.meta.bz2", info.match_id);
    let target = out_dir.join(&filename);

    let max_retries: u32 = 3;
    let mut last_err: Option<String> = None;

    for attempt in 1..=max_retries {
        match try_download(&url, &target) {
            Ok(size) => return Ok((filename, size)),
            Err(e) => {
                last_err = Some(e.to_string());
                if attempt < max_retries {
                    // Exponential-ish backoff: 2s, 4s, 6s.
                    std::thread::sleep(Duration::from_secs(2 * u64::from(attempt)));
                }
            }
        }
    }

    Err(DownloadError::Http(
        last_err.unwrap_or_else(|| "unknown".into()),
    ))
}

/// One download attempt. Network or write errors propagate to the retry loop.
fn try_download(url: &str, target: &Path) -> Result<usize, DownloadError> {
    let mut resp = client()
        .get(url)
        .call()
        .map_err(|e| DownloadError::Http(format!("{e}")))?;

    // ureq 3.x returns Err on non-2xx by default, but we guard anyway.
    if !resp.status().is_success() {
        return Err(DownloadError::Http(format!("status {}", resp.status())));
    }

    // Read the whole body into memory. Meta files are tiny (tens of KB),
    // so a single in-memory buffer is fine.
    let mut buf = Vec::with_capacity(64 * 1024);
    resp.body_mut()
        .as_reader()
        .read_to_end(&mut buf)
        .map_err(DownloadError::Io)?;

    // Atomic write: temp file + rename. If we crash mid-write, the partial
    // .tmp is harmless and will be overwritten on the next attempt.
    let tmp = target.with_extension("bz2.tmp");
    {
        let mut f = std::fs::File::create(&tmp).map_err(DownloadError::Io)?;
        f.write_all(&buf).map_err(DownloadError::Io)?;
        f.sync_all().map_err(DownloadError::Io)?;
    }
    std::fs::rename(&tmp, target).map_err(DownloadError::Io)?;

    Ok(buf.len())
}