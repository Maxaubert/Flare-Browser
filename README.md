<p align="center"><img src="docs/assets/flare-browser-icon.png" width="128" alt="Flare Browser icon"></p>

# Flare Browser

A fast native browser for Windows with vertical tabs. Built with Rust, Slint and Microsoft Edge WebView2.
It has a style of its own and reuses code from [Flare](https://github.com/Maxaubert/Flare), the terminal for AI CLIs.

> [!NOTE]
> Status: pre-release. The v1 features below are built and tested headless, as a stack of pull requests that are
> not all merged yet. There is no release download yet: build it from source.

## Features
- **Tabs:** a vertical tab sidebar with drag to reorder, pinned tabs, Ctrl+Tab through the most recent, and
  Ctrl+Shift+T for the tab closed last. Tabs nobody looks at go to sleep to save memory.
- **Address bar:** back, forward, reload, and Ctrl+L for a centered address bar over the dimmed page, with
  suggestions from history, bookmarks and open tabs ("Switch to tab").
- **Session restore:** the tabs reopen on start, logins stay, and a second launch hands its address to the
  window that is open.
- **Bookmarks and history:** Ctrl+D to bookmark, a bookmarks page with folders (Ctrl+Shift+O), and a searchable
  history page (Ctrl+H).
- **Your data:** click the lock to see what a site keeps, clear it or forget the site; Ctrl+Shift+Delete clears
  history, cookies, cached files and the downloads list for a time you pick.
- **Rooms:** named sets of tabs, one per project, in one window. Make them in Settings > Tabs; Ctrl+Shift+Page Down
  goes to the next one.
- **Private windows:** Ctrl+Shift+N. History, cookies and logins there are forgotten when the last one closes;
  extensions are off in them.
- **Downloads and find:** a downloads list (Ctrl+J) and find in page (Ctrl+F, F3).
- **Ad and tracker blocking:** built in (adblock-rust), with a shield page to turn it off per site. Filter lists
  are fetched at run time.
- **Extensions:** install from the Chrome Web Store or from a folder or zip, an extensions page, and toolbar
  buttons with popups. Unpin and pin buttons back by a right click or in Settings.
- **Terminal panel:** Ctrl+` (the key can be changed) opens a terminal docked right, bottom or left, or in its
  own window, with tabs. A new tab can start Claude, Codex, Antigravity or a command of your own.
- **Claude as a browsing helper:** Claude in the terminal can read the page in front and, when Settings allow
  it, act in pages (click, type, scroll, navigate, tabs). A glow around the page and a labelled pointer show
  what it does.
- **Quick message:** Ctrl+Space opens a bar over the page; Enter sends the text to Claude in the terminal with
  the panel closed. The reply comes back as a small card in the page's corner, with Read all for the whole answer
  and a field to reply. Claude's questions show there too, with numbered picks.
- **Agent list:** the AI tools in your terminal tabs have rows in the sidebar: the task, and whether each one works,
  is done or needs you. A click opens its terminal tab. Questions from several agents wait their turn.
- **Now playing:** a tab that plays sound gets a card in the sidebar, with play, pause and skip where the page's player
  can be reached. Alt+V floats the video
  in a small window over the others, and puts it back.
- **Backups:** history, bookmarks, tabs and settings are copied every day and kept for up to seven days. History,
  downloads and sites you delete are deleted in the copies too; bookmarks you remove stay in them
  ([docs/installer.md](docs/installer.md)).
- **Settings:** one page behind the cog in the title bar (Ctrl+,), with General, Terminal, Extensions, Ad
  blocking and Toolbar sections.

## Build
Needs Windows 10 or 11 with the WebView2 Runtime (part of Windows 11) and Rust (the version in `rust-toolchain.toml`).

```sh
pwsh -NoProfile -File tools/fetch-conpty.ps1   # the terminal's ConPTY, hash-checked
pwsh -NoProfile -File tools/fetch-speech.ps1   # dictation's engine, hash-checked
pwsh -NoProfile -File tools/fetch-icons.ps1    # the icons for tiles, hash-checked (needs Node)
cargo build --release -p fb          # target/release/FlareBrowser.exe
FlareBrowser.exe [--user-data-dir <dir>] [url]
```

The setup program (Inno Setup 6): `pwsh -NoProfile -File tools/build-installer.ps1`. It compiles, and was not tried
yet: [docs/installer.md](docs/installer.md).

Tests: `cargo nextest run --workspace`, and the headless end-to-end suite:
`cargo run -p fb-e2e --release -- --exe target/release/FlareBrowser.exe`.

## Licence
Proprietary. See [LICENSE](LICENSE).

Flare Browser ships code by others: [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) (Slint, ConPTY, the WebView2
loader, SQLite, adblock-rust) and [THIRD-PARTY-CRATES.md](THIRD-PARTY-CRATES.md) (the Rust crates, made by
`tools/notices/gen-notices.ps1`). Both ship next to the exe.

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)
