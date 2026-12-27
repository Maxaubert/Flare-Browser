//! What a tool says and what the person answers, the same for every tool.

/// Something the tool said.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The tool is up: its id for this session (to resume it later) and the model it runs.
    Ready { session: String, model: String },
    /// The slash commands and skills it offers.
    Commands(Vec<Command>),
    /// It took the person's message with this id: what comes next answers it.
    Took(String),
    /// The next piece of the answer.
    Text(String),
    /// It began a step (reads a file, searches the web).
    Step { id: String, title: String },
    /// That step ended.
    StepDone { id: String, ok: bool },
    /// It asks the person, and waits.
    Ask(Ask),
    /// It no longer waits for the answer to the question with this id.
    AskGone(String),
    /// A turn ended.
    TurnEnd(End),
    /// The process ended. `error`: its last words, when it did not end well.
    Closed { error: Option<String> },
}

/// How a turn ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    Done,
    /// The person stopped it.
    Stopped,
    /// It failed, with what the tool says about it.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub name: String,
    pub about: String,
    /// What may stand behind it ("[file]"), empty for nothing.
    pub args: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub id: String,
    pub kind: AskKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AskKind {
    /// It wants to do something that its own settings do not allow by themselves.
    Permission {
        /// The tool's own name for it, whole ("Bash", "mcp__server__open_tab"): the title may not tell them apart.
        tool: String,
        /// "Write notes.txt", "Run a command". Never the tool's own description of what it does.
        title: String,
        /// All of what it would do, a name and a value each, the one that matters first. Never cut, and characters that
        /// do not show are written out. The page draws names apart from values: a value may hold line ends.
        detail: Vec<(String, String)>,
        /// What a yes for the rest of the chat would allow, a line each, to show beside that button. Empty: not offered.
        for_chat: Vec<String>,
    },
    Questions(Vec<Question>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub text: String,
    /// Each option: its label, and a line about it.
    pub options: Vec<(String, String)>,
    pub many: bool,
}

/// The person's answer to an [`Ask`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Allow,
    /// Yes, and the same for the rest of this chat. Never saved in the tool's settings.
    AllowForChat,
    Deny,
    /// For [`AskKind::Questions`]: an answer per question, in their order (several labels joined with ", ").
    Answers(Vec<String>),
}
