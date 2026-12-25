# The setup program, the default browser and the backups

Built 2026-12-25. The setup script compiles, but the setup has **not been run yet**, on any PC. See "Not checked yet".

## The setup program

Inno Setup 6.7, `installer/FlareBrowser.iss`. Build it with:

```
pwsh -NoProfile -File tools/build-installer.ps1
```

It fetches ConPTY, builds the release, copies seven files to `target\installer\stage`, checks them, and writes
`target\installer\FlareBrowser-Setup-x64-<version>.exe`. It never starts the setup. `-NoBuild -From <folder>` takes a
build that is there already, `-Out <folder>` puts the result elsewhere.

- It installs for this user only, to `%LOCALAPPDATA%\Programs\FlareBrowser`, and never asks for admin rights.
- It makes a Start menu shortcut and no desktop shortcut.
- It tells Windows that the browser opens `http` and `https` links. It never makes it the default browser.
- It asks to close the browser first when it runs (the mutex `Local\FlareBrowser.Running`, which every normal run
  holds). A build started from the target folder counts too.
- An uninstall removes the files and the keys. The profile in `%APPDATA%\FlareBrowser` stays.
- It is not signed, so Windows can warn at the first start.

The C runtime is built into the programs (`.cargo/config.toml`, `+crt-static`): a clean Windows has no
`VCRUNTIME140.dll`. A DLL beside the app would not be enough, as `fb-claude.exe` is copied alone into the profile. The
build script refuses an exe that still asks for the DLL.

### The keys

All under `HKCU`, written and removed by the setup only. The app reads them and has no code that writes them, so a
build from the target folder can never register itself. The names are in `fb_win::names`; a unit test compares them with
the script.

| Key | What |
|---|---|
| `Software\Classes\FlareBrowserURL` | what opens a link: `FlareBrowser.exe --open-url "%1"` |
| `Software\Clients\StartMenuInternet\FlareBrowser` | the browser in Windows' list, with its `Capabilities` |
| `Software\RegisteredApplications`, value `Flare Browser` | points at those capabilities |

Everything after `--open-url` is the address, never a flag: a link can hold a quote, which would end its own argument.
Only `http` and `https` addresses open. A link never opens in a private window.

## The default browser

Settings > Advanced > Default browser says how it is. When Windows knows the browser and another one is the default,
the row has a button that opens Windows' own page for it. The app never asks by itself. The state is read when Settings
opens and when the window gets the keys back (`fb_win::default_browser`, `default_glue.rs`).

## The backups

In `<profile>\backups`, made by the store's thread (`fb-store/src/backup.rs`):

| Folder | What | Kept |
|---|---|---|
| `2026-12-24` | `browser.db`, `session.json` and `settings.json`, once per UTC day: 30 s after the start, then looked at each hour | 7 |
| `before-v3-2026-12-24` | `browser.db` before a new version changes its tables | 3 |
| `damaged-2026-12-23` | the last daily copy from before `browser.db` was found damaged | for good |

They hold no cookies, logins, passwords or extensions. They are on the same disk: they help against a bug or a damaged
file, not against a lost disk.

What you delete is deleted in the copies too (`fb-store/src/forget.rs`):

- history (an address, a time, a site, all), downloads taken off the list, and a site's permissions;
- the zoom of a site that neither the history nor the bookmarks of the copy hold any more, in its `settings.json`;
- "Forget this site" also takes the site's zoom, and removes each copy of `session.json` or `settings.json` that still
  names the site (another port or a longer host is another site);
- clearing all history also removes the copies of `session.json` (the tabs).

Bookmarks stay in the copies, also ones you remove. A database copy that cannot be changed is removed.

The live file loses it at once. The copies follow one at a time, when the store has nothing else to do. Until then
`backups\owed.json` holds what each copy still has to delete, so it is done in the next run when the browser or Windows
ends first. A copy that held something of it is written anew, so nothing of it stays readable in the file's free space.

Cost, measured 2026-12-25 with ten copies in place (`the_cost_of_ten_copies`), all ten together:

| `browser.db` | Daily copy | Delete an address | A time | A site | All |
|---|---|---|---|---|---|
| 12 MB | 0.06 s | 0.6 s | 0.9 s | 1.0 s | 0.2 s |
| 101 MB | 0.3 s | 3.8 s | 4.0 s | 6.3 s | 0.9 s |

The window does not wait for it. A suggestion or a write waits for one copy at most: about 0.6 s at 101 MB.

### Put a backup back

There is no button for it. Settings > Advanced > Profile files opens the folder. By hand:

1. Close the browser.
2. In the profile folder, delete `browser.db-wal` and `browser.db-shm` if they are there.
3. Copy the files you want from the backup's folder over the ones in the profile folder.

## Not checked yet

- The setup and the uninstall, on any PC: first in Windows Sandbox (a clean Windows), then on a real one.
- That Windows 11 lists the browser and lets you choose it with only `http` and `https` claimed.
- That the button opens the browser's own page in Windows' settings.
- A test script for a CI runner (install, keys, a link, uninstall), and the setup as a CI artifact.

Open: who signs it, updates, and the first release.
