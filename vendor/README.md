# Patched crates

A third-party crate we build with a change of ours. The repo holds **only the patch**, never the crate's source.
`tools/fetch-slint.ps1` downloads the pinned crate from crates.io, checks its SHA-256, applies the patch and writes
`vendor/run-tools-fetch-slint.ps1/` (gitignored), which `[patch.crates-io]` in the root `Cargo.toml` points at.

Run it before the first cargo command of a fresh clone or worktree, and again when the patch changes:

```sh
pwsh -NoProfile -File tools/fetch-slint.ps1
```

Without it cargo stops with "error: patch location `...\vendor\run-tools-fetch-slint.ps1\i-slint-backend-winit`
does not contain packages matching `i-slint-backend-winit`": that folder name is the hint (seen 2026-12-16 with
`cargo metadata`; `cargo fmt` does not need the folder). Cargo reads `[patch]` before any build script runs, so a
`build.rs` cannot print a better one. CI runs the script in `ci.yml` and `advisories.yml`. Dependabot does not run
it, so its cargo updates are expected to fail on the missing folder (not verified).

## i-slint-backend-winit 1.18.1 (Slint's winit backend), modified

| What | Value |
|---|---|
| Upstream | crates.io `i-slint-backend-winit` 1.18.1, registry checksum `dae4fcf1b19e9cb109984d2af87d2b9485388c619265bff71dd523133888bee2`, git `372cf0ee5577c3dfec309a45e7b778ba4e81b734` |
| Change | `i-slint-backend-winit.patch`: the chrome sink, in `lib.rs` and `renderer/sw.rs`. Everything else is as published. |
| Wired by | `[patch.crates-io]` and `[workspace] exclude` in the root `Cargo.toml` |

The patch is made with no context lines (`diff -U0`) and its hunks only add lines, so it quotes nothing of the
upstream files. The script applies it with `git apply --unidiff-zero`; the hash check makes the input exact.

### What the patch does

`set_chrome_sink(window, sink)` switches one window from the softbuffer present to a premultiplied buffer handed to
`sink` with the box of what changed. A window without a sink runs the upstream code. Nothing in the app calls it yet.
`ChromeBuffer` (the drawing half) is public so that a test can run it with no window
(`crates/fb/src/chrome_sink_test.rs`).

### Licence (checked 2026-12-16, texts in the fetched crate's `LICENSES`)

- The crate is `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0`.
- The app uses it under **Royalty-free 2.0**. Section 1 grants "use, reproduce, make available, modify, display,
  perform, distribute the Software as part of a Desktop, Mobile, or Web Application"; section 2 allows distributing it
  "modified or unmodified" with the attribution the app already shows (`AboutSlint`).
- Section 3 does not allow making Slint available **alone**, outside an application. This repo is public, so it
  carries no Slint source. The patch lines are ours; they are offered under the crate's three options, **GPL-3.0-only**
  among them, and mark the changed files with the date (GPL-3.0 section 5a).
- Section 3 also forbids removing licence notices: the script keeps the crate's notices as published.

### At a Slint update

1. Change `slint`, `slint-build` and the `i-slint-backend-winit` pin in the root `Cargo.toml` to the new version.
2. Change `$ver` and `$want` in `tools/fetch-slint.ps1` (`$want` is the crate's checksum on crates.io, the `checksum`
   line of an unpatched `Cargo.lock`).
3. Run the script. The patch has no context, so it can apply at the wrong place: check the result. To make it again,
   take the crate unpatched (`cargo fetch` without `[patch.crates-io]` puts it in the registry), make the change in a
   copy, then `diff -U0` of `lib.rs` and `renderer/sw.rs` against the registry copy, labels `a/` and `b/`.
4. Update this file, `THIRD-PARTY-NOTICES.md` and `deny.toml` if the licence names changed.
5. Run the gates. `chrome_sink_test` fails if the app's Slint is not the patched one.

Better than carrying it: ask Slint for a public hook that hands out the software renderer's buffer.
