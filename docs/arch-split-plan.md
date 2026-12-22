# Split plan: shell.rs, main.rs, the Ctl controller and fb-web's url.rs

Date: 2026-12-07, updated 2026-12-18. Status: **steps C1, C2 and B1 to B4 are done (2026-12-18, Max's yes; section 8).
A1, A2 and D1 are still proposals.** Sections 1 to 3 describe the code as it was before the moves.
Sources: the audit of 2026-12-06 (`research/audit/2026-12-06-Flare-Browser.md`), findings 8, 9 and 43 (issue #24),
and the audit of 2026-12-07 (`research/audit/2026-12-07-Flare-Browser.md`), findings 2, 3, 10 and 33 (issue #44).
Related: finding 10 of 2026-12-06 (issue #23), the size of `start()` and of the `Ctl` struct.

PR 22 did only the safe extractions inside the big functions (`start()`, `WebHost::configure`, `on_page_event`).
PR 33 did the safe extractions of the 2026-12-07 smell findings and moved the browsing helper's state out of the
terminal's UI struct (finding 33). Neither moved code between files. This document is the written spec and the
implementation plan for the moves.

## 1. Why

Three files hold most of the app's logic, and most changes touch them. The line counts are real lines, measured on
`refactor/audit2-smell` (PR 33) on 2026-12-08. The 2026-12-07 counts of this plan were non-blank lines and are
replaced.

| File | Lines (2026-12-08) | What it mixes |
|---|---|---|
| `crates/fb/src/shell.rs` | 9927 | One `Shell` struct (lines 695 to 813) and one `impl Shell` block (lines 815 to 4696) for tabs, the airspace and still cover, the centered bar, tab sleep, extensions and the store bridge, the toolbar popup, keys, history, bookmarks, downloads, find and the page events. Its tests are lines 4772 to the end, about 5150 lines. |
| `crates/fb/src/main.rs` | 4584 | The Slint controller `Ctl` (its struct at 488, `impl Ctl` from 647: sync and the `show_*` methods), the e2e command driver and state writer (`write_state` at 1968, `run_cmd` at 2385, `download_id` at 2854: about 960 lines inside the production controller), the callback wiring (`place_window` and the `wire_*` functions, 3349 to about 4000) and the startup (`start_extensions` at 4001 to `start_timers` at 4439). |
| `crates/fb-web/src/url.rs` | 1489 | Address rules, and also the overlay state machine (`WebShow` at 415, `Phase` at 429), `PhysRect` (560), the engine's status words (`Failure` at 506), `EscTwice` (530) and the pop-up policy (`PopupPlan` at 736). `lib.rs` says so in its own doc. |

`Ctl` is also extended by `impl Ctl` blocks in three more files: `term_glue.rs` (1478 lines, two blocks),
`helper_host.rs` (1582 lines) and `toolbar_glue.rs` (200 lines). Any of their methods can write any of `Ctl`'s 56
fields (finding 10).

A reader (or Claude) looks for the overlay phases or `PhysRect` in the wrong place. Each new feature grows the same
two files in `fb`, so reviews and merges are harder than they need to be. The 2026-12-07 audit found the same:
"each feature edits the same file" (finding 3) and "the e2e driver alone is about 700 lines inside the production
controller" (finding 2; it is about 960 now).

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
6. **When:** after the PR stack up to PR 33 is merged, on a branch from `main`, with nothing else open that
   touches these files (a move PR conflicts with everything that edits the same file).
7. **Line ranges are taken again at the start of each step.** The ranges in this plan go stale with every PR that
   touches the files (the 2026-12-07 audit found the first ranges already stale, finding 3).

## 3. Spec

### 3.1 `shell.rs` becomes a folder (2026-12-06 finding 8, 2026-12-07 finding 3)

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
| `shell/records.rs` | History, bookmarks, downloads and find: `take_store_ops` to `find_bar`, `FindBar`. |
| `shell/omni.rs` | The centered bar: `address_typed`, `omni` to `pick_suggestion`, `Omni`. |
| `shell/events.rs` | `on_event`, `keep_blocked_count`, `back_to_committed`, `on_page_event`, `place`, `parent_moved`, `focus_page`, `close_all`, `tick`. |
| `shell/tests/*.rs` | The test module, split by the same areas, with one shared `shell/tests/mod.rs` for the test helpers (`FakeWeb` set-up and the like). |

Items added since 2026-12-07 (the toolbar pins of PR 30, the settings sections of PR 28, the audit fixes of PR 31)
go with the area they serve; the step that moves an area lists them in its PR body.

The e2e-only logs on `Shell` (`shown_log`, `hide_log`, `popup_log`, and the e2e part of `scripts`) stay where they
are in this plan. Moving them behind one `E2eLogs` field is a separate, optional step (section 5).

### 3.2 `main.rs`: the e2e driver, the wiring and the startup out (2026-12-06 finding 9, 2026-12-07 finding 2)

| New file | What moves there |
|---|---|
| `e2e_ctl.rs` (child of `main.rs`) | An `impl Ctl` block with `run_cmd`, `write_state` and `download_id`, and the free functions only they use: `snapshot`, `window_snapshot`, `write_shot`, `key_event`, `key_event_in`, `chord_in`, `pointer_in`, `hover_at`, `click_at`, `click_at_with`, `layout_json`, `edges_facts`. `e2e.rs` (the hook's files and the `Cmd` parse) stays as it is. |
| `wiring.rs` | `place_window`, `Reapply`, every `wire_*` function and `row_id` (only `wire_find_downloads` uses it). |
| `startup.rs` | `start`, `set_window_mode`, `watch_session_end`, `serve_hand_off`, `start_timers`, `start_extensions`, `adblock_config`, `start_adblock`, `make_folder_on_worker`, `ext_plan`, `ctrl_held`, the `Live` struct, `run`, `wait_for_engine`, `pump_messages`. |
| `main.rs` | `main`, `init_log`, `hand_off`, the window attribute helpers, the `Ctl` struct and its controller methods (`on_event`, `apply`, `sync`, the `show_*` methods, the slide, the cover, the omni and tip methods, `persist`, `observe_window`, `handed_off`, `shut_down`), `with_ctl`, `row_index` and the `CTL` and `LIVE` thread locals. |

`main.rs` then holds about 2400 lines, of which the controller is most. The 2026-12-07 audit asks for the e2e driver
first (finding 2: "the smallest step with most of the payoff"), so it is step C1 below, ahead of the shell split.

### 3.3 `fb-web`'s `url.rs` split (2026-12-06 finding 43)

| New file in `crates/fb-web/src` | What moves there |
|---|---|
| `airspace.rs` | `WebShow`, `Phase`, `Act`, `step`, `captured`, `painted`, `COVER_TIMEOUT_MS`, `CAPTURE_TIMEOUT_MS`. |
| `geom.rs` | `PhysRect`. |
| `popups.rs` | `POPUPS_PER_TAB`, `POPUPS_IN_ALL`, `PopupRefusal`, `PopupPlan`, `popup_plan`, and `own_blob` (it decides a pop-up's route). |
| `words.rs` | The engine's status words: `Failure`, `failure_of_kind`, `web_error_name`, `permission_word`, `process_word`, `process_reason_word`, `load_failure_logged`. |
| `esc.rs` | `EscTwice` and `ESC_WINDOW_MS`. |
| `url.rs` | The address rules: `normalize_url`, `address_or_search`, the schemes, app links and their dedupe, `host_label`, `site_of`, `navigation_allowed`. |

For one PR, `url.rs` re-exports the moved items (`pub use crate::airspace::*;` and so on), so no caller changes
in the move PR. The next PR changes the callers (`fb_web::url::PhysRect` becomes `fb_web::geom::PhysRect`, and
so on) and drops the re-exports. `lib.rs`'s module doc and `plan.md`'s PR 1 line (it names a `popups.rs` that does
not exist yet) are corrected in the same PR.

### 3.4 The `Ctl` controller: an owner per concern (2026-12-07 finding 10)

Today `Ctl` has 56 fields in one flat struct, and four files add `impl Ctl` blocks. There is no owner per concern:
the slide, the cover, the tooltip, the glow, the list models, the saves and the e2e-only facts all sit side by side,
and any method can write any of them. The target is a few sub-structs, each with the methods that own its state.
This changes code, not only places, so each group is its own PR with its own tests, after the moves of section 3.2.

| Group (new type, field name) | Fields today | Its methods |
|---|---|---|
| `E2eFacts`, `e2e_facts` | `cmd_done`, `launched`, `snapshot`, `cover_log`, `slide_held`, `slide_steps`, `glow_frames` | Written by the e2e driver and by the controller's hooks for it (the cover's log, the slide's step count, the glow's frame count). Filled only under `--e2e`. |
| `Saves`, `saves` | `store`, `saved`, `window_store`, `normal`, `window_saved`, `ending` | `persist`, `observe_window`, the window state's save. |
| `Lists`, `lists` | `rows`, `download_model`, `ext_model`, `ext_button_model`, `history_model`, `bookmark_model`, `shown`, `downloads_shown`, `ext_shown` | The `show_*` methods' model updates (`set_rows`). |
| `Slide`, `slide` | `slide`, `slide_t0`, `slide_timer` | `step_slide` and the slide's start and stop. |
| `Cover`, `cover` | `cover`, `cover_timer`, `still` | The still cover's show, tick and close. |
| `Tip`, `tip` | `tip_want`, `tip_timer`, `tip_window` | The tooltip's ask, show and close. |
| `Glow`, `glow` | `glow_win`, `glow_timer`, `glow_failed`, next to `helper` (already moved, section 3.5) | The glow's frame tick and its windows. |

Order: `E2eFacts` first (the audit's smallest step: it touches only the e2e driver and a few hooks), then the others
only when a feature touches them anyway. The same is true of `Shell`'s e2e logs (section 5).

### 3.5 The browsing helper's state out of the terminal (2026-12-07 finding 33): done in PR 33

`helper_host::Host` (the pipe server, the jobs, the refs, the glow model and the settings switches) was a field of
the terminal panel's UI state (`TermUi::helper`), while its glow windows and timer were fields of `Ctl`. PR 33 moved
it to `Ctl::helper`, next to the glow fields. The terminal still starts and stops it (`term_glue.rs`: when the panel is
first made, at its first open or at the background start after launch, and at the quit, `close_terminal`) and the shells still get its environment; the e2e state still reports it under the
terminal's `"helper"` key. It was a mechanical move: 51 `self.term.helper` uses became `self.helper`, no logic
changed, and the unit suite and the e2e suite pass unchanged.

## 4. Implementation plan

Each PR is stacked on the one before, as the v1 stack was. Effort: S is under an hour of work, M a few hours, L a
day. The M steps include a visibility commit that marks most moved cross-area methods `pub(super)` (rule 2); count
an extra hour each for it.

| # | Branch | Scope | Effort |
|---|---|---|---|
| C1 | `refactor/main-e2e-ctl` | `e2e_ctl.rs` (3.2): the e2e driver out of the production controller. First, as the 2026-12-07 audit asks. | S |
| C2 | `refactor/main-wiring-startup` | `wiring.rs` and `startup.rs` (3.2). | S |
| B1 | `refactor/shell-folder` | `shell.rs` becomes `shell/mod.rs`; the test module moves to `shell/tests/mod.rs` unchanged. This halves the file. | S |
| B2 | `refactor/shell-air-sleep` | `shell/air.rs`, `shell/sleep.rs`, `shell/shield.rs`, with their tests. | M |
| B3 | `refactor/shell-ext-popup` | `shell/ext.rs`, `shell/popup.rs`, `shell/keys.rs`, with their tests. | M |
| B4 | `refactor/shell-rest` | `shell/nav.rs`, `shell/records.rs`, `shell/omni.rs`, `shell/events.rs`, with their tests. | M |
| A1 | `refactor/split-url` | `url.rs` split into five files with re-exports (3.3). Tests move with their items. | S |
| A2 | `refactor/split-url-callers` | Callers use the new paths; the re-exports go. | S |
| D1 | `refactor/ctl-e2e-facts` | Optional (section 5): `E2eFacts` (3.4), with tests that the e2e state reads the same. | M |

Steps inside each move PR (C, B, A):

1. Branch from the PR before. Record `cargo nextest list --workspace` (the test names) to a scratch file. Take the
   line ranges again (rule 7).
2. Move the items with an editor cut and paste, in one commit with the message `refactor(<area>): move <items> to <file> (no change)`.
3. Fix the imports and the few visibilities a sibling needs, in a second commit.
4. `cargo fmt`, the gates of build rule 11, the e2e suite against the release exe. The test name list must be the
   same as in step 1 (only module paths in the names may change).
5. The PR body lists each moved item with its old and new place, and says "no behaviour change".

## 5. Optional steps, each for a separate yes

- **`Ctl`'s fields in groups (finding 10 of both audits).** Section 3.4. `E2eFacts` first (step D1), the other
  groups when a feature touches them. Effort M for D1, M to L for the rest.
- **The e2e-only logs behind one field.** `Shell`'s `shown_log`, `hide_log`, `popup_log` and the e2e part of
  `scripts` become one `E2eLogs` value that is filled only under `--e2e`. Effort S.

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
- **The `Ctl` groups change code.** Unlike the moves, D1 and the later groups change how state is reached. Each
  needs its own tests and review, and none is started without Max's yes.

## 7. Decisions for Max

1. Approve the plan as written, or change the order (proposed: C1, C2, then B1 to B4, then A1 and A2).
2. Whether to do the optional steps of section 5 (D1 first), and when.
3. When to start: after the stack up to PR 33 has merged (proposed), or earlier.

## 8. What was done (2026-12-18, branch `refactor/arch-split`)

Pure moves. Section 3 was the plan; where the code had grown since, the table below is what holds.

- `main.rs`: `e2e_ctl.rs` (as 3.2, plus `click_in`), `wiring.rs` (as 3.2, plus `centre_first_window`,
  `window_chord`, every newer `wire_*`, and the `Reapply` test) and `startup.rs` (as 3.2).
- `shell/`: `mod.rs`, `air.rs`, `sleep.rs`, `shield.rs`, `ext.rs` (also the toolbar's tool menu), `popup.rs`,
  `keys.rs`, `nav.rs` (also the page tabs, Settings and setup), `records.rs`, `omni.rs`, `events.rs` (also the
  reveal request) and four areas newer than the plan: `quick.rs` (the quick message bar), `ntp.rs` (the new tab
  page), `perms.rs` (permission questions and capture), `switch.rs` (tab pictures, the Ctrl+Tab walk, the slide's
  note). Tests are in `shell/tests/<area>.rs`; the tests of `mod.rs` and the helpers two areas use are in
  `shell/tests/mod.rs`.
- `crates/fb` has no `sync_calls` test (rule 34's scan runs for other crates), so the moves change nothing there.
  The one source scan of the glue, in `tab_colour.rs`, now reads `startup.rs` too.
