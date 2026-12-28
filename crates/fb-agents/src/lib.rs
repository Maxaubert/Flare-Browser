//! A chat with an AI tool the person has installed, with no terminal between them (docs/chat-plan.md).
//!
//! - [`event`]: what a tool says ([`Event`]) and what the person answers ([`Reply`]), the same for every tool.
//! - [`chat`]: the chat as the page draws it, built from those events. Pure.
//! - [`claude`]: Claude Code's own words (JSON lines) to and from events. Pure.
//! - [`codex`]: Codex's own words (JSON-RPC lines), the same way. Pure.
//! - [`agy`]: Antigravity's own words (the Agent Client Protocol), the same way. Pure.
//! - [`handoff`]: a shortened copy of a chat, for the tool that goes on with it. Pure.
//! - [`run`]: the tool's process: two threads, so the caller never waits for it.
//!
//! No window, no engine and no app name in here: another app can use it as it is. The person's own program runs, with
//! its own sign-in: nothing here reads or keeps a token.

pub mod agy;
pub mod chat;
pub mod claude;
pub mod codex;
pub mod event;
pub mod handoff;
pub mod run;

pub use chat::Chat;
pub use event::{Ask, AskKind, Command, End, Event, Lost, Picture, Question, Reply, lost};
