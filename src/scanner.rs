//! Filesystem scanner: initial sweep of Steam's httpcache + live watcher
//! that picks up new cache entries as Steam writes them.

use std::path::Path;
use std::time::Duration;

use notify::event::{CreateKind, ModifyKind};
use notify::{EventKind, RecursiveMode, Watcher};

use crate::downloader;
use crate::manifest::Manifest;
use crate::url_parser::{self, ReplayInfo};

/// Process one found URL: parse it, dedup against the manifest,
/// download the `.meta.bz2` file, and record the result.
///
/// Silently skips URLs we don't care about (dem URLs, already-downloaded
/// matches, parse failures).
fn handle_url(url: &str, manifest: &mut Manifest, out_dir: &Path) {
    
    let Some(info) = ReplayInfo::from_url(url) else {
        return;
    };

    // We only download `.meta.bz2` files. `.dem.bz2` URLs are ignored —
    // full replays are large and observers/teams can collect those manually.
    let Some(salt) = info.metadata_salt else {
        return;
    };

    if manifest.already_have(info.match_id) {
        return;
    }

    // Print the "finding" message before download so the user sees activity
    // even if the download takes a few seconds.
    print!(
        "[FOUND] match {} (cluster {}) -> downloading... ",
        info.match_id, info.cluster_id
    );
    // Flush stdout so the line shows immediately, not after the download.
    use std::io::Write;
    let _ = std::io::stdout().flush();

    match downloader::download_meta(&info, out_dir) {
        Ok((filename, size)) => {
            manifest.record(info.match_id, info.cluster_id, salt, &filename);
            println!("OK ({} KB). Total: {}", size / 1024, manifest.len());
        }
        Err(e) => {
            println!("FAIL: {e}");
        }
    }
}

/// Recursive sweep of the cache directory at startup.
/// Picks up any replay URLs that are already in the cache when we start.
pub fn scan_directory(dir: &Path, manifest: &mut Manifest, out_dir: &Path) {
    walk(dir, manifest, out_dir);
}

fn walk(dir: &Path, manifest: &mut Manifest, out_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, manifest, out_dir);
        } else if path.is_file() {
            if let Some(url) = url_parser::extract_replay_url(&path) {
                handle_url(&url, manifest, out_dir);
            }
        }
    }
}

/// Live watcher loop. Blocks waiting for filesystem events from the OS;
/// returns only if the watcher itself errors out. The caller (main) should
/// restart it after a short delay.
pub fn watch_directory(
    cache_dir: &Path,
    manifest: &mut Manifest,
    out_dir: &Path,
) -> notify::Result<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut watcher = notify::recommended_watcher(tx)?;
    watcher.watch(cache_dir, RecursiveMode::Recursive)?;

    // .recv() blocks until the next FS event — zero CPU between events.
    while let Ok(Ok(event)) = rx.recv() {
        // We care about file creates and data modifications. Other events
        // (rename, remove, metadata-only changes) are ignored.
        let is_data_modify = matches!(event.kind, EventKind::Modify(ModifyKind::Data(_)));
        let is_file_create = matches!(
            event.kind,
            EventKind::Create(CreateKind::Any | CreateKind::File)
        );
        if !is_data_modify && !is_file_create {
            continue;
        }

        for path in event.paths {
            if !path.is_file() {
                continue;
            }
            // Give Steam a moment to write at least the header bytes.
            // If we miss this time, Modify(Data) events will retry.
            std::thread::sleep(Duration::from_millis(50));
            if let Some(url) = url_parser::extract_replay_url(&path) {
                handle_url(&url, manifest, out_dir);
            }
        }
    }
    Ok(())
}