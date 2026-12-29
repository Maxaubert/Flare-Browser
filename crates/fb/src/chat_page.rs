//! The chat panel's page (`crates/fb/chat/`, docs/chat-plan.md): one document made from the exe's own text, and the closed
//! list of what it may ask. Pure; `chat_glue.rs` is the window's side.
//!
//! The document is given to the engine as text (`WebBackend::open_panel`), so no file of it is on the disk where an AI
//! tool could change it. It has no network, no frames, and no script but ours.

use fb_agents::chat::{Item, State};
use fb_agents::{Ask, AskKind, Chat, End, Reply};
use serde_json::{Value, json};

use crate::chat_files;
use crate::chat_voice;
use crate::quick_agent::{Agent, Pick};

/// Claude's mark, as the quick message bar draws it.
const CLAUDE_ICON: &str = r##"<svg width="18" height="18" aria-hidden="true" viewBox="0 0 24 24" xmlns="http://www.w3.org/2000/svg"><path fill="#d97757" d="m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z"/></svg>"##;

/// Codex's, in the colour of the text beside it.
fn codex_icon() -> String {
    include_str!("../ui/quick/agent-openai.svg")
        .trim()
        .replace(
            "<svg ",
            "<svg width=\"18\" height=\"18\" aria-hidden=\"true\" ",
        )
        .replace("fill=\"#e8e6df\"", "fill=\"currentColor\"")
}

/// Antigravity's.
fn agy_icon() -> String {
    include_str!("../ui/quick/agent-agy.svg").trim().replace(
        "<svg ",
        "<svg width=\"18\" height=\"18\" aria-hidden=\"true\" ",
    )
}

/// The longest message of the person's.
pub const TEXT_MAX: usize = 200_000;

/// The whole page. `nonce` is new for each one: the policy lets only the script that has it run. `theme`: the look it
/// starts with, as `Ctl::ntp_theme` gives it, so its first frame has the right colours.
pub fn document(nonce: &str, theme: &Value) -> String {
    let tokens = theme["tokens"].as_object().into_iter().flatten();
    let vars: String = tokens
        .filter_map(|(k, v)| Some(format!("--{k}:{};", v.as_str()?)))
        .collect();
    let js = concat!(
        include_str!("../chat/md.js"),
        include_str!("../chat/chat.js")
    );
    include_str!("../chat/index.html")
        .replace("__NONCE__", nonce)
        .replace(
            "__CSS__",
            &format!(":root{{{vars}}}{}", include_str!("../chat/chat.css")),
        )
        .replace(
            "__JS__",
            &js.replace("__CLAUDE__", CLAUDE_ICON)
                .replace("__CODEX__", &codex_icon())
                .replace("__AGY__", &agy_icon()),
        )
}

/// What the page may ask.
#[derive(Debug, PartialEq)]
pub enum Req {
    Ready,
    Say(String),
    /// A file for the message: the page's name for it, its own, its size, a small picture of it or "", and that it is the
    /// first of those given together.
    Attach(String, String, usize, String, bool),
    /// A piece of one, in base64.
    Piece(String, String),
    /// Take one away: the person did, or the page could not read it.
    Unattach(String, bool),
    /// "/" was typed: which commands are there?
    Offers,
    Stop,
    /// Read an answer aloud: the page's name for this reading, and its text. And: be quiet.
    Speak(String, String),
    Hush,
    /// The microphone button; nothing of what it does; the model may be fetched.
    Mic,
    MicOff,
    MicGet,
    Reply(String, Reply),
    Model(Pick),
    New,
    /// Another chat, from the list; a click on one's delete button; the list shown or not.
    Pick(String),
    Drop(String),
    List(bool),
    Close,
    /// Escape in the page: the keys go back to the tab's page.
    Leave,
    Link(String),
    Copy(String),
    /// What is typed and not sent.
    Draft(String),
}

/// One message of the page, with the chat it showed then ("" before the first); `None` for anything that is not on the
/// list.
pub fn parse(text: &str) -> Option<(String, Req)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let s = |k: &str, max: usize| {
        v[k].as_str()
            .filter(|s| !s.is_empty() && s.len() <= max)
            .map(String::from)
    };
    let chat = v["chat"].as_str().filter(|c| c.len() <= 40);
    let req = match v["t"].as_str()? {
        "ready" => Req::Ready,
        // With files a message may have no words.
        "say" => Req::Say(
            v["text"]
                .as_str()
                .filter(|t| t.len() <= TEXT_MAX * 4)?
                .to_string(),
        ),
        "attach" => Req::Attach(
            s("id", 40)?,
            s("name", 1000)?,
            usize::try_from(v["size"].as_u64()?).ok()?,
            v["preview"].as_str()?.to_string(),
            v["first"] == true,
        ),
        "piece" => Req::Piece(s("id", 40)?, s("data", 900_000)?),
        "unattach" => Req::Unattach(s("id", 40)?, v["failed"] == true),
        "offers" => Req::Offers,
        "stop" => Req::Stop,
        "reply" => Req::Reply(
            s("id", 200)?,
            match v["how"].as_str()? {
                "allow" => Reply::Allow,
                "chat" => Reply::AllowForChat,
                "deny" => Reply::Deny,
                _ => return None,
            },
        ),
        "answers" => {
            let a = v["answers"].as_array().filter(|a| a.len() <= 20)?;
            let a: Option<Vec<String>> = a
                .iter()
                .map(|x| x.as_str().filter(|x| x.len() <= 20_000).map(String::from))
                .collect();
            Req::Reply(s("id", 200)?, Reply::Answers(a?))
        }
        "model" => Req::Model(Pick {
            agent: Agent::from_word(v["agent"].as_str()?)?,
            model: s("id", 100)?,
        }),
        "new" => Req::New,
        "pick" => Req::Pick(s("id", 40)?),
        "drop" => Req::Drop(s("id", 40)?),
        "list" => Req::List(v["on"].as_bool()?),
        "close" => Req::Close,
        "leave" => Req::Leave,
        "link" => Req::Link(s("url", 8000)?),
        "speak" => Req::Speak(s("of", 100)?, s("text", chat_voice::TEXT_MAX)?),
        "hush" => Req::Hush,
        "mic" => Req::Mic,
        "micoff" => Req::MicOff,
        "micget" => Req::MicGet,
        "copy" => Req::Copy(s("text", TEXT_MAX * 4)?),
        "draft" => Req::Draft(
            v["text"]
                .as_str()
                .filter(|t| t.len() <= TEXT_MAX * 4)?
                .to_string(),
        ),
        _ => return None,
    };
    Some((chat.unwrap_or_default().to_string(), req))
}

fn item(i: &Item) -> Value {
    match i {
        Item::Mine { text, files, .. } if files.is_empty() => json!({"k": "me", "text": text}),
        Item::Mine { text, files, .. } => {
            json!({"k": "me", "text": text, "files": chat_files::of_message(files)})
        }
        Item::Asked(all) => json!({"k": "asked", "all": all}),
        Item::Note(text) => json!({"k": "note", "text": text}),
        Item::Answer { text, steps, end } => {
            let (end, error) = match end {
                None => (Value::Null, ""),
                Some(End::Done) => ("done".into(), ""),
                Some(End::Stopped) => ("stopped".into(), ""),
                Some(End::Failed(e)) => ("failed".into(), e.as_str()),
            };
            let steps: Vec<Value> = steps
                .iter()
                .map(|s| json!({"title": s.title, "ok": s.ok}))
                .collect();
            json!({"k": "ai", "text": text, "steps": steps, "end": end, "error": error})
        }
    }
}

fn ask(a: &Ask) -> Value {
    match &a.kind {
        AskKind::Permission {
            tool,
            title,
            detail,
            for_chat,
        } => {
            json!({"id": a.id, "tool": tool, "title": title, "detail": detail, "for_chat": for_chat})
        }
        AskKind::Questions(q) => {
            let q: Vec<Value> = q
                .iter()
                .map(|q| json!({"text": q.text, "options": q.options, "many": q.many, "secret": q.secret}))
                .collect();
            json!({"id": a.id, "questions": q})
        }
    }
}

/// What the page has of the chat, so that only what changed is sent.
#[derive(Default)]
pub struct Sent {
    items: Vec<Value>,
    rest: Value,
}

impl Sent {
    /// The chat it has.
    pub fn chat(&self) -> &str {
        self.rest["chat"].as_str().unwrap_or_default()
    }

    /// The message that brings the page to `chat`; `None` when it is there. `all`: the page has nothing yet.
    pub fn news(&mut self, chat: &Chat, about: Value, all: bool) -> Option<Value> {
        let items: Vec<Value> = chat.items.iter().map(item).collect();
        let mut rest = about;
        rest["asks"] = chat.asks.iter().map(ask).collect();
        rest["state"] = match chat.state() {
            State::Idle => "idle",
            State::Working => "working",
            State::NeedsYou => "needs",
        }
        .into();
        if !all && items == self.items && rest == self.rest {
            return None;
        }
        let old = if all { &[][..] } else { &self.items[..] };
        let set: Vec<Value> = items
            .iter()
            .enumerate()
            .filter(|(n, i)| old.get(*n) != Some(i))
            .map(|(n, i)| json!([n, i]))
            .collect();
        let mut m = rest.clone();
        m["t"] = "chat".into();
        m["all"] = all.into();
        m["len"] = items.len().into();
        m["set"] = set.into();
        (self.items, self.rest) = (items, rest);
        Some(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_agents::Event;

    #[test]
    fn the_page_has_one_script_no_network_and_no_place_left_open() {
        let d = document("abc123", &json!({"tokens": {"side": "rgba(1,2,3,1.000)"}}));
        assert!(d.contains("--side:rgba(1,2,3,1.000);"));
        assert_eq!(d.matches("<script").count(), 1);
        assert!(d.contains("script-src 'nonce-abc123'") && d.contains("default-src 'none'"));
        for gap in [
            "__NONCE__",
            "__CSS__",
            "__JS__",
            "__CLAUDE__",
            "__CODEX__",
            "__AGY__",
        ] {
            assert!(!d.contains(gap), "{gap}");
        }
        // The engine takes 2 MB of text at most.
        assert!(d.len() < 500_000);
    }

    #[test]
    fn only_what_is_on_the_list_is_heard() {
        let of = |s: &str| parse(s).map(|(chat, r)| (chat, Some(r)));
        assert_eq!(
            of(r#"{"t":"stop","chat":"c"}"#),
            Some(("c".into(), Some(Req::Stop)))
        );
        let parse = |s: &str| parse(s).map(|(_, r)| r);
        assert_eq!(parse(r#"{"t":"list","on":true}"#), Some(Req::List(true)));
        let r = parse(r#"{"t":"reply","id":"q","how":"chat"}"#);
        assert_eq!(r, Some(Req::Reply("q".into(), Reply::AllowForChat)));
        let r = parse(r#"{"t":"answers","id":"q","answers":["a","b"]}"#);
        assert_eq!(
            r,
            Some(Req::Reply(
                "q".into(),
                Reply::Answers(vec!["a".into(), "b".into()])
            ))
        );
        let r = parse(r#"{"t":"draft","text":""}"#);
        assert_eq!(r, Some(Req::Draft(String::new())));
        for bad in [
            "",
            "stop",
            r#"{"t":"run"}"#,
            r#"{"t":"say"}"#,
            r#"{"t":"attach","id":"a","name":"x","size":-1,"preview":""}"#,
            r#"{"t":"piece","id":"a","data":""}"#,
            r#"{"t":"reply","id":"q","how":"always"}"#,
            r#"{"t":"reply","how":"allow"}"#,
            r#"{"t":"answers","id":"q","answers":[1]}"#,
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_news_is_sent() {
        let (mut c, mut s) = (Chat::default(), Sent::default());
        let about = || json!({"model": "m"});
        c.sent("1", "hi");
        let m = s.news(&c, about(), true).expect("all of it");
        assert_eq!(
            (&m["len"], &m["all"], &m["state"]),
            (&json!(1), &json!(true), &json!("working"))
        );
        assert_eq!(s.news(&c, about(), false), None);
        c.apply(Event::Took("1".into()));
        c.apply(Event::Text("he".into()));
        let m = s.news(&c, about(), false).expect("the answer");
        assert_eq!(m["set"].as_array().map(Vec::len), Some(1));
        assert_eq!(m["set"][0][0], 1);
        c.apply(Event::Text("llo".into()));
        let m = s.news(&c, about(), false).expect("more of it");
        assert_eq!(m["set"][0][1]["text"], "hello");
        assert!(s.news(&c, json!({"model": "n"}), false).is_some());
    }
}
