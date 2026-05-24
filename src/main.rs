//! demgg_collector — entry point.
//!
//! Locates Steam's httpcache, scans it for Deadlock replay URLs, downloads
//! the `.meta.bz2` metadata files into a local `matches/` directory, and
//! watches the cache for new ones until the user stops the program.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use clap::Parser;

mod downloader;
mod manifest;
mod scanner;
mod url_parser;

/// demgg_collector — local Deadlock match metadata collector for tournament observers.
///
/// Run this before a tournament, keep the console window open. While Deadlock's
/// client requests match metadata (post-game screens, history views), this
/// program transparently mirrors the `.meta.bz2` files into ./matches/.
#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// Do a single sweep of the cache and exit (no live watcher).
    #[arg(long)]
    once: bool,
}

/// Locate `Steam/appcache/httpcache/`. Tries `steamlocate` first; falls back
/// to a bounded search under the user's home directory if the primary path
/// doesn't exist (some non-standard Steam installs).
fn locate_steam_httpcache() -> Option<PathBuf> {
    if let Ok(steam_dir) = steamlocate::SteamDir::locate() {
        let candidate = steam_dir.path().join("appcache").join("httpcache");
        if candidate.exists() {
            return Some(candidate);
        }
    }

    // Fallback: scan a few levels under the home directory for an `appcache/httpcache` pair.
    if let Some(home) = home_dir() {
        for entry in walkdir::WalkDir::new(&home)
            .max_depth(6)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_dir())
        {
            if entry.file_name() == "httpcache" {
                let parent = entry.path().parent().and_then(|p| p.file_name());
                if parent.is_some_and(|p| p == "appcache") {
                    return Some(entry.path().to_path_buf());
                }
            }
        }
    }
    None
}

/// Read the user's home directory without pulling in the `dirs` crate.
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Output directory for downloaded files: always `./matches/` next to the exe.
fn output_dir() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    exe_dir.join("matches")
}

fn print_banner() {
    println!("==============================================");
    println!(" demgg_collector  v{}", env!("CARGO_PKG_VERSION"));
    println!(" Local Deadlock match metadata collector");
    println!("==============================================");
}

fn main() {
    print_banner();

    let args = Args::parse();

    let Some(cache_dir) = locate_steam_httpcache() else {
        eprintln!("[ERROR] Could not locate Steam httpcache directory.");
        eprintln!("        Make sure Steam is installed.");
        eprintln!("        Window will close in 30 seconds.");
        std::thread::sleep(std::time::Duration::from_secs(30));
        std::process::exit(1);
    };

    let out_dir = output_dir();
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!(
            "[ERROR] Cannot create output directory {}: {e}",
            out_dir.display()
        );
        std::thread::sleep(std::time::Duration::from_secs(30));
        std::process::exit(1);
    }

    println!("[INFO] Steam cache: {}", cache_dir.display());
    println!("[INFO] Output dir:  {}", out_dir.display());

    // Load the manifest so we don't redownload matches from previous sessions.
    let mut manifest = manifest::Manifest::load_or_create(&out_dir);
    println!("[INFO] Known matches in manifest: {}", manifest.len());
    println!();

    // One-shot sweep of the existing cache contents.
    println!("[SCAN] Scanning existing cache...");
    scanner::scan_directory(&cache_dir, &mut manifest, &out_dir);
    println!("[SCAN] Initial scan complete. Total matches: {}\n", manifest.len());

    if args.once {
        return;
    }

    // Live watcher loop with self-recovery: if the OS watcher errors out
    // (e.g. cache directory recreated), pause briefly and restart.
    println!("[WATCH] Watching for new matches. Press Ctrl+C to stop.");
    println!();
    loop {
        if let Err(e) = scanner::watch_directory(&cache_dir, &mut manifest, &out_dir) {
            eprintln!("[WARN] Watcher error: {e}. Restarting in 10s...");
            std::thread::sleep(std::time::Duration::from_secs(10));
        }
    }
}