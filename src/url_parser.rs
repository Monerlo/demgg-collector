//! Parser for Deadlock replay URLs found inside Steam's binary httpcache files.
//!
//! Steam stores cached HTTP responses in `appcache/httpcache/<name>` as opaque
//! binary blobs: a header section with the URL and HTTP metadata, followed by
//! the response body. We don't parse the whole format — we just read the first
//! few hundred bytes and look for a `replay*.valve.net` URL inside.

use memchr::{memchr, memmem};
use serde::{Deserialize, Serialize};

/// Deadlock's Steam app ID. Replay URLs always contain this segment in the path.
const DEADLOCK_APP_ID: &str = "1422450";

/// How many bytes to read from the start of each cache file.
/// The URL is always near the top of the header, so 256 bytes is plenty.
const MAX_BYTES_TO_READ: usize = 256;

/// The hostname suffix we scan for. All replay servers are named
/// `replay<NNN>.valve.net`.
const SEARCH_SEQUENCE: &[u8] = b".valve.net";

/// Characters that mark the end of a URL inside the binary cache header.
const PATH_END_MARKERS: [u8; 6] = [b' ', b'\'', b'\0', b'\n', b'\r', b'"'];

/// A parsed replay URL. Each URL is either a metadata file (`.meta.bz2`)
/// or a full replay file (`.dem.bz2`) — never both — so exactly one of
/// `metadata_salt` / `replay_salt` is set.
///
/// The "salt" is a per-match random token that Valve issues to authorized
/// clients (match participants and observers). Without it the file on
/// Valve's CDN cannot be downloaded.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ReplayInfo {
    /// Deadlock match ID.
    pub match_id: u64,
    /// Numeric ID of the replay server cluster (e.g. 404 in `replay404.valve.net`).
    pub cluster_id: u32,
    /// Salt for the `.meta.bz2` (post-game stats) file, if this URL was a meta URL.
    pub metadata_salt: Option<u32>,
    /// Salt for the `.dem.bz2` (full replay) file, if this URL was a dem URL.
    pub replay_salt: Option<u32>,
}

impl ReplayInfo {
    /// Parse a replay URL like:
    ///   http://replay404.valve.net/1422450/37959196_937530290.meta.bz2
    ///   http://replay183.valve.net/1422450/42476710_428480166.dem.bz2
    ///
    /// Returns `None` if the URL doesn't match the expected shape.
    pub fn from_url(url: &str) -> Option<Self> {
        // Drop any "?query" suffix.
        let base = url.split_once('?').map_or(url, |(p, _)| p);

        // Extract cluster ID from the "replay{N}.valve.net/" prefix.
        let (cluster_str, rest) = base
            .strip_prefix("http://replay")?
            .split_once(".valve.net/")?;

        // `rest` is now: "1422450/{match}_{salt}.{meta|dem}.bz2"
        // Take just the filename part after the last slash.
        let name = rest.rsplit_once('/').map(|(_, n)| n)?;

        let cluster_id: u32 = cluster_str.parse().ok()?;

        // `.meta.bz2` → metadata file
        if let Some(stem) = name.strip_suffix(".meta.bz2") {
            let (match_str, salt_str) = stem.split_once('_')?;
            return Some(Self {
                cluster_id,
                match_id: match_str.parse().ok()?,
                metadata_salt: salt_str.parse().ok(),
                replay_salt: None,
            });
        }

        // `.dem.bz2` → full replay file
        if let Some(stem) = name.strip_suffix(".dem.bz2") {
            let (match_str, salt_str) = stem.split_once('_')?;
            return Some(Self {
                cluster_id,
                match_id: match_str.parse().ok()?,
                metadata_salt: None,
                replay_salt: salt_str.parse().ok(),
            });
        }

        None
    }

    /// Rebuild the full `.meta.bz2` URL from the parsed components.
    /// Returns `None` if this `ReplayInfo` was parsed from a dem URL
    /// (no `metadata_salt` available).
    pub fn meta_url(&self) -> Option<String> {
        let salt = self.metadata_salt?;
        Some(format!(
            "http://replay{}.valve.net/{}/{}_{}.meta.bz2",
            self.cluster_id, DEADLOCK_APP_ID, self.match_id, salt
        ))
    }
}

/// Read the first bytes of a cache file and try to extract a Deadlock
/// replay URL from the embedded HTTP cache header.
///
/// Returns `None` if the file isn't a Deadlock replay cache entry — which
/// is the common case, since httpcache holds responses from many sources.
pub fn extract_replay_url(path: &std::path::Path) -> Option<String> {
    use std::io::Read;

    let mut file = std::fs::File::open(path).ok()?;
    let mut data = vec![0u8; MAX_BYTES_TO_READ];
    let bytes_read = file.read(&mut data).ok()?;
    data.truncate(bytes_read);

    let finder = memmem::Finder::new(SEARCH_SEQUENCE);

    // A file may contain multiple ".valve.net" occurrences; check each.
    for i in finder.find_iter(&data) {
        // Walk backwards to find the start of the hostname.
        // Hostname chars: alphanumeric or '.'.
        let host_start = (0..i)
            .rev()
            .find(|&pos| !data[pos].is_ascii_alphanumeric() && data[pos] != b'.')
            .map_or(0, |pos| pos + 1);
        let host_end = i + SEARCH_SEQUENCE.len();

        let host = match core::str::from_utf8(&data[host_start..host_end]) {
            Ok(s) => s,
            Err(_) => continue,
        };

        // Only replay-server hostnames are interesting; skip other *.valve.net.
        if !host.starts_with("replay") {
            continue;
        }

        // The URL path follows the hostname — find the first '/' after it.
        let path_start = match memchr(b'/', &data[host_end..]) {
            Some(pos) => host_end + pos,
            None => continue,
        };
        let path_slice = &data[path_start..];

        // Find the earliest path-terminator in the slice, then unwrap it via match.
        let earliest_marker = PATH_END_MARKERS
            .into_iter()
            .filter_map(|m| memchr(m, path_slice))
            .min();
        let path_end = match earliest_marker {
            Some(p) => p,
            None => continue,
        };

        let url_path = match core::str::from_utf8(&path_slice[..path_end]) {
            Ok(s) => s,
            Err(_) => continue,
        };

        // Restrict to Deadlock; ignore replay URLs from other Source games.
        if !url_path.contains(DEADLOCK_APP_ID) {
            continue;
        }

        return Some(format!("http://{host}{url_path}"));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_meta_url() {
        let info = ReplayInfo::from_url(
            "http://replay404.valve.net/1422450/37959196_937530290.meta.bz2",
        )
        .unwrap();
        assert_eq!(info.cluster_id, 404);
        assert_eq!(info.match_id, 37959196);
        assert_eq!(info.metadata_salt, Some(937530290));
        assert_eq!(info.replay_salt, None);
    }

    #[test]
    fn parses_dem_url() {
        let info = ReplayInfo::from_url(
            "http://replay183.valve.net/1422450/42476710_428480166.dem.bz2",
        )
        .unwrap();
        assert_eq!(info.cluster_id, 183);
        assert_eq!(info.match_id, 42476710);
        assert_eq!(info.metadata_salt, None);
        assert_eq!(info.replay_salt, Some(428480166));
    }

    #[test]
    fn handles_query_string() {
        let info = ReplayInfo::from_url(
            "http://replay404.valve.net/1422450/37959196_937530290.meta.bz2?v=2",
        )
        .unwrap();
        assert_eq!(info.match_id, 37959196);
    }

    #[test]
    fn rebuilds_meta_url() {
        let info = ReplayInfo {
            match_id: 37959196,
            cluster_id: 404,
            metadata_salt: Some(937530290),
            replay_salt: None,
        };
        assert_eq!(
            info.meta_url().unwrap(),
            "http://replay404.valve.net/1422450/37959196_937530290.meta.bz2"
        );
    }
}