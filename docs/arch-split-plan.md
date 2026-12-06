# Split plan: shell.rs, main.rs and fb-web's url.rs

Date: 2026-12-07. Status: **a proposal for Max's approval. Nothing here is done yet.**
Source: the audit of 2026-12-06 (`research/audit/2026-12-06-Flare-Browser.md`), findings 8, 9 and 43, issue #24.
Related: finding 10 (issue #23), the size of `start()` and of the `Ctl` struct.

PR 22 did only the safe extractions inside the big functions (`start()`, `WebHost::configure`, `on_page_event`).
It moved no code between files. This document is the written spec and the implementation plan for the moves.

## 1. Why

Three files hold most of the app's logic, and most changes touch them.

| File | Lines (2026-12-07) | What it mixes |
|---|---|---|
| `crates/fb/src/shell.rs` | 9375 | One `Shell` struct and one `impl Shell` block (lines 784 to 4396) for tabs, the airspace and still cover, the centered bar, tab sleep, extensions and the store bridge, the toolbar popup, keys, history, bookmarks, downloads, find and the page events. Its tests are lines 4471 to the end, about 4900 lines. |
| `crates/fb/src/main.rs` | 3908 | The Slint controller `Ctl` (sync and the `show_*` methods), the e2e command driver and state writer (`run_cmd`, `write_state`), the callback wiring (`wire_*`) and the startup (`start` and its helpers). |
| `crates/fb-web/src/url.rs` | 1613 | Address rules, and also the overlay state machine, `PhysRect`, the engine's status words and the pop-up policy. `lib.rs` says so in its own doc. |

A reader (or Claude) looks for the overlay phases or `PhysRect` in the wrong place. Each new feature grows the same
two files in `fb`, so reviews and merges are harder than they need to be.

## 2. Rules for every step

1. **Moves only.** A move PR changes no behaviour and no logic. Each commit is either a pure move or a pure
   follow-up fix (imports, `pub(super)`), never both, so `git blame -C -C` and a review can follow each line.
2. **No visibility widening when it can be avoided.** In Rust a child module sees the private items of its
   parents. So `shell/sleep.rs` can hold an `impl Shell` block that uses `Shell`'s private fields, with no change
   to them. The same holds for child modules of `main.rs` and `Ctl`. The other direction does not work: a private
   item written in `shell/air.rs` is seen only in `shell::air` and its children. So a moved method or function that
   the parent (`shell/mod.rs`), a sibling (`shell/events.rs`) or the split tests (`shell/tests/*.rs`) call gets
   `pub(super)` (or `pub(crate)` for a call from outside `shell`). Most cross-area `impl Shell` methods are of this
   kind, so the "fix visibilities" commit of each step is larger than a few lines, and the efforts below count it.
3. **Tests move with their code.** A test module goes into the new file of the code it tests, or into
   `shell/tests/<area>.rs`.
4. **The gates of build rule 11 pass on every PR**, plus the whole e2e suite against the release exe (headless),
   plus a check that the test count is the same before and after (`cargo nextest list` counts).
5. **One area per PR**, stacked, so each diff is small enough to read. Each PR says which lines moved where.
6. **When:** after the PR stack up to PR 22 is merged, on a branch from `main`, with nothing else open that
   touches these files (a move PR conflicts with everything that edits the same file).

## 3. Spec

### 3.1 `shell.rs` becomes a folder (finding 8)

`crates/fb/src/shell.rs` becomes `crates/fb/src/shell/mod.rs` plus child modules. `crate::shell::X` paths stay the
same for every caller, because the child modules' public items are re-exported from `mod.rs` where they are
public today.

| New file | What moves there (today's names) |
|---|---|
| `shell/mod.rs` | The types (`Shell`, `PageState`, `ShellView`, `RowView`, `UiAct`, `Security`, `InternalPage`, `StoreSite`, `MenuItem`, the constants), `new` and the `with_*` builders, `open`, `restore`, `wake`, `make_view`, the getters, `view`, and the tab basics (`new_tab`, `pick`, `close_tab`, `toggle_pin`, `toggle_sidebar`, `front_changed`, the tab drag, the tab menu, the tip). |
| `shell/air.rs` | The airspace and the still cover: `set_shown`, `log_shown`, `overlay_open`, `overlay_names`, `follow_overlay`, `apply_air`, `still_arrived`, `covering`, `hide_behind_still`, `hide_over_still`, `take_uncovered_hide`, `log_hide`, the `Airspace` struct, and the helper's view (`helper_script` to `helper_navigate`). |
| `shell/nav.rs` | Addresses and the internal pages: `submit_address`, `go_to`, `open_handed`, `saved_url`, `session`, `closed`, `reopen_closed`, `go`, `internal_page`, `close_pages_quiet`, `leave_pages`, `open_page`, `reload`, `LeftPage`, `Leg`, `follow_left_page`, `left_page_missed`, and the free functions `recordable`, `from_records`, `restorable`, `savable`, `without_fragment`, `saved_title`, `tab_title`. |
| `shell/sleep.rs` | Tab sleep: `is_asleep`, `sleep_level`, `kept_awake`, `playing`, `sleep_config`, `sleep_guard`, `sleep_facts`, `downloading`, `busy`, `can_sleep_now`, `sleep_tick`, `begin_sleep`, `own_answer`, `sleep_step`, `discard`, `woke_from_level_1`, `sleep_now`, `toggle_keep_awake`, `forget_sleep`, `ScrollRead`, `scroll_of`. |
| `shell/shield.rs` | The ad blocker's side: `take_requests`, `adblock_update`, `take_adblock_ops`, `shield`, `toggle_shield`, `close_shield`, `open_slint_site`, `shield_switch`, `shield_refresh`. |
| `shell/ext.rs` | Extensions and the store bridge: `exts` to `ext_action`, `store`, `store_page`, `ext_get`, `store_id_of`, `on_store_bridge`, `is_store_url`, `tab_on_store`, `tell_store_page(s)`, `ext_dialog`, `store_bridged`, `run_script`, `run_cdp`, `keep_answer`, `ask_extension`, `release_held`, `extension_answered`, `ExtPlan`, `ExtState`. |
| `shell/popup.rs` | The toolbar popup: `close_ext_popup` to `ext_popup`, `maybe_open_popup`, `on_popup_event`, `PopupPlace`, `popup_place`, `popup_rect`, `waiting_box`, `PopupFit`, the popup constants. |
| `shell/keys.rs` | `held`, `take_keys`, `popup_takes`, `takes_key`, `on_key`, `on_chord`, `fronted_by_key`, `ctrl_released`, `page_vk`. |
| `shell/records.rs` | History, bookmarks, downloads and find: `take_store_ops` to `find_bar` (today lines 3369 to 3936), `FindBar`. |
| `shell/omni.rs` | The centered bar: `address_typed`, `omni` to `pick_suggestion`, `Omni`. |
| `shell/events.rs` | `on_event`, `keep_blocked_count`, `back_to_committed`, `on_page_event`, `place`, `parent_moved`, `focus_page`, `close_all`, `tick`. |
| `shell/tests/*.rs` | The test module, split by the same areas, with one shared `shell/tests/mod.rs` for the test helpers (`FakeWeb` set-up and the like). |

The e2e-only logs on `Shell` (`shown_log`, `hide_log`, `popup_log`, `scripts`) stay where they are in this plan.
Moving them behind one `E2eLogs` field is a separate, optional step (section 5).

### 3.2 `main.rs`: the e2e driver, the wiring and the startup out (finding 9)

| New file | What moves there |
|---|---|
| `e2e_ctl.rs` (child of `main.rs`) | An `impl Ctl` block with `run_cmd`, `write_state` and `download_id`, and the free functions `snapshot`, `key_event`, `key_event_in`, `click_at`, `layout_json`, `edges_facts`. `e2e.rs` (the hook's files and the `Cmd` parse) stays as it is. |
| `wiring.rs` | `place_window` and every `wire_*` function (today lines 2777 to 3380). |
| `startup.rs` | `start`, `set_window_mode`, `watch_session_end`, `serve_hand_off`, `start_timers`, `start_extensions`, `adblock_config`, `start_adblock`, `make_folder_on_worker`, `ext_plan`, the `Live` struct. |
| `main.rs` | `main`, `run`, `init_log`, `hand_off`, the window attribute helpers, the `Ctl` struct and its controller methods (`on_event`, `apply`, `sync`, the `show_*` methods, the slide, the cover, the omni and tip methods, `persist`, `observe_window`, `handed_off`, `shut_down`), `with_ctl` and the `CTL` and `LIVE` thread locals. |

`main.rs` then holds about 2000 lines, of which the controller is most.

### 3.3 `fb-web`'s `url.rs` split (finding 43)

| New file in `crates/fb-web/src` | What moves there |
|---|---|
| `airspace.rs` | `WebShow`, `web_show`, `Phase`, `Act`, `step`, `captured`, `painted`, `COVER_TIMEOUT_MS`, `CAPTURE_TIMEOUT_MS`. |
| `geom.rs` | `PhysRect` and `phys_rect`. |
| `popups.rs` | `POPUPS_PER_TAB`, `POPUPS_IN_ALL`, `PopupRefusal`, `PopupPlan`, `popup_plan`, and `own_blob` (it decides a pop-up's route). |
| `words.rs` | The engine's status words: `Failure`, `failure_of_kind`, `web_error_name`, `permission_word`, `process_word`, `process_reason_word`, `load_failure_logged`. |
| `esc.rs` | `EscTwice` and `ESC_WINDOW_MS`. |
| `url.rs` | The address rules: `normalize_url`, `address_or_search`, the schemes, app links and their dedupe, `url_matches`, `host_label`, `site_of`, `failed_load_notice`, `navigation_allowed`. |

For one PR, `url.rs` re-exports the moved items (`pub use crate::airspace::*;` and so on), so no caller changes
in the move PR. The next PR changes the callers (`fb_web::url::PhysRect` becomes `fb_web::geom::PhysRect`, and
so on) and drops the re-exports. `lib.rs`'s module doc and `plan.md`'s PR 1 line (it names a `popups.rs` that does
not exist yet) are corrected in the same PR.

## 4. Implementation plan

Each PR is stacked on the one before, as the v1 stack was. Effort: S is under an hour of work, M a few hours. The M steps include a visibility commit that marks most moved
cross-area methods `pub(super)` (rule 2); count an extra hour each for it.

| # | Branch | Scope | Effort |
|---|---|---|---|
| A1 | `refactor/split-url` | `url.rs` split into five files with re-exports (3.3). Tests move with their items. | S |
| A2 | `refactor/split-url-callers` | Callers use the new paths; the re-exports go. | S |
| B1 | `refactor/shell-folder` | `shell.rs` becomes `shell/mod.rs`; the test module moves to `shell/tests/mod.rs` unchanged. This halves the file. | S |
| B2 | `refactor/shell-air-sleep` | `shell/air.rs`, `shell/sleep.rs`, `shell/shield.rs`, with their tests. | M |
| B3 | `refactor/shell-ext-popup` | `shell/ext.rs`, `shell/popup.rs`, `shell/keys.rs`, with their tests. | M |
| B4 | `refactor/shell-rest` | `shell/nav.rs`, `shell/records.rs`, `shell/omni.rs`, `shell/events.rs`, with their tests. | M |
| C1 | `refactor/main-e2e-ctl` | `e2e_ctl.rs` (3.2). | S |
| C2 | `refactor/main-wiring-startup` | `wiring.rs` and `startup.rs` (3.2). | S |

Steps inside each move PR:

1. Branch from the PR before. Record `cargo nextest list --workspace` (the test names) to a scratch file.
2. Move the items with an editor cut and paste, in one commit with the message `refactor(<area>): move <items> to <file> (no change)`.
3. Fix the imports and the few visibilities a sibling needs, in a second commit.
4. `cargo fmt`, the gates of build rule 11, the e2e suite against the release exe. The test name list must be the
   same as in step 1 (only module paths in the names may change).
5. The PR body lists each moved item with its old and new place, and says "no behaviour change".

## 5. Optional steps, each for a separate yes

- **`Ctl`'s fields in groups (finding 10).** About 50 fields become a few sub-structs with their own methods:
  the list models (`rows`, `download_model`, `ext_model`, `ext_button_model`, `history_model`, `bookmark_model`),
  the slide (`slide`, `slide_t0`, `slide_timer`, `slide_held`, `slide_steps`), the cover (`cover`, `cover_timer`,
  `cover_log`), the saves (`store`, `saved`, `window_store`, `normal`, `window_saved`) and the tip (`tip_want`,
  `tip_timer`). This changes code, not only places, so it needs its own tests and review. Effort M to L.
- **The e2e-only logs behind one field.** `Shell`'s `shown_log`, `hide_log`, `popup_log` and `scripts` become one
  `E2eLogs` value that is filled only under `--e2e`. Effort S.

## 6. Risks

- **Conflicts.** A move PR conflicts with any open PR that edits the same file. Mitigation: do the moves only when
  nothing else touching these files is open, and merge each one soon.
- **History.** Plain `git blame` loses the lines' history across a move. `git blame -C -C` and
  `git log -L` still find it, because the move commits change nothing else.
- **Hidden coupling.** Some `impl Shell` methods call each other across the areas above. A private method in
  `shell/air.rs` is seen only in `shell::air` and its children, so a method that `shell/mod.rs`, a sibling area or
  the split tests call needs `pub(super)` (E0624 names each one); a call from outside `shell` needs `pub(crate)`.
  Only a call from a child to its parent's private items needs no change. This makes each step's visibility commit
  larger, which the efforts count.

## 7. Decisions for Max

1. Approve the plan as written, or change the order (for example `main.rs` first).
2. Whether to do the optional steps of section 5, and when.
3. When to start: after the stack up to PR 22 has merged (proposed), or earlier.
