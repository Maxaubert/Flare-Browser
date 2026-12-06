# Flare Browser

A fast native browser for Windows with vertical tabs. Built with Rust, Slint and Microsoft Edge WebView2.
It has a style of its own and reuses code from [Flare](https://github.com/Maxaubert/Flare), the terminal for AI CLIs.

Status: early work. The first version is being built.

## Planned for v1
- Vertical tab sidebar
- Address bar, back, forward, reload
- Session restore: tabs reopen on start, logins stay
- Bookmarks and searchable history
- Downloads list and find in page (Ctrl+F)
- Built-in ad and tracker blocking
- A terminal panel (Ctrl+`), docked right, bottom or left, or in its own window

## Build
Needs Windows 10 or 11 with the WebView2 Runtime (part of Windows 11) and Rust (the version in `rust-toolchain.toml`).

```sh
pwsh -NoProfile -File tools/fetch-conpty.ps1   # the terminal's ConPTY, hash-checked
cargo build --release -p fb          # target/release/FlareBrowser.exe
FlareBrowser.exe [--user-data-dir <dir>] [url]
```

Tests: `cargo nextest run --workspace`, and the headless end-to-end suite:
`cargo run -p fb-e2e --release -- --exe target/release/FlareBrowser.exe`.

## Licence
Proprietary. See [LICENSE](LICENSE).

Flare Browser ships code by others: [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) (Slint, ConPTY, the WebView2
loader, SQLite, adblock-rust) and [THIRD-PARTY-CRATES.md](THIRD-PARTY-CRATES.md) (the Rust crates, made by
`tools/notices/gen-notices.ps1`). Both ship next to the exe.

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)
