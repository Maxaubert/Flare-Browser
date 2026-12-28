//! The "/" menu of the chat (docs/chat-plan.md step 7): the slash commands and skills that the picked tool has.
//!
//! The list is asked for when the person first types "/" (a short process of its own, nothing is said in it), and a tool
//! that runs tells its own. Antigravity has a list only once it runs. A command goes to the tool alone: with a note or a
//! copy of the chat before it, it would be plain text there.

use std::collections::HashMap;
use std::time::Duration;

use fb_agents::Command;
use fb_agents::run::{Place, claude_commands, codex_skills};
use serde_json::{Value, json};

use crate::quick_agent::Agent;
use crate::{Ctl, chat_tools, helper, with_app};

const ASK_MAX: Duration = Duration::from_secs(20);
const NAME_MAX: usize = 100;
const ABOUT_MAX: usize = 160;
/// Claude Code's own that do nothing here: they are about its terminal, or change the session or the model behind the
/// app's back (the chat has its own buttons for those).
const HIDDEN: [&str; 36] = [
    "add-dir",
    "agents",
    "auto-mode-setup",
    "autocompact",
    "clear",
    "color",
    "config",
    "doctor",
    "effort",
    "exit",
    "extra-usage",
    "fast",
    "focus",
    "heapdump",
    "hooks",
    "ide",
    "import",
    "init",
    "keybindings-help",
    "list-agents",
    "login",
    "logout",
    "mcp",
    "model",
    "output-style",
    "permissions",
    "plugin-authoring",
    "reload-plugins",
    "reload-skills",
    "rename",
    "resume",
    "statusline",
    "terminal-setup",
    "theme",
    "usage-credits",
    "workflow-launch-exec",
];

/// What the tools offer, as far as it is known.
#[derive(Default)]
pub struct Offers {
    known: HashMap<Agent, Vec<Command>>,
    asked: Vec<Agent>,
    failed: Vec<Agent>,
}

/// The ones that are of use in the chat. A name is put into a message, so it must be one word.
fn useful(agent: Agent, all: Vec<Command>) -> Vec<Command> {
    let word = |n: &str| {
        !n.is_empty()
            && n.len() <= NAME_MAX
            && !n.starts_with("__")
            && n.chars().all(|c| c.is_alphanumeric() || ":_-.".contains(c))
    };
    let mut out: Vec<Command> = Vec::new();
    for c in all {
        let hidden = agent == Agent::Claude && HIDDEN.contains(&c.name.as_str());
        if hidden || !word(&c.name) || out.iter().any(|o| o.name == c.name) {
            continue;
        }
        out.push(Command {
            about: helper::clean_text(&c.about, ABOUT_MAX),
            args: helper::clean_text(&c.args, ABOUT_MAX),
            name: c.name,
        });
    }
    out
}

/// A message as its tool wants it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Said {
    pub text: String,
    /// It is a command: nothing may go with it.
    pub alone: bool,
}

impl Offers {
    pub fn heard(&mut self, agent: Agent, all: Vec<Command>) {
        self.failed.retain(|a| *a != agent);
        self.known.insert(agent, useful(agent, all));
    }

    /// `text` for `agent`: Codex names a skill with `$`, anywhere in a message.
    pub fn said(&self, agent: Agent, text: &str) -> Said {
        let own = text.trim_start();
        let word = own
            .strip_prefix('/')
            .and_then(|t| t.split(char::is_whitespace).next());
        let known = self.known.get(&agent).into_iter().flatten();
        let is = word.is_some_and(|w| known.clone().any(|c| c.name == w));
        match (is, agent) {
            (true, Agent::Codex) => Said {
                text: format!("${}", &own[1..]),
                alone: false,
            },
            (true, _) => Said {
                text: own.to_string(),
                alone: true,
            },
            _ => Said {
                text: text.to_string(),
                alone: false,
            },
        }
    }

    /// The menu of `agent` for the page.
    pub fn page(&self, agent: Agent) -> Value {
        let known = self.known.get(&agent);
        let state = if known.is_some() {
            "ready"
        } else if self.asked.contains(&agent) {
            "asked"
        } else if agent == Agent::Agy {
            "later"
        } else if self.failed.contains(&agent) {
            "failed"
        } else {
            "none"
        };
        let rows = known.into_iter().flatten();
        let rows = rows.map(|c| json!([c.name, c.about, c.args]));
        json!({"t": "offers", "state": state, "name": agent.name(), "rows": rows.collect::<Vec<_>>()})
    }
}

impl Ctl {
    /// The person typed "/" in chat `id`: its tool's list is read, unless it is known.
    pub(crate) fn chat_offers_ask(&mut self, id: &str) {
        let Some(agent) = self.chat.chats.get(id).map(|c| c.head.pick.agent) else {
            return;
        };
        let o = &mut self.chat.offers;
        if agent == Agent::Agy || o.known.contains_key(&agent) || o.asked.contains(&agent) {
            return;
        }
        o.asked.push(agent);
        let (profile, e2e) = (self.profile.clone(), self.e2e);
        let stand_ins = self.chat.stand_ins.clone();
        let read = move || {
            let tool = chat_tools::find_tool(agent, &profile, &stand_ins, e2e)?;
            // As a chat's own folder is: with no project in it.
            let folder = profile.join("chats");
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let place = Place {
                program: tool.program,
                folder,
                env: tool.env,
            };
            match agent {
                Agent::Codex => codex_skills(&place, ASK_MAX),
                _ => claude_commands(&place, ASK_MAX),
            }
        };
        let spawned = std::thread::Builder::new()
            .name("chat-offers".into())
            .spawn(move || {
                let all = read();
                let _ = slint::invoke_from_event_loop(move || {
                    with_app(move |c| c.chat_offers_came(agent, all));
                });
            });
        if let Err(e) = spawned {
            self.chat_offers_came(agent, Err(e.to_string()));
        }
    }

    fn chat_offers_came(&mut self, agent: Agent, all: Result<Vec<Command>, String>) {
        let o = &mut self.chat.offers;
        o.asked.retain(|a| *a != agent);
        match all {
            Ok(all) => {
                log::info!("the chat's commands: {} read", all.len());
                o.heard(agent, all);
            }
            Err(e) => {
                log::warn!("the chat's commands could not be read: {e}");
                o.failed.push(agent);
            }
        }
        self.chat_push(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offers(agent: Agent, names: &[&str]) -> Offers {
        let one = |n: &&str| Command {
            name: n.to_string(),
            about: "Does\nit".into(),
            args: String::new(),
        };
        let mut o = Offers::default();
        o.heard(agent, names.iter().map(one).collect());
        o
    }

    #[test]
    fn a_command_goes_alone_and_codex_gets_its_own_mark() {
        let o = offers(Agent::Claude, &["compact", "a:b"]);
        let of = |t: &str| {
            let s = o.said(Agent::Claude, t);
            (s.text, s.alone)
        };
        assert_eq!(of(" /compact now"), ("/compact now".into(), true));
        assert_eq!(of("/a:b"), ("/a:b".into(), true));
        for plain in [
            "/compactor",
            "/",
            "/ compact",
            "see /compact",
            "/usr/bin",
            "!ls",
        ] {
            assert_eq!(of(plain), (plain.into(), false));
        }
        // Another tool's command is plain text.
        assert!(!o.said(Agent::Agy, "/compact").alone);
        let o = offers(Agent::Codex, &["pdf:pdf"]);
        let s = o.said(Agent::Codex, "/pdf:pdf read\nthis");
        assert_eq!((s.text.as_str(), s.alone), ("$pdf:pdf read\nthis", false));
    }

    #[test]
    fn the_menu_has_only_what_is_of_use_here() {
        let names = ["clear", "__x", "compact", "compact", "two words", "", "own"];
        let o = offers(Agent::Claude, &names);
        let v = o.page(Agent::Claude);
        assert_eq!(v["state"], "ready");
        assert_eq!(
            v["rows"],
            json!([["compact", "Does it", ""], ["own", "Does it", ""]])
        );
        assert_eq!(o.page(Agent::Codex)["state"], "none");
        assert_eq!(o.page(Agent::Agy)["state"], "later");
    }

    /// By hand: `cargo nextest run -p fb real_tools_offer --run-ignored all --no-capture`. It says nothing to them.
    #[test]
    #[ignore = "asks the tools of this PC"]
    fn the_real_tools_offer_something() {
        let dir = std::env::temp_dir().join(format!("chat-offers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        for agent in [Agent::Claude, Agent::Codex] {
            let t0 = std::time::Instant::now();
            let tool =
                chat_tools::find_tool(agent, &dir, &HashMap::new(), false).expect("the tool");
            let place = Place {
                program: tool.program,
                folder: dir.clone(),
                env: tool.env,
            };
            let all = match agent {
                Agent::Codex => codex_skills(&place, ASK_MAX),
                _ => claude_commands(&place, ASK_MAX),
            };
            let all = all.expect("a list");
            let of = useful(agent, all.clone()).len();
            println!("{agent:?}: {of} of {} in {:?}", all.len(), t0.elapsed());
            assert!(of > 0);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
