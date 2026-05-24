//! On-disk manifest of collected matches.
//!
//! Tracks which match metadata files we've already downloaded, so that
//! re-observing the same match doesn't trigger redundant downloads.
//!
//! Format: JSON Lines (one JSON object per line) — append-only, written
//! after each successful download. Designed to be trivially parseable
//! by any external tool.

use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// File name of the manifest, written alongside the downloaded `.meta.bz2` files.
const MANIFEST_NAME: &str = "salts.jsonl";

/// One row in the manifest — the information we record per successfully
/// downloaded match.
#[derive(Debug, Serialize, Deserialize)]
pub struct ManifestEntry {
    pub match_id: u64,
    pub cluster_id: u32,
    pub metadata_salt: u32,
    /// File name (not full path) of the downloaded `.meta.bz2` relative to
    /// the manifest's directory.
    pub meta_file: String,
    pub downloaded_at: DateTime<Utc>,
}

/// Runtime state of the manifest. Owns the on-disk path and an in-memory
/// set of match IDs we've already recorded, for O(1) dedup checks.
pub struct Manifest {
    path: PathBuf,
    downloaded: HashSet<u64>,
}

impl Manifest {
    /// Load an existing manifest from `out_dir/salts.jsonl`, or start fresh
    /// if the file doesn't exist yet.
    ///
    /// Entries whose `.meta.bz2` file is missing on disk are silently dropped
    /// from the in-memory set — that way, if a user deletes a downloaded file,
    /// the collector will re-download it next time the same URL appears.
    pub fn load_or_create(out_dir: &Path) -> Self {
        let path = out_dir.join(MANIFEST_NAME);
        let mut downloaded = HashSet::new();

        if let Ok(file) = std::fs::File::open(&path) {
            for line in BufReader::new(file).lines().map_while(Result::ok) {
                if line.trim().is_empty() {
                    continue;
                }
                // Skip malformed lines silently — old format, partial writes, etc.
                if let Ok(entry) = serde_json::from_str::<ManifestEntry>(&line) {
                    if out_dir.join(&entry.meta_file).exists() {
                        downloaded.insert(entry.match_id);
                    }
                }
            }
        }

        Self { path, downloaded }
    }

    /// Number of matches recorded so far.
    pub fn len(&self) -> usize {
        self.downloaded.len()
    }

    /// True if this match has already been downloaded and recorded.
    pub fn already_have(&self, match_id: u64) -> bool {
        self.downloaded.contains(&match_id)
    }

    /// Append a new entry to the manifest and update the in-memory set.
    /// Should be called only after the corresponding `.meta.bz2` file has
    /// been successfully written to disk.
    ///
    /// Write failures are logged to stderr but don't abort the program —
    /// the file is already saved, the manifest entry is a secondary record.
    pub fn record(
        &mut self,
        match_id: u64,
        cluster_id: u32,
        metadata_salt: u32,
        meta_file: &str,
    ) {
        let entry = ManifestEntry {
            match_id,
            cluster_id,
            metadata_salt,
            meta_file: meta_file.to_string(),
            downloaded_at: Utc::now(),
        };

        match serde_json::to_string(&entry) {
            Ok(line) => {
                match OpenOptions::new().create(true).append(true).open(&self.path) {
                    Ok(mut f) => {
                        if let Err(e) = writeln!(f, "{line}") {
                            eprintln!("[WARN] Failed to append to manifest: {e}");
                        }
                    }
                    Err(e) => {
                        eprintln!("[WARN] Failed to open manifest for append: {e}");
                    }
                }
            }
            Err(e) => {
                eprintln!("[WARN] Failed to serialize manifest entry: {e}");
            }
        }

        self.downloaded.insert(match_id);
    }
}