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
| Mockups | HTML, with the `impeccable` skill, 3 looks, opened in Zen |

Open:

- Whether a browser may use a Claude subscription this way (the terms), and how Rust drives each tool without Node.
- What "send to the agent" on a localhost page does, now that chats have no project folder.
- How the 30 days treat the files that each tool saves by itself, outside our folder.
