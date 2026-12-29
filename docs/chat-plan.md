# Chat instead of the terminal (approved 2026-12-27; steps 1 to 5 are built)

Decisions from the interview with Max, 2026-12-27. Background: [t3code-notes.md](t3code-notes.md). The Flare session
researches the protocols, the terms and a shared crate; its results are needed before the spec.

| Question | Decision |
|---|---|
| Place | A panel beside the page, where the terminal dock is. It opens and closes. |
| Terminal | Both exist while the chat is built. It goes in its own PR once Max is happy with the chat. |
| Drawing | A web page inside the app, as the new tab page; Rust does the work behind it. Its memory is to be measured. |
| Tools in the first version | Claude Code, Codex and Antigravity |
| Quick message bar | Stays, with the element picker, the reply cards and their faces. It sends to the chat; a card opens the chat. The cards matter because the panel is often closed. |
| Several chats | A list in the sidebar, where the agent rows are, with a sign for working, done and asks you |
| Permissions | Each tool's own settings, no menu. Questions show in the chat. |
| Folder | One fixed folder in the browser's own data; the person does not choose. The chat is for the web and quick questions, not for coding in projects. |
| Old chats | In the list until closed, or until 30 days without use; then the files go. Only chats of this browser. |
| Localhost button | It sends the page's errors to the chat. |
| Browser tools | Same as today, for all three tools where they allow it. Private windows stay off limits. |
| Extras | Pictures and files; slash commands and skills; another tool in the middle of a chat (a shortened copy goes along) |
| Basics | Streaming answers, stop, permission questions, the model list, old chats |
| Cut | The change view (no projects, so it would be nearly empty) |
| Look | **Since 2026-12-29 like T3 Code** (Max picked it from a page with three looks: "A: T3 Code"): the panel is a flat card like the page's own, answers have no bubble and the full width, the person's words sit in a quiet grey bubble, the chat's name is on top, the model picker is in the message field, and the steps of an answer that is done are one line that opens. The app's own theme and accent stay. Before that: "3 Float" ([mockup](mockups/2026-12-27-chat-panel.html), its shop pictures are left out here): a rounded card that floats beside the page, light bubbles for the person, dark ones for the answers, the accent on the send button only, the model chip in the middle of the top, the text field floating at the foot. Shown on OLED with the person's own accent; it must follow every theme. |

## What the research found (Flare session, 2026-12-27)

Claude Code 2.1.358 and codex-cli 0.180.0 were measured there, from Python over plain pipes. Antigravity (`agy`) was read
in its docs only. Not repeated in this repo.

- **Driving the tools without Node works.** Claude: `claude -p --input-format stream-json --output-format stream-json
  --verbose --include-partial-messages --permission-prompt-tool stdio` (the value `stdio` is not documented; without the
  flag, a permission question is denied silently). `can_use_tool` asks, `set_model` changes the model and leaves the saved
  default alone, `interrupt` stops a turn. Codex: `codex app-server`. agy: `agy acp`.
- **One process per session.** Two on one Claude session lost a message with no warning. One result per message is not
  guaranteed (an empty turn can come first after a resume).
- **Sessions.** Claude: `claude purge <folder>` deletes one folder's data, which fits our fixed folder. Codex:
  `thread/delete`. agy: see step 6.
- **MCP for one run.** Works for Claude (`--mcp-config` with `--strict-mcp-config`) and Codex (`thread/start` with
  `config.mcp_servers`): each called a small test tool, and Codex's own config file did not change (tested here
  2026-12-27, claude 2.1.358, codex-cli 0.180.0). agy: see step 6.
- **Shape.** One chat model with three thin drivers, in a crate that Flare can share. A small protocol test at each update
  of a tool; unknown message types are let through.
- **Drawing.** 1000 messages in headless Edge: 296 MB for the whole browser, against 227 MB for a blank page.
- **Terms.** Personal use of the person's own unmodified Claude Code looks accepted. A public download that has this chat
  in it is not settled by any text found: ask Anthropic in writing first. Never read or store a tool's tokens.

## Spec

**Parts**

- `crates/fb-agents` (new, no window, no engine): one chat model (messages, steps, questions, state) and one driver per
  tool behind a trait: Claude (stream-json), Codex (`app-server`), agy (ACP). A fake driver for the tests. No Flare
  Browser names in it, so Flare can take it over.
- The chat page: HTML, CSS and JS embedded in the exe, given to the view as one text (no address and no files), with a
  closed message list. Its view has an engine profile of its own, so no extension and no cookie reaches it. It holds no
  logic about the tools.
- The app side (`chat_glue.rs`, `shell/chat.rs`): the panel's view beside the page, the list, the cards.

**Running a tool**

- The person's own installed program, unmodified, started hidden in a job so that it ends with the browser. Its own
  sign-in; the app never reads or keeps a token.
- One process per chat, started at the first message, ended after 10 minutes without use and resumed by its session id.
  At a full quit every process ends.
- Each chat has its folder, `<profile>\chats\<id>\`, where the tool works. Our copy of the chat is outside it, where the
  tool does not write: `<profile>\chat-log\<id>.jsonl`. Not in `browser.db`: an older build would refuse a newer one.
- The browser's tools come from the helper's MCP server, given for that run only. The person's config files stay as they are.
- The tool's own permission settings decide. A question shows in the chat and as a card, and waits for an answer; with
  no answer nothing is allowed.

**Models and tools**

- The model list is the one from PR 210. Another model of the same tool: from the next message, same session. For Claude
  it is no longer saved as the default outside the browser.
- Another tool: a new session. Its first message carries a shortened copy of the chat (the newest messages first, a cap of
  16,000 tokens as T3 Code), and the chat shows a line where the tool changed.

**Old chats**

- A chat goes when the person closes it in the list, or 30 days after its last message. Our folder goes, and the tool's own
  copy with it (`claude purge <folder>`, Codex `thread/delete`). For agy no way is known: the list says so in its
  settings text until one is.
- Chats are not in the browser's backups.

**Safety**

- An answer is shown as text with a fixed set of formatting. No HTML from it runs, and the page has no network.
- A link opens as a tab, http and https only. A picture in an answer is never loaded: a hostile page could otherwise make
  the agent send data out in a picture's address. A card's picture comes from a page that is open (step 7).
- A private window has no chat, and its tabs are not visible to one.

**Speed targets** (measured before each merge): the panel opens within 150 ms once it has been opened before; no cost at
all before the first use; the panel's memory is written in `docs/ram.md`.

## Build order

Each step is a PR with its own yes. The terminal keeps working until the last one, and the chat sits behind a switch in
Settings until step 4.

1. **The Claude driver.** `fb-agents` with the chat model, the fake driver and Claude. Nothing to see yet.
2. **The panel.** The "3 Float" look in every theme, with real Claude: streaming, stop, questions, the model list, new
   chat. The first one to try.
3. **Several chats.** Saving, the sidebar list with its signs, closing, the 30 days.
4. **The quick bar and cards.** Ctrl+Space, the element picker, the cards and the localhost button go to the chat. The
   chat becomes the normal way.
5. **Codex, and switching tool** with the shortened copy.
6. **Antigravity.** Starts with a test of its protocol on the main PC; Max hears of anything that it cannot do.
7. **Pictures, files, slash commands and skills**, and the cards with pictures from the mockup.
8. **The terminal goes**, with its settings, its docs and the crates only it used, after Max says the chat is good.

## Step 2 as built (2026-12-27)

- `crates/fb/chat/*` is the page, `chat_page.rs` its text and message list, `chat_glue.rs` the runs and the panel,
  `shell/chat.rs` the view, `fb-web/src/panel.rs` its walls. The switch is Settings > "Chat beside the page".
- A tool that does not write for 10 minutes ends; the next message resumes the session.
- A yes within 500 ms of its question is refused: a key meant for the text field must not allow anything.
- The glow round the page goes with the end of the turn. The terminal's Stop hook does that there; the chat has no such hook.
- Seen in a real chat on a real screen, and by no test before it: the strip that sets the width lay in the middle of the
  chat (Slint centres a child that has no `x`), and the chat went black under the suggestions (`repaint_page_area`).
- Reviewed 2026-12-27. A question shows its whole command and starts at its top, so its buttons come after all of it; when one
  question goes, the others hold their buttons again (a double click must not answer the next). `node tools/chat/page.mjs
  <folder>` checks this and the scrolling in headless Edge.
- A view that dies comes again after 0.5, 2 and 8 s; then the chat closes, and its button tries again.

## Step 3 as built (2026-12-27)

- Max's picks: the sidebar has the newest three chats and any with news (works, needs the person, ended unseen), with
  "All chats" under them, which opens the list in the panel; a delete takes two clicks, 0.4 to 4 s apart.
- `chat_list.rs` is one chat (`One`), the rows, the delete and the 30 days; `chat_store.rs` the files. Each chat has its
  own process, so several work at once. The rows are in the order of the person's own messages: an end moves none.
- Every word of the page names the chat it was said in; the app acts on that id, never on "the one shown".
- `claude purge <folder>` takes the folder AND every folder below it (tried 2026-12-27, 2.1.358): `chat_store::folder` is the
  only maker of that path, and it takes nothing but one of our ids.
- A delete first leaves `<id>.gone`; the mark goes last, so a quit in between only puts the rest off to the next start.
- From the review (2026-12-27): a chat's file that cannot be read (another program holds it) is never written over: the
  chat says so, the read is tried again, and what was said meanwhile is saved after it. A write that fails is tried again.
  A clock that is set (more than an hour off from the time that went by) makes no chat old and puts the 30 days off by a
  day. A deleted chat's process is killed at once, before the slow rest is queued.
- A session that the tool no longer has: the chat says so, and the next message starts a new session in the same chat.
- The helper cannot tell the chats apart, so the glow round the page goes when no chat works any more.
- Seen with real Claude: two at once, a restart and "what did I ask you before", a delete with the tool's copy.
  Three quiet processes of Claude Code took 177 MiB.

## Step 4 as built (2026-12-27)

Max's picks: a message goes on in the last chat and starts a new one after a pause; a card that asks for a yes only opens
the chat; Codex and the others keep the terminal until their own step.

- **Where a message goes** (`chat_quick.rs`, `Ctl::quick_to_chat`): the chat in the panel, else the one the person wrote in
  last, when something happened there in the past hour, else a new one. The panel stays as it is, and what is typed in it
  stays. Only with Claude picked in the bar, and never from a private window. The bar's model counts from that message on.
- **The localhost button** goes to the chat too, whatever is picked in the bar. The chat shows the errors without the marks
  that are for the tool.
- **A picked element or selected text**: the tool gets all of it, the bubble shows the person's words and "With it: <name>".
- **A chat that waits for an answer** takes no quick message: the bar keeps the text and a card says so.
- **Cards** come when the chat is not on the screen: the answer (the short of it, or the card Claude makes itself with
  `show_card`, which its prompt note asks for), a failure, a question, a request for a yes. Not when the person stopped it.
  A question with one choice is answered on the card. A request for a yes shows what Claude wants as plain text and has one
  button, "Open chat". Cards go when the chat is on the screen, when the question is answered, and with a deleted chat.
- **How it fits the terminal's parts**: each chat has a number for the run (`chat_quick::Key`), in a range no terminal tab
  has. It is the chat's `FB_TERM_ID`, and the card queue and the send dot take it where they take a tab's.
- **Order matters**: a quick message can wait behind a running turn. `One::apply_told` gives the news one by one (`News`), so
  the end of the first turn does not take the second message's dot or card.
- **On by default.** The switch in Settings stays until the terminal goes (step 8). Under `--e2e` it is off until a test
  turns it on, so the terminal's own tests still run. Before a public release with it, the open point about the terms
  must be settled.

- Seen with real Claude: it repeats itself unless its prompt says the card comes first and the answer after it; and it takes
  a second message into the turn that runs.

## Step 5 as built (2026-12-27)

- **The list has the models of every tool on the PC**, each with its tool's icon. The pick is the start of the next new chat too.
- **Codex** is `codex app-server`, one process per chat (`fb-agents/src/codex.rs`, recorded from codex-cli 0.180.0). The person's
  own Codex settings decide what it may do. `chat_tools.rs` finds the program behind npm's script, so that none stands between.
- **From T3 Code** (`CodexAdapter.ts`, `ContextHandoffService.ts`): a message during a turn is a `turn/steer`, and counts as
  taken when its `userMessage` item comes; a change of tool gives the new one a copy of the newest messages (16,000 tokens).
  **Not as T3 Code**: one process per chat, no permission modes of our own, and a way back starts a new session with a copy.
- **A switch**: the old process ends and its session is done with. The chat shows "Codex goes on from here". The copy is one
  JSON line per message with `<` written as `\u003c`, so nothing said in it can end the copy.
- **The page in front**: Codex has no hook for it, so each message carries a note (`<browser_note>`) that the chat does not show.
- **A question shows every field that Codex sends** and we do not know: a yes covers it too.
- **Deleting** a chat deletes at each tool it ran with (`Head::ran`; Codex: `thread/list` for the folder, then `thread/delete`).
- The quick bar opens with the tool and model of the chat its text goes to, unless the person picked in the bar since. Another tool picked there goes on in that
  chat, but in a new one while the chat works. The bar, the cards and the localhost button take Codex as they take Claude.
- `Run::start` takes a `Talk` (one per tool): Flare's session is to know that the crate changed there.

- **The copy goes again** with the next message when the tool said nothing to the one that carried it (refused, or blocked by a
  hook of the person's): taken is not read.
- **Tried with the real Codex** (2026-12-28, 0.180.0): it knew what was said to Claude before the switch, asked before it
  clicked on the page, and read the page that opened.

## Step 6 as built (2026-12-28)

- `fb-agents/src/agy.rs` speaks ACP with `agy acp` (1.6.4). Recorded on the main PC first; nothing that the chat needs is missing.
- **It asks only when its own setting says so.** With `toolPermission: "always-proceed"` in its `settings.json` it runs commands and
  the browser's tools without a question. The chat has no setting over that (Max's rule: each tool's own settings).
  It offers a yes for once only, so its question has no "for this chat" button.
- **Its questions** are forms (`elicitation/create`): asked for in `initialize`, else they come as a list in the text.
- **A message into a turn** is one more `session/prompt`: the one before is answered at once and the turn goes on. It is sent only
  once the message before it is at work (T3 Code found that the order is not sure before that).
- **The model** goes before the message (`session/set_model`); a model it does not know answers the message with the error.
- **The browser's tools** come with `session/new` and are "eager" (`_meta.antigravity`), else it reads a file about each one first.
  Which tools need no question is decided by the server's own name and tool, never by the text of the title.
- **The helper's token** goes to the MCP server only, not to the process. But agy writes the server's variables into the session's
  own file (`conversations\<id>.db`), so its shell could read it there. It is a new one at each start of the app, and
  Claude's shell has it too.
- **Deleting:** `session/list` finds the folder's sessions, `agy conversations clean --yes <ids>` deletes them. That leaves
  `~/.gemini/antigravity-cli/brain/<id>` with all that was said, so the app deletes that folder first.
- **Checks by hand:** `fb-agents`' example `real` with `agy.exe`, then the test `antigravity_forgets_a_real_chat`. Done 2026-12-28:
  files, a question, another model, a stop, two messages in one turn, going on in a new process, and no trace after the delete.
  An SSH session cannot read its sign-in: run it in the desktop session. The first answer took 17 s, later ones 2 to 9 s.

## Step 7 as built (2026-12-28)

- **"/" menu** (`chat_offers.rs`): the tool's own list, read once a run by a short talk of its own at the first "/" (Claude:
  `initialize`, about 2 s; Codex: `skills/list`, 0.4 s). Commands that need a terminal are left out (`HIDDEN`). A command goes
  alone, with no note and no copy of the chat before it; Codex gets `$name`. `/clear` is a new chat. Antigravity has no list yet.
- **Pictures and files** (`chat_files.rs`): paste, drop or the paperclip. At most 20 files, 25 MB each, 50 MB a message. The page
  hands them over in pieces (a message of its is at most 1 MB). A PNG, JPEG, GIF or WebP (by its bytes) up to 10 MB goes to the tool
  as a picture, all else as a path. Claude needs pictures before the words, or a command in them does not run (measured).
- **Where they are:** the copies are in the chat's folder (`files\<n>-<name>`), where the tool can read them. It can also turn that
  folder into a link, so the app opens it without following one and holds it while it writes or deletes (`Held`). What the
  app reads again (small pictures, the cards' pictures) is in `chat-log\<id>.d`, where the tool does not work.
- **Cards** (`chat_cards.rs`, `shell/pics.rs`, `md.js`): a line `![name](address of its page) price`. The answer names a page, never
  a picture. The app looks on up to six open pages, never a private one, for a link to that address and takes the picture beside it from
  what the engine already loaded (`Page.getResourceContent`). **No request is made**, so an answer cannot send anything out. No
  open page has it: the card has an empty square. The card always shows the site it leads to.
- **Easier to read** (Max, 2026-12-28): questions stay in the chat with their answers (`Item::Asked`), and what the tool says
  next is a bubble of its own. Steps that tell the person nothing (a look at the page, a wait, the question itself) get no
  line (`claude::quiet`). "Working" stands at the foot, with its time, for as long as the tool works: it went away with the
  first word before.
- **Pictures over 20 MB together** go as files: a request to the model takes 32 MB.
- **Next:** dictation with Flare's own engine (`flare-dictation`, the models in `%LOCALAPPDATA%\FlareDictation`), and reading
  an answer aloud with Kokoro through Sonara, else the voices in Windows (Max's picks, 2026-12-28).
- Not tried with the real tool: pictures and "/" in Antigravity.
- e2e `chat-attach`; the page's own checks: `node tools/chat/page.mjs <folder>`.

## After step 5: an agent works in its own tab (Max, 2026-12-27; built 2026-12-28)

Max: "I need to be able to switch tabs, but the agent needs to be able to continue working in the tab that it was
originally working on." And: a tab that the agent opens stays behind. The person's view never moves by itself.

- **Who:** a session is its `FB_TERM_ID` (a chat or a terminal tab), else the process of its MCP server
  (`agent_work.rs` `Who`). Each tool request names it (`helper::with_sender`), as T3 Code's preview broker keeps one
  current tab per session.
- **Its tab:** the one in front when the person's message begins a turn. A message during a turn moves nothing, nor does
  Claude Code's own `<task-notification>` prompt. `open_tab` (behind), `switch_tab` and a link its own click opens in a new
  tab move the agent. That new tab closed by itself (a download): the agent is back on the page before. Its tab closed:
  it is told, and never goes on in the person's tab.
- **What was meant for the old page goes nowhere:** after a click moved the agent, its next input is refused once and says
  why. Refs (`e12`) belong to one agent's own snapshot, also with two agents in one tab.
- **Tab numbers** mean the tabs of the last list that session got, whatever room or window is in front since.
- **A page behind goes on** (`WebBackend::set_working`): measured, a hidden WebView2 page draws no frame, takes 5 s for a
  first mouse event and fails the wheel and pictures after 15 s; focus emulation does not help. So the view is shown
  20,000 px to the right of the window, and takes no key of the person's (e2e `agent-tab-keys`). Not longer than
  the turn, or 2 minutes after its last step; such a tab does not sleep.
- **Private windows stay out:** the window of the agent's own tab counts, not the one in front.
- **What the person sees:** the agent's icon on the row of its tab; the glow and the pointer only while that tab is in
  front. On a page that they both use, a link the person clicks within 2 s
  of the agent's click opens behind; a window that comes later (8 s) does so only while the person touched nothing since.
- e2e `agent-tabs`, `agent-tab-keys`, `hidden-page-probe` (by name), `rooms-helper`, `private-helper`.

## What Flare needs from `fb-agents` (its session, 2026-12-27; not built)

- Extra arguments at a start.
- `Closed` only once the process is really gone.
- An "other" event for message types that it does not know, with `--include-hook-events`.
- A step's input, next to its title.
- The numbers for tokens and context.

Changed since `63088c6` (step 7), for a copy of it: `Talk::say` and `Run::say` take `pictures: &[Picture]`; `Item::Mine` has
`files` (`chat::Attached`); new `run::claude_commands` and `run::codex_skills` (`Event::Commands`); Claude's answer to a command comes
before its replay, so `Took` is now sent first.

## Voice (built 2026-12-28)

Max: "There needs to be dictation, and there needs to be playback". Picks: Flare's engine, and "Kokoro, the Sonara voice".

- **Read aloud:** a button under each answer. Sonara over its TCP protocol (`runtime.json`), with `interrupt`; its key is sent only
  when the other end of the connection is the process that the file names (`fb_win::port_owner`). No Sonara: the page's
  `speechSynthesis`, with a voice of this PC only (`localService`). Code is not read. T3 Code has neither on the desktop.
- **Dictation:** click, speak, click again (or Enter); Escape drops it. The words go to the caret of the chat they were
  said in, or behind its draft when another chat is in front; they are never sent by themselves.
- **Engine:** whisper.cpp's `parakeet-cli.exe`, one process a piece, sound through a pipe (never on the disk). Measured
  on the EVO-X2, 8 threads: 11 s of speech in 1.6 s, 70 s in 7 s, 212 s in 33 s. So a piece is cut in a pause after about
  20 s and written down while the person goes on: only the last piece is waited for.
- **Not taken from Flare:** Whisper, the GPU pack, live words, the resident host, the hot key, the choice of a microphone (it
  is Windows' default one).
- **Model:** Parakeet v3, 669 MB, in `%LOCALAPPDATA%\FlareBrowser\speech\models`, checked by SHA-256. It knows 25 languages of Europe. **Norwegian is not one of them.**

- **Shared with Flare** (Max, 2026-12-28: "have them share like voices or dictation"): each app looks in the other's folder,
  checks the file's SHA-256 and makes a second name for it (a hard link): one download, one copy on the disk, and either app
  can be removed. This side is built. Flare's side is one more folder for its `reuse_models_from`, which wants
  `<root>\models\<id>.bin`: the root is `%LOCALAPPDATA%\FlareBrowser\speech`. Voices are shared already: both speak through Sonara.

## Open

- Flare does not look in this app's folder yet (its own repo).
- The terms for a public release (above): Max asks Anthropic, or the chat stays out of public builds.
- agy: questions, tools for one run, deleting a session (step 6).
