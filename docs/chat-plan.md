# Chat instead of the terminal (plan stage, not approved to build)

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
| Browser tools | Same as today, for all three tools where they allow it. Private windows stay off limits. |
| Extras | Pictures and files; slash commands and skills; another tool in the middle of a chat (a shortened copy goes along) |
| Basics | Streaming answers, stop, permission questions, the model list, old chats |
| Cut | The change view (no projects, so it would be nearly empty) |
| Look | "3 Float" ([mockup](mockups/2026-12-27-chat-panel.html), its shop pictures are left out here): a rounded card that floats beside the page, light bubbles for the person, dark ones for the answers, the accent on the send button only, the model chip in the middle of the top, the text field floating at the foot. Shown on OLED with the person's own accent; it must follow every theme. |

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
  `thread/delete`. agy: no way found yet.
- **MCP for one run.** Claude: `--mcp-config`. Codex and agy: likely by their protocols. None tested.
- **Shape.** One chat model with three thin drivers, in a crate that Flare can share. A small protocol test at each update
  of a tool; unknown message types are let through.
- **Drawing.** 1000 messages in headless Edge: 296 MB for the whole browser, against 227 MB for a blank page.
- **Terms.** Personal use of the person's own unmodified Claude Code looks accepted. A public download that has this chat
  in it is not settled by any text found: ask Anthropic in writing first. Never read or store a tool's tokens.

Open:

- The terms for a public release (above).
- What "send to the agent" on a localhost page does, now that chats have no project folder.
- Test before the spec is final: MCP servers for one run in all three tools, permission questions in agy, deleting an agy
  session.
