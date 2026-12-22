# import-browser

A small tool, run by hand, that reads a Zen or Chrome profile and writes the JSON file that
`FlareBrowser.exe --import-file` takes (spec section 6.1, plan PR 4 and PR 5). It is a workspace member but not part
of the app or its installer.

```
cargo run -p import-browser -- zen --list
cargo run -p import-browser -- zen --profile "<folder name>" --counts
cargo run -p import-browser -- chrome --profile Default --counts
cargo run -p import-browser -- zen --profile "<folder name>" --out <scratch>\import.json
```

- `--list` shows the profiles with their cookie count and age. `--root DIR` replaces the default folder
  (`%APPDATA%\zen\Profiles`, `%LOCALAPPDATA%\Google\Chrome\User Data`).
- `--counts` prints totals and the top 20 sites, and writes nothing. `--out` writes the import file (it must not
  exist) and prints the same counts. The file holds cookie values: keep it in a scratch folder. The app deletes it.
- Nothing prints a cookie value, cookie name, address or title.

## What it does

- Every SQLite file is read from a COPY in a temp folder (with its `-wal`), so a running browser is fine.
  The originals are only read. A file the browser holds locked is reported, not forced.
- Zen: `cookies.sqlite` (plain text; cookies partitioned by top site are skipped), `places.sqlite` (history with
  visit count and time, bookmarks one folder level deep, http and https only).
- Chrome: `History`, `Bookmarks`, and `Network\Cookies`. A value that starts with `v10` or `v11` is AES-256-GCM
  with the key from `Local State`, unwrapped by Windows data protection (`CryptUnprotectData`) for the same user,
  opened through CNG (no crypto crate).
- **Chrome `v20` values (app-bound encryption, Chrome 127 and later) are counted and never copied.** Only Chrome's
  own elevation service may open them, on purpose, and this tool does not try. The counts say
  "N cookies are app-bound encrypted and cannot be copied".

## Checked on Max's PC (2026-12-14, counts only)

| Source | Cookies in file | Copyable | Not copyable |
|---|---|---|---|
| Zen `hu02knv2.Default (release)` | 1688 | 1415 | 273 partitioned |
| Chrome `Default` | 1249 | 0 | 1249 app-bound (v20) |
| Chrome `Profile 2` | 78 | 0 | 78 app-bound (v20) |

So Chrome cookies cannot be copied on this PC; Chrome's history and bookmarks can. The other Zen profile folder
(`hq1ng9m7.Default Profile`) has no cookie file.

## Tests

`cargo nextest run -p import-browser`: fixture SQLite files made in the tests (no real profile, no secret), the
published AES-GCM test vector, a DPAPI round trip, the v20 rule, the host hash Chrome 130 puts before values.
