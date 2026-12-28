//! What the browsing helper sees and does in a page (plan PR 24), as pure functions: the page snapshot trimmed out
//! of the browser's accessibility tree, element rectangles and click points, the keys, the click's hit test and the
//! fixed checker of `wait`. No COM, no Slint, no clock. Copied from Flare's `flare-surfaces/src/agent_web.rs` (the
//! picture, the arrow and `eval` left out).
//!
//! Everything a page says is untrusted text: it is cleaned here (control and invisible characters gone, white space
//! collapsed, every field capped) before it can reach the model, and the tool layer cleans and fences it once more.
//! Nothing in this file builds a script from page or caller text except [`wait_expression`], which only ever puts one
//! JSON string literal into a fixed template, and the checks run in an isolated world of the app's own.

use serde_json::{Value, json};

use crate::helper::{clean_text, invisible};

/// The most elements one snapshot reports.
pub const MAX_ELEMENTS: usize = 400;
/// The longest name or value of one element, in characters.
pub const TEXT_MAX: usize = 160;
/// The longest link address kept, in characters.
pub const HREF_MAX: usize = 200;
/// The most text one `type` inserts.
pub const TYPE_MAX: usize = 20_000;
/// The longest text a wait or a click by text looks for.
pub const WAIT_TEXT_MAX: usize = 500;
/// The longest a wait lasts (the caller's `timeout_ms` is cut to it).
pub const WAIT_MAX_MS: u64 = 30_000;
/// A wait with no `timeout_ms`.
pub const WAIT_DEFAULT_MS: u64 = 10_000;
/// The name of the app's isolated world in a page: its checks never run in the page's own world.
pub const WORLD: &str = "flare-browser-helper";

// ---- the snapshot ----------------------------------------------------------------------------

/// One thing worth showing the model, before its place on the screen is known.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// The browser's number for the node; a ref maps to it.
    pub backend_id: i64,
    pub role: String,
    pub name: String,
    pub value: String,
    pub states: Vec<String>,
    /// A control a person can act on (as opposed to text).
    pub interactive: bool,
    /// A heading's level.
    pub level: Option<u32>,
    /// A link's address.
    pub href: Option<String>,
}

const INTERACTIVE: [&str; 24] = [
    "button",
    "link",
    "textbox",
    "searchbox",
    "combobox",
    "checkbox",
    "radio",
    "switch",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "tab",
    "option",
    "slider",
    "spinbutton",
    "listbox",
    "treeitem",
    "popupbutton",
    "comboboxselect",
    "comboboxmenubutton",
    "disclosuretriangle",
    "colorwell",
    "textfield",
    "togglebutton",
];

/// Roles kept for what they say, with a name: they rank with text when the list must be cut.
const NAMED: [&str; 8] = [
    "heading",
    "image",
    "img",
    "alert",
    "status",
    "dialog",
    "alertdialog",
    "statictext",
];

fn prop<'a>(node: &'a Value, name: &str) -> Option<&'a Value> {
    node.get("properties")?
        .as_array()?
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
        .and_then(|p| p.get("value"))
        .and_then(|v| v.get("value"))
}

fn prop_true(node: &Value, name: &str) -> bool {
    match prop(node, name) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "true",
        _ => false,
    }
}

fn scalar_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn states_of(node: &Value, role: &str) -> Vec<String> {
    let mut v = Vec::new();
    for s in ["disabled", "required", "readonly", "invalid", "modal"] {
        if prop_true(node, s) {
            v.push(s.to_string());
        }
    }
    if prop_true(node, "focused") {
        v.push("focused".to_string());
    }
    if prop_true(node, "selected") {
        v.push("selected".to_string());
    }
    let checkable = matches!(
        role,
        "checkbox" | "radio" | "switch" | "menuitemcheckbox" | "menuitemradio" | "togglebutton"
    );
    match prop(node, "checked") {
        Some(Value::Bool(true)) => v.push("checked".to_string()),
        Some(Value::String(s)) if s == "true" => v.push("checked".to_string()),
        Some(Value::String(s)) if s == "mixed" => v.push("mixed".to_string()),
        Some(_) if checkable => v.push("unchecked".to_string()),
        None if checkable => v.push("unchecked".to_string()),
        _ => {}
    }
    match prop(node, "pressed") {
        Some(Value::Bool(true)) => v.push("pressed".to_string()),
        Some(Value::String(s)) if s == "true" => v.push("pressed".to_string()),
        Some(Value::String(s)) if s == "mixed" => v.push("mixed".to_string()),
        _ => {}
    }
    match prop(node, "expanded") {
        Some(Value::Bool(true)) => v.push("expanded".to_string()),
        Some(Value::Bool(false)) => v.push("collapsed".to_string()),
        _ => {}
    }
    v
}

/// The trimmed list out of `Accessibility.getFullAXTree`'s answer: interactive controls and the text worth reading,
/// in document order, at most [`MAX_ELEMENTS`]. A page with more keeps every control first and fills what is left
/// with its text; the flag says it was cut. Text inside a named control or heading (the words of a link) is not
/// repeated.
pub fn candidates(ax: &Value) -> (Vec<Candidate>, bool) {
    let Some(nodes) = ax.get("nodes").and_then(Value::as_array) else {
        return (Vec::new(), false);
    };
    let index: std::collections::HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| Some((n.get("nodeId")?.as_str()?, i)))
        .collect();
    // Roots: nodes that are nobody's child (normally just the first).
    let mut has_parent = vec![false; nodes.len()];
    for n in nodes {
        for c in n
            .get("childIds")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(&i) = c.as_str().and_then(|c| index.get(c)) {
                has_parent[i] = true;
            }
        }
    }
    let mut visited = vec![false; nodes.len()];
    let mut out: Vec<Candidate> = Vec::new();
    // Depth-first, document order. The flag: a named control or heading is above, so its words are not repeated as
    // text. Seeds: the roots, then every node in order (reached only when a cycle or an orphan left it unseen).
    let seeds: Vec<usize> = (0..nodes.len())
        .filter(|i| !has_parent[*i])
        .chain(0..nodes.len())
        .collect();
    let mut stack: Vec<(usize, bool)> = seeds.into_iter().rev().map(|i| (i, false)).collect();
    // A cycle or a shared child in a hostile tree is visited once; a total bound stops a runaway.
    let mut budget = 200_000usize;
    while let Some((i, covered)) = stack.pop() {
        if visited[i] || budget == 0 {
            continue;
        }
        visited[i] = true;
        budget -= 1;
        let node = &nodes[i];
        let ignored = node
            .get("ignored")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut child_covered = covered;
        if !ignored && let Some(c) = candidate_of(node, covered) {
            child_covered =
                covered || ((c.interactive || c.role == "heading") && !c.name.is_empty());
            // The same words twice in a row are one element.
            let dup = !c.interactive
                && out
                    .last()
                    .is_some_and(|l| !l.interactive && l.role == c.role && l.name == c.name);
            if !dup {
                out.push(c);
            }
        }
        if let Some(kids) = node.get("childIds").and_then(Value::as_array) {
            for k in kids.iter().rev() {
                if let Some(&j) = k.as_str().and_then(|k| index.get(k)) {
                    stack.push((j, child_covered));
                }
            }
        }
    }
    cap(out)
}

/// A value made only of the masks a password field shows (not even its length is told).
fn masked(v: &str) -> bool {
    !v.is_empty()
        && v.chars()
            .all(|c| matches!(c, '\u{2022}' | '\u{25CF}' | '*'))
}

fn candidate_of(node: &Value, covered: bool) -> Option<Candidate> {
    let backend_id = node.get("backendDOMNodeId")?.as_i64()?;
    let role_raw = node.get("role")?.get("value")?.as_str()?;
    let role = role_raw.to_ascii_lowercase();
    let interactive = INTERACTIVE.contains(&role.as_str());
    let named = NAMED.contains(&role.as_str());
    if !interactive && !named {
        return None;
    }
    let name = clean_text(
        &scalar_text(node.get("name").and_then(|n| n.get("value"))),
        TEXT_MAX,
    );
    if !interactive && name.is_empty() {
        return None;
    }
    if role == "statictext" && covered {
        return None;
    }
    // A password field's value never leaves the page. `protected` may not be in Chromium's tree at all (not
    // confirmed), so a value made only of masks is dropped too; the e2e's password field checks the real tree.
    let value = if interactive && !prop_true(node, "protected") {
        clean_text(
            &scalar_text(node.get("value").and_then(|n| n.get("value"))),
            TEXT_MAX,
        )
    } else {
        String::new()
    };
    let value = if masked(&value) { String::new() } else { value };
    let level = prop(node, "level")
        .and_then(Value::as_u64)
        .and_then(|l| u32::try_from(l).ok());
    let href = (role == "link")
        .then(|| scalar_text(prop(node, "url")))
        .map(|u| clean_text(&u, HREF_MAX))
        .filter(|u| !u.is_empty());
    // A role is shown the way the page's author would say it: "statictext" is just text.
    let shown = match role.as_str() {
        "statictext" => "text".to_string(),
        "img" => "image".to_string(),
        "popupbutton" | "comboboxselect" | "comboboxmenubutton" => "combobox".to_string(),
        "textfield" => "textbox".to_string(),
        other => other.to_string(),
    };
    Some(Candidate {
        backend_id,
        states: states_of(node, &role),
        role: shown,
        name,
        value,
        interactive,
        level,
        href,
    })
}

fn cap(all: Vec<Candidate>) -> (Vec<Candidate>, bool) {
    if all.len() <= MAX_ELEMENTS {
        return (all, false);
    }
    let mut keep = vec![false; all.len()];
    let mut left = MAX_ELEMENTS;
    for (i, c) in all.iter().enumerate() {
        if c.interactive && left > 0 {
            keep[i] = true;
            left -= 1;
        }
    }
    for (i, c) in all.iter().enumerate() {
        if !c.interactive && left > 0 {
            keep[i] = true;
            left -= 1;
        }
    }
    let kept = all
        .into_iter()
        .zip(keep)
        .filter_map(|(c, k)| k.then_some(c))
        .collect();
    (kept, true)
}

/// The element a click by text means, out of a snapshot's elements (`ref`, `role`, `name`, `value`): the first
/// control whose name is the text (case and spacing do not matter), else the first control whose name holds it, else
/// the same among the text. None when nothing matches. The caller's text is only compared here: it never goes into
/// the page.
pub fn find_by_text(elements: &[Value], text: &str) -> Option<String> {
    let want = clean_text(text, WAIT_TEXT_MAX).to_lowercase();
    if want.is_empty() {
        return None;
    }
    let name_of = |e: &Value| {
        let n = e["name"].as_str().unwrap_or_default();
        let n = if n.is_empty() {
            e["value"].as_str().unwrap_or_default()
        } else {
            n
        };
        clean_text(n, TEXT_MAX).to_lowercase()
    };
    let control = |e: &Value| !matches!(e["role"].as_str(), Some("text" | "heading" | "image"));
    let pick = |f: &dyn Fn(&Value) -> bool| {
        elements
            .iter()
            .find(|e| f(e))
            .and_then(|e| e["ref"].as_str().map(str::to_string))
    };
    pick(&|e| control(e) && name_of(e) == want)
        .or_else(|| pick(&|e| control(e) && name_of(e).contains(&want)))
        .or_else(|| pick(&|e| name_of(e) == want))
        .or_else(|| pick(&|e| name_of(e).contains(&want)))
}

// ---- places on the page ----------------------------------------------------------------------

/// The page's visible area in CSS pixels, and where it sits in the document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub w: f64,
    pub h: f64,
    pub page_x: f64,
    pub page_y: f64,
}

/// Reads `Page.getLayoutMetrics`: the visual viewport in CSS pixels (the older device-pixel fields are used only when
/// the CSS ones are missing).
pub fn viewport_of(metrics: &Value) -> Option<Viewport> {
    let v = metrics
        .get("cssVisualViewport")
        .or_else(|| metrics.get("cssLayoutViewport"))
        .or_else(|| metrics.get("visualViewport"))
        .or_else(|| metrics.get("layoutViewport"))?;
    let num = |a: &str, b: &str| {
        v.get(a)
            .and_then(Value::as_f64)
            .or_else(|| v.get(b).and_then(Value::as_f64))
    };
    let w = num("clientWidth", "width")?;
    let h = num("clientHeight", "height")?;
    if !(w >= 1.0 && h >= 1.0 && w.is_finite() && h.is_finite()) {
        return None;
    }
    Some(Viewport {
        w,
        h,
        page_x: num("pageX", "x").unwrap_or(0.0),
        page_y: num("pageY", "y").unwrap_or(0.0),
    })
}

/// Rectangles `[x, y, w, h]` of `DOM.getContentQuads`'s answer.
fn quad_rects(quads: &Value) -> Vec<[f64; 4]> {
    quads
        .get("quads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|q| {
            let q = q.as_array()?;
            if q.len() != 8 {
                return None;
            }
            let n: Vec<f64> = q.iter().filter_map(Value::as_f64).collect();
            if n.len() != 8 || n.iter().any(|v| !v.is_finite()) {
                return None;
            }
            let xs = [n[0], n[2], n[4], n[6]];
            let ys = [n[1], n[3], n[5], n[7]];
            let min = |a: &[f64; 4]| a.iter().copied().fold(f64::INFINITY, f64::min);
            let max = |a: &[f64; 4]| a.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            Some([min(&xs), min(&ys), max(&xs) - min(&xs), max(&ys) - min(&ys)])
        })
        .collect()
}

/// The union of an element's boxes: `[x, y, w, h]` in CSS pixels from the viewport's top left. None when it has no
/// box (not rendered) or an empty one.
pub fn element_rect(quads: &Value) -> Option<[f64; 4]> {
    let rs = quad_rects(quads);
    let first = rs.first()?;
    let (mut x0, mut y0, mut x1, mut y1) =
        (first[0], first[1], first[0] + first[2], first[1] + first[3]);
    for r in &rs[1..] {
        x0 = x0.min(r[0]);
        y0 = y0.min(r[1]);
        x1 = x1.max(r[0] + r[2]);
        y1 = y1.max(r[1] + r[3]);
    }
    (x1 - x0 > 0.0 && y1 - y0 > 0.0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// Where to press on an element: the middle of the first of its boxes that shows in the viewport (a link that wraps
/// lines has several), clamped to what shows. None when no box shows.
pub fn click_point(quads: &Value, vp: &Viewport) -> Option<(f64, f64)> {
    for r in quad_rects(quads) {
        let x0 = r[0].max(0.0);
        let y0 = r[1].max(0.0);
        let x1 = (r[0] + r[2]).min(vp.w);
        let y1 = (r[1] + r[3]).min(vp.h);
        if x1 - x0 >= 1.0 && y1 - y0 >= 1.0 {
            return Some(((x0 + x1) / 2.0, (y0 + y1) / 2.0));
        }
    }
    None
}

// ---- keys ------------------------------------------------------------------------------------

/// A key press as the browser's input events take it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeySpec {
    pub key: String,
    pub code: String,
    /// The Windows virtual-key code.
    pub vk: u32,
    /// The character the key types, when it types one (no control or alt chord does).
    pub text: Option<String>,
    /// Alt 1, Control 2, Meta 4, Shift 8.
    pub modifiers: u32,
}

const MOD_ALT: u32 = 1;
const MOD_CTRL: u32 = 2;
const MOD_META: u32 = 4;
const MOD_SHIFT: u32 = 8;

fn modifier_of(name: &str) -> Option<u32> {
    match name.to_ascii_lowercase().as_str() {
        "control" | "ctrl" => Some(MOD_CTRL),
        "alt" | "option" => Some(MOD_ALT),
        "shift" => Some(MOD_SHIFT),
        "meta" | "cmd" | "command" | "win" | "windows" | "super" => Some(MOD_META),
        _ => None,
    }
}

/// The names `press` knows, for its error message and the tool's description.
pub const KEY_NAMES: &str = "Enter, Tab, Escape, Backspace, Delete, Insert, Space, ArrowUp, ArrowDown, ArrowLeft, ArrowRight, PageUp, PageDown, Home, End, F1 to F12, or one character (a letter, a digit or punctuation); with modifiers: Control+a, Shift+Tab, Alt+ArrowLeft";

fn named_key(name: &str) -> Option<(&'static str, &'static str, u32, Option<&'static str>)> {
    // (key, code, vk, text)
    Some(match name.to_ascii_lowercase().as_str() {
        "enter" | "return" => ("Enter", "Enter", 13, Some("\r")),
        "tab" => ("Tab", "Tab", 9, Some("\t")),
        "escape" | "esc" => ("Escape", "Escape", 27, None),
        "backspace" => ("Backspace", "Backspace", 8, None),
        "delete" | "del" => ("Delete", "Delete", 46, None),
        "insert" => ("Insert", "Insert", 45, None),
        "space" | "spacebar" => (" ", "Space", 32, Some(" ")),
        "arrowup" | "up" => ("ArrowUp", "ArrowUp", 38, None),
        "arrowdown" | "down" => ("ArrowDown", "ArrowDown", 40, None),
        "arrowleft" | "left" => ("ArrowLeft", "ArrowLeft", 37, None),
        "arrowright" | "right" => ("ArrowRight", "ArrowRight", 39, None),
        "pageup" => ("PageUp", "PageUp", 33, None),
        "pagedown" => ("PageDown", "PageDown", 34, None),
        "home" => ("Home", "Home", 36, None),
        "end" => ("End", "End", 35, None),
        _ => return None,
    })
}

const FKEYS: [&str; 12] = [
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
];

fn punctuation(c: char) -> Option<(&'static str, u32)> {
    Some(match c {
        '-' => ("Minus", 189),
        '=' => ("Equal", 187),
        ',' => ("Comma", 188),
        '.' => ("Period", 190),
        '/' => ("Slash", 191),
        ';' => ("Semicolon", 186),
        '\'' => ("Quote", 222),
        '[' => ("BracketLeft", 219),
        ']' => ("BracketRight", 221),
        '\\' => ("Backslash", 220),
        '`' => ("Backquote", 192),
        '+' => ("Equal", 187),
        _ => return None,
    })
}

/// Reads `Enter`, `Control+a`, `Shift+Tab`, `Alt+ArrowLeft`, `F5`, `a` into a [`KeySpec`].
pub fn parse_key(spec: &str) -> Result<KeySpec, String> {
    let spec = spec.trim();
    if spec.is_empty() || spec.chars().count() > 64 {
        return Err("key is required: a key name such as Enter or Control+a".to_string());
    }
    // "Control++" presses the plus key: a trailing plus is the key, not a separator.
    let (mods_part, key_part) = if spec == "+" {
        ("", "+")
    } else if let Some(head) = spec.strip_suffix('+') {
        (head.trim_end_matches('+'), "+")
    } else if let Some((h, k)) = spec.rsplit_once('+') {
        (h, k)
    } else {
        ("", spec)
    };
    let mut modifiers = 0u32;
    for m in mods_part.split('+').filter(|m| !m.is_empty()) {
        modifiers |= modifier_of(m).ok_or_else(|| {
            format!(
                "{} is not a modifier (Control, Alt, Shift, Meta)",
                clean_text(m, 24)
            )
        })?;
    }
    let typing = modifiers & (MOD_CTRL | MOD_ALT | MOD_META) == 0;
    if let Some((key, code, vk, text)) = named_key(key_part) {
        return Ok(KeySpec {
            key: key.to_string(),
            code: code.to_string(),
            vk,
            text: (typing && text.is_some()).then(|| text.unwrap_or_default().to_string()),
            modifiers,
        });
    }
    if let Some(n) = key_part
        .strip_prefix(['F', 'f'])
        .and_then(|n| n.parse::<usize>().ok())
        && (1..=12).contains(&n)
    {
        let key = FKEYS[n - 1];
        return Ok(KeySpec {
            key: key.to_string(),
            code: key.to_string(),
            vk: 111 + u32::try_from(n).unwrap_or(1),
            text: None,
            modifiers,
        });
    }
    let mut chars = key_part.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return Err(format!(
            "{} is not a key I know; use {KEY_NAMES}",
            clean_text(key_part, 24)
        ));
    };
    let shift = modifiers & MOD_SHIFT != 0;
    let (key_c, code, vk) = if c.is_ascii_alphabetic() {
        let up = c.to_ascii_uppercase();
        let shown = if shift { up } else { c.to_ascii_lowercase() };
        (shown, format!("Key{up}"), u32::from(up))
    } else if c.is_ascii_digit() {
        (c, format!("Digit{c}"), u32::from(c))
    } else if let Some((code, vk)) = punctuation(c) {
        (c, code.to_string(), vk)
    } else if c.is_control() || invisible(c) {
        return Err(format!("that is not a key I know; use {KEY_NAMES}"));
    } else {
        (c, String::new(), 0)
    };
    Ok(KeySpec {
        key: key_c.to_string(),
        code,
        vk,
        text: typing.then(|| key_c.to_string()),
        modifiers,
    })
}

/// The `Input.dispatchKeyEvent` calls of a press: key down (with its character when it types one), key up.
pub fn key_events(k: &KeySpec) -> Vec<Value> {
    let mut down = json!({
        "type": if k.text.is_some() { "keyDown" } else { "rawKeyDown" },
        "modifiers": k.modifiers,
        "key": k.key,
        "windowsVirtualKeyCode": k.vk,
        "nativeVirtualKeyCode": k.vk,
    });
    if !k.code.is_empty() {
        down["code"] = json!(k.code);
    }
    if let Some(t) = &k.text {
        down["text"] = json!(t);
        down["unmodifiedText"] = json!(t);
    }
    let mut up = json!({
        "type": "keyUp",
        "modifiers": k.modifiers,
        "key": k.key,
        "windowsVirtualKeyCode": k.vk,
        "nativeVirtualKeyCode": k.vk,
    });
    if !k.code.is_empty() {
        up["code"] = json!(k.code);
    }
    vec![down, up]
}

// ---- mouse -----------------------------------------------------------------------------------

/// Which mouse button a click uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl Button {
    pub fn parse(s: &str) -> Option<Button> {
        match s.to_ascii_lowercase().as_str() {
            "left" => Some(Button::Left),
            "right" => Some(Button::Right),
            "middle" => Some(Button::Middle),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Button::Left => "left",
            Button::Right => "right",
            Button::Middle => "middle",
        }
    }

    fn mask(self) -> u32 {
        match self {
            Button::Left => 1,
            Button::Right => 2,
            Button::Middle => 4,
        }
    }
}

/// The `Input.dispatchMouseEvent` calls of a click at a point: move, press, release (twice, with the click count
/// rising, for a double click).
pub fn click_events(x: f64, y: f64, button: Button, double: bool) -> Vec<Value> {
    let mut v = vec![json!({"type": "mouseMoved", "x": x, "y": y, "button": "none", "buttons": 0})];
    for count in 1..=(if double { 2 } else { 1 }) {
        v.push(json!({
            "type": "mousePressed", "x": x, "y": y, "button": button.name(),
            "buttons": button.mask(), "clickCount": count
        }));
        v.push(json!({
            "type": "mouseReleased", "x": x, "y": y, "button": button.name(),
            "buttons": 0, "clickCount": count
        }));
    }
    v
}

/// The wheel event of a scroll at a point (deltas in CSS pixels, down and right positive).
pub fn wheel_event(x: f64, y: f64, dx: f64, dy: f64) -> Value {
    json!({"type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy})
}

/// The check a click by ref makes before it presses, run on the element itself (`this`, resolved in the app's
/// isolated world) with the click's point as its two numbers. It answers `{ok: true}` when the click lands,
/// `{covered: true, tag, name}` when something else is on top, and null when it cannot say. Flare's check, as is.
pub const HIT_TEST_FN: &str = "function(x,y){var n=this,t=n.nodeType===1?n:n.parentElement||(n.parentNode&&n.parentNode.host);if(!t)return null;var w=t.ownerDocument.defaultView,r,i,hit,rs,inb=false;function deep(d){var h=d.elementFromPoint(x,y),s,e;while(h&&(s=h.shadowRoot)&&(e=s.elementFromPoint(x,y))&&e!==h)h=e;return h;}function up(e){return e.assignedSlot||e.parentNode||e.host||null;}function within(a,b){for(;a;a=up(a))if(a===b)return true;return false;}function lab(h){for(var e=h;e;e=up(e))if(e.localName==='label')return e.control===t;return false;}function cover(h){var k=h.localName||'';return{covered:true,tag:k,name:k==='html'||k==='body'?'':String(h.getAttribute('aria-label')||h.innerText||h.textContent||h.id||'').slice(0,200)};}if(!w||w!==w.parent)return null;rs=t.getClientRects();for(i=0;i<rs.length;i++){r=rs[i];if(x>=r.left-2&&x<=r.right+2&&y>=r.top-2&&y<=r.bottom+2)inb=true;}if(!inb)return null;hit=deep(t.ownerDocument);if(!hit)return null;if(within(hit,t)||lab(hit))return{ok:true};if(within(t,hit)&&hit.localName!=='html'&&hit.localName!=='body')return{ok:true};return cover(hit);}";

/// The longest piece of a covering element's text that is reported.
const COVER_NAME_MAX: usize = 60;

/// The `Runtime.callFunctionOn` parameters of [`HIT_TEST_FN`] on a resolved element. The script is fixed: the only
/// things that vary are the object and the two numbers.
pub fn hit_test_params(object_id: &str, x: f64, y: f64) -> Value {
    json!({
        "objectId": object_id,
        "functionDeclaration": HIT_TEST_FN,
        "arguments": [{"value": x}, {"value": y}],
        "returnByValue": true,
        "silent": true,
    })
}

/// What covers a click's target, out of the check's answer: the element's tag and a piece of its text (`div: Accept
/// all`), cleaned like every other text of the page. None when the click lands or the page could not say.
pub fn covered_by(answer: &Value) -> Option<String> {
    if answer.get("exceptionDetails").is_some() {
        return None;
    }
    let v = answer.pointer("/result/value")?;
    if v.get("covered").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let tag: String = v
        .get("tag")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(24)
        .collect();
    let tag = if tag.is_empty() {
        "element".to_string()
    } else {
        tag
    };
    let name = clean_text(
        v.get("name").and_then(Value::as_str).unwrap_or(""),
        COVER_NAME_MAX,
    );
    Some(if name.is_empty() {
        tag
    } else {
        format!("{tag}: {name}")
    })
}

/// Whether the check said the click lands (`{ok: true}`); null or an exception means it could not say.
pub fn hit_ok(answer: &Value) -> bool {
    answer.get("exceptionDetails").is_none()
        && answer.pointer("/result/value/ok").and_then(Value::as_bool) == Some(true)
}

/// The main frame's id out of `Page.getFrameTree`'s answer.
pub fn main_frame(tree: &Value) -> Option<String> {
    tree.pointer("/frameTree/frame/id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 200)
        .map(str::to_string)
}

/// The `Page.createIsolatedWorld` parameters of the app's world in the frame `frame`.
pub fn world_params(frame: &str) -> Value {
    json!({"frameId": frame, "worldName": WORLD, "grantUniveralAccess": false})
}

/// The context id out of `Page.createIsolatedWorld`'s answer.
pub fn world_context(answer: &Value) -> Option<i64> {
    answer.get("executionContextId").and_then(Value::as_i64)
}

// ---- wait ------------------------------------------------------------------------------------

/// What `wait` waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaitFor {
    /// Visible text anywhere on the page (case does not matter).
    Text(String),
    /// The page has loaded (`document.readyState` is `complete`).
    Load,
    /// A pause.
    Ms(u64),
}

/// A JSON string literal that is also a safe JavaScript string literal: the line and paragraph separators are written
/// as escapes too.
fn js_literal(s: &str) -> String {
    js_literal_of(&Value::from(s))
}

/// The same of any value.
pub fn js_literal_of(v: &Value) -> String {
    v.to_string()
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// The fixed template with the one place text goes (`@`), kept apart so a test can prove the rest.
pub const WAIT_TEXT_TEMPLATE: &str = "(function(t){var b=document.body;return !!b&&(b.innerText||'').toLowerCase().indexOf(t.toLowerCase())>=0;})(@)";
/// The load check: a fixed text.
pub const WAIT_LOAD: &str = "document.readyState==='complete'";

/// The script of one poll of a wait: a fixed template around ONE JSON string literal, or the fixed load check. There
/// is no way for the text to end the literal or add code. None for a pause.
pub fn wait_expression(w: &WaitFor) -> Option<String> {
    match w {
        WaitFor::Text(t) => Some(WAIT_TEXT_TEMPLATE.replace('@', &js_literal(t))),
        WaitFor::Load => Some(WAIT_LOAD.to_string()),
        WaitFor::Ms(_) => None,
    }
}

/// The `timeout_ms` of a wait, cut to [`WAIT_MAX_MS`] and defaulted.
pub fn wait_timeout(ms: Option<u64>) -> u64 {
    ms.unwrap_or(WAIT_DEFAULT_MS).min(WAIT_MAX_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, role: &str, name: &str, backend: i64, kids: &[&str]) -> Value {
        json!({
            "nodeId": id, "role": {"value": role}, "name": {"value": name},
            "backendDOMNodeId": backend, "childIds": kids
        })
    }

    #[test]
    fn the_snapshot_keeps_controls_and_text_in_order_and_hides_passwords() {
        let mut pw = node("4", "textbox", "Password", 14, &[]);
        pw["value"] = json!({"value": "hunter2"});
        pw["properties"] = json!([{"name": "protected", "value": {"value": true}}]);
        let mut q = node("3", "searchbox", "Search", 13, &[]);
        q["value"] = json!({"value": "charger"});
        let ax = json!({"nodes": [
            node("1", "RootWebArea", "Shop", 11, &["2", "3", "4", "5"]),
            node("2", "heading", "Welcome", 12, &["6"]),
            q,
            pw,
            node("5", "link", "USB-C charger 65 W", 15, &["7"]),
            node("6", "StaticText", "Welcome", 16, &[]),
            node("7", "StaticText", "USB-C charger 65 W", 17, &[]),
        ]});
        let (c, cut) = candidates(&ax);
        assert!(!cut);
        let names: Vec<(&str, &str)> = c
            .iter()
            .map(|c| (c.role.as_str(), c.name.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("heading", "Welcome"),
                ("searchbox", "Search"),
                ("textbox", "Password"),
                ("link", "USB-C charger 65 W")
            ]
        );
        assert_eq!(c[1].value, "charger");
        assert_eq!(c[2].value, "", "a password's value never leaves the page");
        // A tree with no `protected` and the value masked: not even its length is told.
        let mut real = node("2", "textbox", "Password", 22, &[]);
        real["value"] = json!({"value": "\u{2022}".repeat(7)});
        let ax = json!({"nodes": [node("1", "RootWebArea", "Shop", 21, &["2"]), real]});
        let (c, _) = candidates(&ax);
        assert_eq!(c[0].value, "");
        assert!(hit_ok(&json!({"result": {"value": {"ok": true}}})));
        assert!(!hit_ok(&json!({"result": {"value": null}})));
    }

    #[test]
    fn a_long_page_keeps_every_control_first() {
        let mut nodes = vec![
            json!({"nodeId": "r", "role": {"value": "RootWebArea"}, "backendDOMNodeId": 1, "childIds": (0..500).map(|i| i.to_string()).collect::<Vec<_>>()}),
        ];
        for i in 0..500 {
            let role = if i % 2 == 0 { "button" } else { "StaticText" };
            nodes.push(node(&i.to_string(), role, &format!("n{i}"), 100 + i, &[]));
        }
        let (c, cut) = candidates(&json!({"nodes": nodes}));
        assert!(cut);
        assert_eq!(c.len(), MAX_ELEMENTS);
        assert_eq!(c.iter().filter(|c| c.interactive).count(), 250);
    }

    #[test]
    fn a_click_by_text_finds_the_control_first() {
        let els = vec![
            json!({"ref": "e1", "role": "text", "name": "Search"}),
            json!({"ref": "e2", "role": "searchbox", "name": "Search products"}),
            json!({"ref": "e3", "role": "button", "name": "search"}),
            json!({"ref": "e4", "role": "link", "name": "USB-C Charger 65 W"}),
        ];
        assert_eq!(find_by_text(&els, "Search").as_deref(), Some("e3"));
        assert_eq!(find_by_text(&els, "usb-c  charger").as_deref(), Some("e4"));
        assert_eq!(find_by_text(&els, "products").as_deref(), Some("e2"));
        assert_eq!(find_by_text(&els, "nothing here"), None);
        assert_eq!(find_by_text(&els, "  "), None);
    }

    #[test]
    fn places_and_points() {
        let vp = viewport_of(&json!({"cssVisualViewport": {"clientWidth": 800, "clientHeight": 600, "pageX": 0, "pageY": 50}})).unwrap();
        assert_eq!(vp.page_y, 50.0);
        let q = json!({"quads": [[10, 10, 110, 10, 110, 30, 10, 30]]});
        assert_eq!(element_rect(&q), Some([10.0, 10.0, 100.0, 20.0]));
        assert_eq!(click_point(&q, &vp), Some((60.0, 20.0)));
        let off = json!({"quads": [[10, 700, 110, 700, 110, 720, 10, 720]]});
        assert_eq!(click_point(&off, &vp), None);
        assert!(viewport_of(&json!({})).is_none());
    }

    #[test]
    fn keys_parse() {
        let k = parse_key("Enter").unwrap();
        assert_eq!((k.vk, k.text.as_deref()), (13, Some("\r")));
        let k = parse_key("Control+a").unwrap();
        assert_eq!((k.modifiers, k.text.clone()), (2, None));
        assert_eq!(key_events(&k)[0]["type"], "rawKeyDown");
        assert_eq!(parse_key("Shift+Tab").unwrap().modifiers, 8);
        assert_eq!(parse_key("F5").unwrap().vk, 116);
        assert_eq!(parse_key("Control++").unwrap().key, "+");
        assert!(parse_key("Hyper+x").is_err());
        assert!(parse_key("\u{0007}").is_err());
        assert!(parse_key("").is_err());
    }

    #[test]
    fn clicks_and_wheels() {
        let ev = click_events(5.0, 6.0, Button::Left, true);
        assert_eq!(ev.len(), 5);
        assert_eq!(ev[3]["clickCount"], 2);
        assert_eq!(wheel_event(1.0, 2.0, 0.0, 300.0)["deltaY"], 300.0);
        assert_eq!(Button::parse("RIGHT"), Some(Button::Right));
    }

    #[test]
    fn covered_names_what_is_on_top_cleaned() {
        let a = json!({"result": {"value": {"covered": true, "tag": "div<x>", "name": "Accept\u{200B} all\ncookies"}}});
        assert_eq!(covered_by(&a).as_deref(), Some("divx: Accept all cookies"));
        assert_eq!(
            covered_by(&json!({"result": {"value": {"ok": true}}})),
            None
        );
        assert_eq!(covered_by(&json!({"exceptionDetails": {}})), None);
    }

    #[test]
    fn a_hostile_wait_text_stays_one_literal() {
        let t = "x'); alert(1); ('\u{2028}\"";
        let e = wait_expression(&WaitFor::Text(t.to_string())).unwrap();
        let (head, tail) = WAIT_TEXT_TEMPLATE.split_once('@').unwrap();
        assert!(e.starts_with(head) && e.ends_with(tail));
        let lit = &e[head.len()..e.len() - tail.len()];
        assert_eq!(serde_json::from_str::<String>(lit).unwrap(), t);
        assert!(!lit.contains('\u{2028}'));
        assert_eq!(wait_expression(&WaitFor::Load).as_deref(), Some(WAIT_LOAD));
        assert_eq!(wait_expression(&WaitFor::Ms(5)), None);
        assert_eq!(wait_timeout(Some(99_999)), WAIT_MAX_MS);
        assert_eq!(wait_timeout(None), WAIT_DEFAULT_MS);
    }

    #[test]
    fn the_world_is_the_apps_own() {
        assert_eq!(
            main_frame(&json!({"frameTree": {"frame": {"id": "F1"}}})).as_deref(),
            Some("F1")
        );
        assert_eq!(main_frame(&json!({})), None);
        assert_eq!(world_params("F1")["worldName"], WORLD);
        assert_eq!(world_context(&json!({"executionContextId": 7})), Some(7));
    }
}
