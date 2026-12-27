# How T3 Code switches models (read 2026-12-27)

Why: Max plans to replace the terminal with a chat, as T3 Code has, in Flare Browser and partly in Flare. Nothing is
decided or built. Source: <https://github.com/pingdotgg/t3code> at `fa0ad82b`, MIT licence. Paths are under
`apps/server/src/orchestration-v2/`. Read in the code, not tried in the app.

- **No terminal typing.** T3 Code runs each tool in the background and talks to it by its own protocol: Claude Code
  through the Claude Agent SDK, Codex through its `app-server`, Antigravity through ACP. It draws the chat itself. The
  tools use the sign-in the person already has.
- **Another model of the same tool** (`ProviderSessionTransitionPolicy.ts`): the session stays, and the next message uses
  the new model (`switch_model_in_session`). For Claude it is the SDK's `query.setModel(id)`
  (`Adapters/ClaudeAdapter.ts`), a call to the running session, not `/model`. When a tool cannot do it, T3 Code
  restarts that tool and resumes the same session (`restart_and_resume`).
- **Another tool** (Claude to Codex): the new tool cannot read the old one's session. T3 Code keeps its own record of the
  chat and puts a shortened copy before the first message (`create_with_handoff`, `ContextHandoffService.ts`; 16,000
  tokens by default, `docs/user/portable-handoffs.md`).

What the bar does today: it types `/model x` into Claude Code, which also saves x as the default of all new sessions, and
restarts the terminal for another tool, with no copy of the conversation.
