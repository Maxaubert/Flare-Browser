//! KeyEvent: one key as the window reports it, for `key_encode`. Keys are stringly like Prism Terminal's
//! termKeys.ts (`key`, `code` W3C names). Flare's host-key decision (agent new line, select all, the
//! prompt box) was cut: the app decides its own keys in `crates/fb/src/term.rs`.

/// One key press or release, as the window adapter reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub pressed: bool,
    pub key: String,
    pub code: String,
    pub text: Option<String>,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

impl KeyEvent {
    /// A key press with no text and no modifiers.
    pub fn new(key: &str, code: &str) -> Self {
        Self {
            pressed: true,
            key: key.to_string(),
            code: code.to_string(),
            text: None,
            ctrl: false,
            shift: false,
            alt: false,
            meta: false,
        }
    }
    pub fn ctrl(mut self) -> Self {
        self.ctrl = true;
        self
    }
    pub fn shift(mut self) -> Self {
        self.shift = true;
        self
    }
    pub fn alt(mut self) -> Self {
        self.alt = true;
        self
    }
    pub fn meta(mut self) -> Self {
        self.meta = true;
        self
    }
    pub fn text(mut self, t: &str) -> Self {
        self.text = Some(t.to_string());
        self
    }
    pub fn released(mut self) -> Self {
        self.pressed = false;
        self
    }
}
