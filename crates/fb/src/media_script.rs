//! What is asked of a page about its video or sound (docs/now-playing.md): the one script, its `Runtime.evaluate`
//! call and the reading of its answer. Pure. The page's words never come in here: an answer is five yes or no and an
//! error out of a fixed list.

use serde_json::{Value, json};

/// How far the skip buttons go (seconds).
pub const SKIP: i8 = 10;

/// What is asked of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    /// Only how it is.
    Read,
    /// Plays, or pauses.
    Toggle,
    /// Goes this many seconds on (back: negative).
    Skip(i8),
    /// Whether there is a video to float; `only_playing`: not a paused one. Asked first: only a page that has one gets
    /// the click that [`Verb::Float`] is.
    CanFloat { only_playing: bool },
    /// The video goes to the engine's small window.
    Float { only_playing: bool },
    /// The floating video goes back into its page.
    Back,
}

impl Verb {
    /// It is about a new float.
    pub fn floats(self) -> bool {
        matches!(self, Verb::CanFloat { .. } | Verb::Float { .. })
    }
}

/// The page's player after the ask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub found: bool,
    /// It is a video that can float.
    pub video: bool,
    pub paused: bool,
    pub muted: bool,
    pub floating: bool,
    /// It can be skipped in.
    pub skip: bool,
    /// Why the ask was not done, one of [`ERRORS`].
    pub error: Option<&'static str>,
}

/// The errors an answer can have. "none": there is no such player.
const ERRORS: [&str; 6] = [
    "none",
    "NotAllowedError",
    "InvalidStateError",
    "NotSupportedError",
    "SecurityError",
    "AbortError",
];

/// The script. It leaves nothing on `window`, and runs in the app's own isolated world: the page's scripts can change
/// nothing it calls or reads. Players in shadow roots and in frames of the same site count. The best
/// one is taken: the floating one, one that is heard, one that was paused, one that plays without sound; the larger one
/// of two alike. Nothing is awaited before `requestPictureInPicture`. A protected player is not skipped in: setting
/// its time stops some of them.
const SCRIPT: &str = "(async (verb, n, KNOWN) => {
const all = [];
const walk = (root) => {
  for (const v of root.querySelectorAll('video,audio')) all.push(v);
  for (const f of root.querySelectorAll('iframe')) {
    let d = null; try { d = f.contentDocument; } catch {}
    if (d) walk(d);
  }
  for (const e of root.querySelectorAll('*')) if (e.shadowRoot) walk(e.shadowRoot);
};
walk(document);
const pip = (v) => { try { return v.matches(':picture-in-picture'); } catch { return false; } };
const quiet = (v) => v.muted || v.volume === 0;
const floats = (v) => v.localName === 'video' && v.readyState >= 1 && v.videoWidth > 0 && \
v.ownerDocument.pictureInPictureEnabled === true;
const rank = (v) => pip(v) ? 5 : !v.paused ? (quiet(v) ? 2 : 4) : v.currentTime > 0 ? (quiet(v) ? 1 : 3) : 0;
const box = (v) => { const r = v.getBoundingClientRect(); return r.width * r.height; };
const can = (v) => verb === 'float' || verb === 'can-float' ? floats(v) && (n === 0 || !v.paused || pip(v)) : verb === 'back' ? pip(v) : rank(v) > 0;
const v = all.filter(can).sort((a, b) => rank(b) - rank(a) || box(b) - box(a))[0];
if (!v) return {found: false, video: false, paused: true, muted: false, floating: false, skip: false, error: 'none'};
let error = '';
const range = () => { const s = v.seekable; return s.length ? [s.start(0), s.end(s.length - 1)] : [0, 0]; };
try {
  if (verb === 'float' && !pip(v)) {
    v.disablePictureInPicture = false;
    await v.requestPictureInPicture();
  } else if (verb === 'float' || verb === 'back') {
    await v.ownerDocument.exitPictureInPicture();
  } else if (verb === 'toggle') {
    if (v.paused) await Promise.race([v.play(), new Promise((r) => setTimeout(r, 1000))]);
    else v.pause();
  } else if (verb === 'skip') {
    const [a, b] = range();
    v.currentTime = Math.min(Math.max(v.currentTime + n, a), b);
  }
} catch (e) { const s = e && e.name; error = KNOWN.includes(s) ? s : 'other'; }
const [a, b] = range();
return {found: true, video: floats(v), paused: !!v.paused, muted: !!quiet(v), floating: !!pip(v), \
skip: !v.mediaKeys && b - a > 1, error};
})";

/// The parameters of `Runtime.evaluate` for `verb` in the app's world `context` of the page. Only [`Verb::Float`] counts as the person's own click: the engine
/// floats nothing without one.
pub fn params(verb: Verb, context: i64) -> String {
    let (word, n) = match verb {
        Verb::Read => ("read", 0),
        Verb::Toggle => ("toggle", 0),
        Verb::Skip(s) => ("skip", i32::from(s)),
        Verb::CanFloat { only_playing } => ("can-float", i32::from(only_playing)),
        Verb::Float { only_playing } => ("float", i32::from(only_playing)),
        Verb::Back => ("back", 0),
    };
    let known = json!(ERRORS);
    json!({
        "expression": format!("{SCRIPT}('{word}', {n}, {known})"),
        "contextId": context,
        "returnByValue": true,
        "awaitPromise": true,
        "silent": true,
        "userGesture": matches!(verb, Verb::Float { .. }),
    })
    .to_string()
}

/// The answer to [`params`]' call. None when it is not one of the script's.
pub fn parse(answer: &str) -> Option<Facts> {
    let v: Value = serde_json::from_str(answer).ok()?;
    if !v["exceptionDetails"].is_null() {
        return None;
    }
    let v = &v["result"]["value"];
    let yes = |k: &str| v[k].as_bool();
    Some(Facts {
        found: yes("found")?,
        video: yes("video")?,
        paused: yes("paused")?,
        muted: yes("muted")?,
        floating: yes("floating")?,
        skip: yes("skip")?,
        error: match v["error"].as_str()? {
            "" => None,
            e => Some(
                ERRORS
                    .into_iter()
                    .find(|known| *known == e)
                    .unwrap_or("other"),
            ),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_float_counts_as_a_click() {
        for (verb, click, end) in [
            (Verb::Read, false, "('read', 0,"),
            (Verb::Toggle, false, "('toggle', 0,"),
            (Verb::Skip(-SKIP), false, "('skip', -10,"),
            (Verb::Back, false, "('back', 0,"),
            (
                Verb::CanFloat { only_playing: true },
                false,
                "('can-float', 1,",
            ),
            (Verb::Float { only_playing: true }, true, "('float', 1,"),
            (
                Verb::Float {
                    only_playing: false,
                },
                true,
                "('float', 0,",
            ),
        ] {
            let p: Value = serde_json::from_str(&params(verb, 7)).unwrap();
            assert_eq!(p["userGesture"], click, "{verb:?}");
            assert_eq!(p["awaitPromise"], true);
            // Never in the page's own world.
            assert_eq!(p["contextId"], 7);
            assert!(p["expression"].as_str().unwrap().contains(end), "{verb:?}");
        }
    }

    #[test]
    fn odd_answers_are_no_facts() {
        let good = json!({"found": true, "video": true, "paused": false, "muted": false,
            "floating": true, "skip": false, "error": ""});
        let said = |v: &Value| parse(&json!({"result": {"value": v}}).to_string());
        assert_eq!(
            said(&good),
            Some(Facts {
                found: true,
                video: true,
                floating: true,
                ..Facts::default()
            })
        );
        for key in ["found", "video", "paused", "muted", "floating", "skip"] {
            for odd in [json!(1), json!("true"), Value::Null] {
                let mut v = good.clone();
                v[key] = odd;
                assert_eq!(said(&v), None, "{key}");
            }
        }
        for (e, want) in [
            ("none", "none"),
            ("NotAllowedError", "NotAllowedError"),
            ("the page's own words", "other"),
        ] {
            let mut v = good.clone();
            v["error"] = json!(e);
            assert_eq!(said(&v).unwrap().error, Some(want));
        }
        for text in ["", "{}", "[]", "nonsense"] {
            assert_eq!(parse(text), None);
        }
        let threw = json!({"result": {"value": good}, "exceptionDetails": {"text": "x"}});
        assert_eq!(parse(&threw.to_string()), None);
    }

    /// An answer has a fixed size: yes or no, and an error of the list.
    #[test]
    fn the_script_answers_in_a_few_words() {
        for part in [
            "paused: !!v.paused",
            "muted: !!quiet(v)",
            "floating: !!pip(v)",
            "KNOWN.includes(s) ? s : 'other'",
        ] {
            assert!(SCRIPT.contains(part), "{part}");
        }
        let p = params(Verb::Read, 7);
        assert!(ERRORS.iter().all(|e| p.contains(e)));
    }

    #[test]
    fn the_script_leaves_nothing_on_window() {
        assert!(!SCRIPT.contains("window") && !SCRIPT.contains("globalThis"));
        // Nothing is awaited on the way to the float: the click would be over.
        let before = SCRIPT.split("await v.requestPictureInPicture").next();
        assert!(!before.unwrap().contains("await "));
    }
}
