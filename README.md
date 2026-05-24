# demgg-collector

Local Deadlock match metadata collector for tournament observers.

Watches Steam's HTTP cache and mirrors `.meta.bz2` files from Valve's replay CDN into a local `matches/` directory. Run it before a tournament, keep the window open, and every match metadata that Deadlock's client fetches gets archived.

## Install

Download the latest build for your platform from [Releases](https://github.com/Monerlo/demgg-collector/releases/latest):

- **Windows** — `demgg-collector-vX.Y.Z-x86_64-pc-windows-msvc.zip`
- **Linux** — `demgg-collector-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz`
- **macOS (Apple Silicon)** — `demgg-collector-vX.Y.Z-aarch64-apple-darwin.tar.gz`

Extract the archive anywhere, then run `demgg-collector` (or `demgg-collector.exe` on Windows).

> On Windows, SmartScreen may warn that the publisher is unknown — click **More info → Run anyway**. The binary is unsigned; if you don't trust it, build from source (see below).

### From source (requires Rust 1.75+)

```bash
cargo install --git https://github.com/Monerlo/demgg-collector
```

## Usage

```bash
demgg-collector              # scan + watch for new matches (default)
demgg-collector --once       # one-shot scan, then exit
demgg-collector --help
```

Output goes to `./matches/` next to the executable, with a `salts.jsonl` manifest tracking what's already been downloaded so re-runs don't redownload.

## How it works

When Deadlock's client requests match metadata (post-game screen, match history), Steam caches the response in `Steam/appcache/httpcache/`. Each cache entry contains a URL to `replay<N>.valve.net` with a `metadata_salt` parameter — the salt is the capability, no authentication required.

demgg-collector scans the cache, extracts the URLs, downloads the `.meta.bz2` files, and records what it grabbed. The watch mode uses OS-level filesystem notifications so new matches are picked up within seconds of appearing in the cache.

## Building

```bash
git clone https://github.com/Monerlo/demgg-collector
cd demgg-collector
cargo build --release
# binary at ./target/release/demgg-collector
```

Requires Rust 1.75 or newer.

## License

Dual-licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.
