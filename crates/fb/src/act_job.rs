//! One action of the browsing helper on a page (plan PR 24) as a small state machine: snapshot, click, type, press,
//! scroll, wait. It never touches the browser. It says which DevTools Protocol calls to make ([`Out::Calls`]), is
//! told each answer ([`Job::on_reply`]) and the passing of time ([`Job::on_tick`]), and finishes with a result or an
//! error ([`Out::Done`]). The window owns the browser, the clock and the timers: nothing here waits.
//!
//! Copied from Flare's `flare-surfaces/src/agent_job.rs`, without the picture, the cursor's glide and `eval`. Two
//! changes: the wait's check and the click's hit test run in the app's own isolated world of the page
//! (`Page.createIsolatedWorld`), so the page's own scripts cannot change what they answer, and `type` can select the
//! old text first and press Enter after.
//!
//! Input is the browser's own (`Input.dispatchMouseEvent`, `Input.dispatchKeyEvent`, `Input.insertText`): the page
//! sees a person's clicks and keys. No script of a caller ever runs in a page.

use crate::agent_work::Who;
use std::collections::{HashMap, VecDeque};

use serde_json::{Value, json};

use crate::act_web::{
    self as web, Button, Candidate, Viewport, WaitFor, click_events, click_point, element_rect,
    key_events, viewport_of, wheel_event,
};

/// How long the pieces of a call may take before it is answered `timeout`.
pub const LOOK_BUDGET_MS: u64 = 20_000;
pub const ACT_BUDGET_MS: u64 = 12_000;
/// How often a wait looks again.
pub const POLL_MS: u64 = 250;
/// A wait's check is a script of its own; a page that cannot run it in this long counts as not yet.
const CHECK_TIMEOUT_MS: u64 = 2_000;

/// A DevTools Protocol call to make. Ids are unique across the window so a late answer for a finished job cannot be
/// mistaken for a new one's.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub id: u64,
    pub method: String,
    pub params: Value,
}

/// Why a call failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fail {
    BadParams,
    NotFound,
    Unavailable,
    Timeout,
    Internal,
    /// Something else is on top of what a click named: nothing was pressed.
    Covered,
}

#[derive(Clone, Debug, PartialEq)]
pub struct JobError {
    pub fail: Fail,
    pub message: String,
}

fn err<T>(fail: Fail, message: impl Into<String>) -> Result<T, JobError> {
    Err(JobError {
        fail,
        message: message.into(),
    })
}

/// What a click or scroll points at.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Ref(String),
    /// A point in CSS pixels from the page's top left corner as it is shown (the `rect`s of a snapshot).
    Point(f64, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Look,
    Click {
        target: Target,
        button: Button,
        double: bool,
    },
    Type {
        text: String,
        target: Option<String>,
        /// Select what the field holds first, so the text replaces it.
        clear: bool,
        /// Press Enter after the text.
        submit: bool,
    },
    Press {
        key: web::KeySpec,
    },
    Scroll {
        dx: f64,
        dy: f64,
        target: Option<String>,
    },
    Wait {
        what: WaitFor,
        timeout_ms: u64,
    },
}

impl Op {
    /// The method's name, for the log.
    pub fn name(&self) -> &'static str {
        match self {
            Op::Look => "snapshot",
            Op::Click { .. } => "click",
            Op::Type { .. } => "type",
            Op::Press { .. } => "press",
            Op::Scroll { .. } => "scroll",
            Op::Wait { .. } => "wait",
        }
    }
}

/// The element numbers of the last snapshot: `e1` is the browser's node number, until the next snapshot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RefMap(HashMap<String, i64>);

impl RefMap {
    pub fn get(&self, r: &str) -> Option<i64> {
        self.0.get(r).copied()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.len()
    }
}

/// Each agent's refs of a tab from the last snapshot it saw (two agents may work in one tab), with the document they were taken on
/// ([`crate::shell::PageState::doc_gen`]). Refs of another document are none: a page load ends them, and a new
/// renderer may give an old number to another element (review of PR 24, 2).
#[derive(Debug, Default)]
pub struct RefStore(HashMap<(Who, String), (u64, RefMap)>);

impl RefStore {
    /// The refs of a snapshot of the tab `tab`, taken on the document `doc`.
    pub fn put(&mut self, who: Who, tab: &str, doc: u64, refs: RefMap) {
        self.0.insert((who, tab.to_string()), (doc, refs));
    }

    /// The tab's refs, when its document is still `doc`; none otherwise.
    pub fn get(&self, who: Who, tab: &str, doc: u64) -> RefMap {
        match self.0.get(&(who, tab.to_string())) {
            Some((d, refs)) if *d == doc => refs.clone(),
            _ => RefMap::default(),
        }
    }

    /// The tab's refs end (it goes somewhere).
    pub fn drop_tab(&mut self, tab: &str) {
        self.0.retain(|(_, t), _| t != tab);
    }

    /// Only the tabs in `live` keep refs.
    pub fn keep(&mut self, live: &[String]) {
        self.0.retain(|(_, t), _| live.contains(t));
    }
}

/// What a job asks of the window next.
#[derive(Debug, PartialEq)]
pub enum Out {
    /// Nothing until the next answer or tick.
    Idle,
    Calls(Vec<Call>),
    Done(Result<Value, JobError>),
}

/// Hands out call ids.
pub struct Ids<'a>(pub &'a mut u64);

impl Ids<'_> {
    fn next(&mut self) -> u64 {
        *self.0 += 1;
        *self.0
    }
}

type Slot = (u64, Option<Result<Value, String>>);

enum Then {
    Click { button: Button, double: bool },
    Wheel { dx: f64, dy: f64 },
}

/// A click by ref on its way: where, and how, once the page has said it lands.
struct HeldClick {
    button: Button,
    double: bool,
    x: f64,
    y: f64,
}

/// What a wait's poll is waiting for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ask {
    /// `Page.getFrameTree`, for the main frame's id.
    Frame(u64),
    /// `Page.createIsolatedWorld`.
    World(u64),
    /// The check itself, in the world.
    Check(u64),
}

impl Ask {
    fn id(self) -> u64 {
        match self {
            Ask::Frame(id) | Ask::World(id) | Ask::Check(id) => id,
        }
    }
}

enum Stage {
    /// Layout metrics and the accessibility tree (and DOM.enable, whose answer does not matter).
    LookA { layout: Slot, ax: Slot, enable: u64 },
    /// The boxes of the chosen elements.
    LookB {
        vp: Viewport,
        cands: Vec<Candidate>,
        truncated: bool,
        boxes: Vec<Slot>,
    },
    /// Bring the element into view.
    PrepA {
        backend: i64,
        then: Then,
        enable: u64,
        scroll: u64,
        got: usize,
    },
    /// Where it is now.
    PrepB {
        backend: i64,
        then: Then,
        layout: Slot,
        quads: Slot,
    },
    /// Only the page's size: a wheel with nothing named (`at` None: in the middle), or a click by point.
    Metrics {
        then: Then,
        layout: Slot,
        at: Option<(f64, f64)>,
    },
    /// A click by ref: the main frame's id, for the app's world.
    HitFrame {
        id: u64,
        backend: i64,
        click: HeldClick,
    },
    /// A click by ref: the app's world in the page.
    HitWorld {
        id: u64,
        backend: i64,
        click: HeldClick,
    },
    /// A click by ref: the element as the app's world knows it, for the hit test.
    HitNode { id: u64, click: HeldClick },
    /// What is at the click's point, asked right before the press.
    HitCheck {
        id: u64,
        object: String,
        click: HeldClick,
    },
    /// Input events, one at a time.
    Seq {
        queue: VecDeque<(&'static str, Value)>,
        cur: u64,
        /// The event in flight: if it is a release and fails, the renderer still holds what it let go of.
        cur_call: Call,
        result: Value,
    },
    Focus {
        typing: Typing,
        enable: u64,
        focus: u64,
        got: usize,
    },
    Wait {
        what: WaitFor,
        end_ms: u64,
        next_ms: u64,
        in_flight: Option<Ask>,
        /// The app's world in the page, once made (a navigation ends it: the next poll makes another).
        world: Option<i64>,
        /// At least one check has been answered (a wait of zero still looks once).
        checked: bool,
    },
}

impl Stage {
    /// The stage waits for no answer with this id: it stays as it is. Only the stages whose answer is one call (or
    /// a fixed few) are told here; the stages that gather many answers (`LookB`, `PrepA`, `PrepB`, `Metrics`, `Focus`)
    /// and the wait's poll look at the id themselves (audit 2026-12-07, finding 9: one check in place of a copy per
    /// stage that rebuilt the stage to hand it back).
    fn ignores(&self, id: u64) -> bool {
        match self {
            Stage::LookA { layout, ax, enable } => id != layout.0 && id != ax.0 && id != *enable,
            Stage::HitFrame { id: want, .. }
            | Stage::HitWorld { id: want, .. }
            | Stage::HitNode { id: want, .. }
            | Stage::HitCheck { id: want, .. }
            | Stage::Seq { cur: want, .. } => id != *want,
            _ => false,
        }
    }
}

/// What `type` inserts, and how.
struct Typing {
    text: String,
    clear: bool,
    submit: bool,
}

pub struct Job {
    op: &'static str,
    stage: Option<Stage>,
    deadline_ms: u64,
    refs: Option<RefMap>,
    /// The releases of a press the job was cut short in (a timeout takes the stage before the window asks); see
    /// [`Job::release_calls`].
    release: Vec<Call>,
    /// A load wait may not end met: the window says the tab's navigation has not ended yet (see [`Job::hold`]).
    held: bool,
}

fn call(ids: &mut Ids<'_>, method: &str, params: Value) -> Call {
    Call {
        id: ids.next(),
        method: method.to_string(),
        params,
    }
}

fn slot(c: &Call) -> Slot {
    (c.id, None)
}

fn parse(reply: Result<String, String>) -> Result<Value, String> {
    match reply {
        Ok(s) if s.trim().is_empty() => Ok(json!({})),
        Ok(s) => {
            serde_json::from_str(&s).map_err(|e| format!("the browser's answer was not JSON: {e}"))
        }
        Err(e) => Err(e),
    }
}

fn r1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn done<T>(r: Result<Value, JobError>) -> (Option<T>, Out) {
    (None, Out::Done(r))
}

impl Job {
    fn new(op: &'static str, stage: Stage, deadline_ms: u64) -> Job {
        Job {
            op,
            stage: Some(stage),
            deadline_ms,
            refs: None,
            release: Vec::new(),
            held: false,
        }
    }

    pub fn op(&self) -> &'static str {
        self.op
    }

    /// The window's word on a load wait, before each answer and tick: `held` while the tab's own state says its
    /// navigation has not ended (it has not begun, or is under way). The page being left is `complete` too, so its
    /// own `readyState` alone cannot tell (review of PR 24, 1).
    pub fn hold(&mut self, held: bool) {
        self.held = held;
    }

    /// Whether this job is a load wait (the window holds it, see [`Job::hold`]).
    pub fn waits_for_load(&self) -> bool {
        matches!(
            self.stage,
            Some(Stage::Wait {
                what: WaitFor::Load,
                ..
            })
        )
    }

    /// Ends the job before its next input reaches the page (the page went behind a menu, or another tab came to
    /// the front). The answer: the calls that let go of what it pressed already. A press it had not sent yet is not
    /// let go of.
    pub fn cancel(&mut self, ids: &mut Ids<'_>) -> Vec<Call> {
        let mut out = std::mem::take(&mut self.release);
        match self.stage.take() {
            Some(Stage::Seq {
                queue, cur_call, ..
            }) => {
                let mut unsent = vec![cur_call.params];
                for (m, p) in queue {
                    if is_release(&p) {
                        match unsent.iter().position(|q| presses(q, &p)) {
                            Some(i) => {
                                unsent.remove(i);
                            }
                            None => out.push(call(ids, m, p)),
                        }
                    } else {
                        unsent.push(p);
                    }
                }
            }
            Some(Stage::HitCheck { object, .. }) => out.push(release_object(ids, &object)),
            _ => {}
        }
        out
    }

    /// The numbers a finished snapshot handed out; the window keeps them for the clicks that follow.
    pub fn take_refs(&mut self) -> Option<RefMap> {
        self.refs.take()
    }

    /// The calls that let go of what a job cut short had pressed: the mouse button or key whose release was still
    /// queued. The window sends them and waits for no answer.
    pub fn release_calls(&mut self, ids: &mut Ids<'_>) -> Vec<Call> {
        let mut out = std::mem::take(&mut self.release);
        if let Some(Stage::Seq { queue, .. }) = &self.stage {
            out.extend(releases_of(queue, ids));
        }
        out
    }

    /// Starts a job. `refs` are the numbers of the last snapshot; a ref that is not among them fails here.
    pub fn start(op: Op, refs: &RefMap, now_ms: u64, ids: &mut Ids<'_>) -> (Option<Job>, Out) {
        let name = op.name();
        let finish = |r: Result<Value, JobError>| (None, Out::Done(r));
        let backend_of = |r: &str| -> Result<i64, JobError> {
            refs.get(r).ok_or_else(|| JobError {
                fail: Fail::NotFound,
                message: format!(
                    "there is no element {}; refs last until the next snapshot or page load, so take one again",
                    crate::helper::clean_text(r, 16)
                ),
            })
        };
        let job = |stage: Stage, budget: u64, calls: Vec<Call>| {
            (
                Some(Job::new(name, stage, now_ms + budget)),
                Out::Calls(calls),
            )
        };
        match op {
            Op::Look => {
                let enable = call(ids, "DOM.enable", json!({}));
                let layout = call(ids, "Page.getLayoutMetrics", json!({}));
                let ax = call(ids, "Accessibility.getFullAXTree", json!({}));
                job(
                    Stage::LookA {
                        layout: slot(&layout),
                        ax: slot(&ax),
                        enable: enable.id,
                    },
                    LOOK_BUDGET_MS,
                    vec![enable, layout, ax],
                )
            }
            Op::Click {
                target: Target::Point(x, y),
                button,
                double,
            } => {
                if !(x.is_finite() && y.is_finite()) || x < 0.0 || y < 0.0 {
                    return finish(err(
                        Fail::BadParams,
                        "x and y are page pixels from the top left, zero or more",
                    ));
                }
                let layout = call(ids, "Page.getLayoutMetrics", json!({}));
                job(
                    Stage::Metrics {
                        then: Then::Click { button, double },
                        layout: slot(&layout),
                        at: Some((x, y)),
                    },
                    ACT_BUDGET_MS,
                    vec![layout],
                )
            }
            Op::Click {
                target: Target::Ref(r),
                button,
                double,
            } => match backend_of(&r) {
                Err(e) => finish(Err(e)),
                Ok(b) => prep_a(b, Then::Click { button, double }, now_ms, name, ids),
            },
            Op::Scroll { dx, dy, target } => {
                if !(dx.is_finite() && dy.is_finite()) {
                    return finish(err(Fail::BadParams, "dx and dy must be numbers"));
                }
                match target {
                    Some(r) => match backend_of(&r) {
                        Err(e) => finish(Err(e)),
                        Ok(b) => prep_a(b, Then::Wheel { dx, dy }, now_ms, name, ids),
                    },
                    None => {
                        let layout = call(ids, "Page.getLayoutMetrics", json!({}));
                        job(
                            Stage::Metrics {
                                then: Then::Wheel { dx, dy },
                                layout: slot(&layout),
                                at: None,
                            },
                            ACT_BUDGET_MS,
                            vec![layout],
                        )
                    }
                }
            }
            Op::Type {
                text,
                target,
                clear,
                submit,
            } => {
                let typing = Typing {
                    text,
                    clear,
                    submit,
                };
                match target {
                    Some(r) => match backend_of(&r) {
                        Err(e) => finish(Err(e)),
                        Ok(b) => {
                            let enable = call(ids, "DOM.enable", json!({}));
                            let focus = call(ids, "DOM.focus", json!({"backendNodeId": b}));
                            job(
                                Stage::Focus {
                                    typing,
                                    enable: enable.id,
                                    focus: focus.id,
                                    got: 0,
                                },
                                ACT_BUDGET_MS,
                                vec![enable, focus],
                            )
                        }
                    },
                    None => {
                        let (stage, first) = typing_seq(typing, ids);
                        job(stage, ACT_BUDGET_MS, vec![first])
                    }
                }
            }
            Op::Press { key } => {
                let (queue, first) = seq_of(key_events(&key), "Input.dispatchKeyEvent", ids);
                job(
                    Stage::Seq {
                        queue,
                        cur: first.id,
                        cur_call: first.clone(),
                        result: json!({"pressed": key.key}),
                    },
                    ACT_BUDGET_MS,
                    vec![first],
                )
            }
            Op::Wait { what, timeout_ms } => {
                let end = now_ms + timeout_ms;
                // The first check of a text is made at once (the text may be there already); a pause has none. A load
                // is first looked at a poll later: a click that loads a page has a moment to begin its navigation.
                let first = if what == WaitFor::Load {
                    now_ms + POLL_MS
                } else {
                    now_ms
                };
                let mut j = Job::new(
                    name,
                    Stage::Wait {
                        what,
                        end_ms: end,
                        next_ms: first,
                        in_flight: None,
                        world: None,
                        checked: false,
                    },
                    end + 5_000,
                );
                let out = j.on_tick(now_ms, ids);
                (Some(j), out)
            }
        }
    }

    /// Time has passed (and a wait may be due to look again).
    pub fn on_tick(&mut self, now_ms: u64, ids: &mut Ids<'_>) -> Out {
        if let Some(Stage::Wait {
            what,
            end_ms,
            next_ms,
            in_flight,
            world,
            checked,
        }) = self.stage.as_mut()
        {
            if matches!(what, WaitFor::Ms(_)) {
                if now_ms >= *end_ms {
                    self.stage = None;
                    return Out::Done(Ok(json!({"met": true})));
                }
                return Out::Idle;
            }
            if in_flight.is_none() && *checked && now_ms >= *end_ms {
                self.stage = None;
                return Out::Done(Ok(json!({"met": false})));
            }
            if in_flight.is_none() && now_ms >= *next_ms {
                *next_ms = now_ms + POLL_MS;
                let c = match world {
                    Some(ctx) => {
                        let c = check_call(ids, what, *ctx);
                        *in_flight = Some(Ask::Check(c.id));
                        c
                    }
                    None => {
                        let c = call(ids, "Page.getFrameTree", json!({}));
                        *in_flight = Some(Ask::Frame(c.id));
                        c
                    }
                };
                return Out::Calls(vec![c]);
            }
            // A check that never answers does not hold the wait past its end.
            if now_ms >= *end_ms + 3_000 {
                self.stage = None;
                return Out::Done(Ok(json!({"met": false})));
            }
            return Out::Idle;
        }
        if self.stage.is_some() && now_ms >= self.deadline_ms {
            match &self.stage {
                Some(Stage::Seq { queue, .. }) => self.release = releases_of(queue, ids),
                // The element the hit test holds in the app's world is let go of too.
                Some(Stage::HitCheck { object, .. }) => {
                    self.release = vec![release_object(ids, object)];
                }
                _ => {}
            }
            self.stage = None;
            return Out::Done(err(
                Fail::Timeout,
                "the page did not answer in time (is it still loading or hung?)",
            ));
        }
        Out::Idle
    }

    /// The browser answered call `id` (an answer for another job's call changes nothing).
    pub fn on_reply(
        &mut self,
        id: u64,
        reply: Result<String, String>,
        now_ms: u64,
        ids: &mut Ids<'_>,
    ) -> Out {
        let Some(stage) = self.stage.take() else {
            return Out::Idle;
        };
        // Another job's answer is not read at all.
        if stage.ignores(id) {
            self.stage = Some(stage);
            return Out::Idle;
        }
        let r = parse(reply);
        let (stage, out) = self.step(stage, id, r, now_ms, ids);
        match out {
            Out::Done(_) => self.stage = None,
            _ => self.stage = stage,
        }
        out
    }

    fn step(
        &mut self,
        stage: Stage,
        id: u64,
        r: Result<Value, String>,
        now_ms: u64,
        ids: &mut Ids<'_>,
    ) -> (Option<Stage>, Out) {
        match stage {
            Stage::LookA { layout, ax, enable } => {
                self.look_answered(layout, ax, enable, id, r, ids)
            }
            Stage::LookB {
                vp,
                cands,
                truncated,
                mut boxes,
            } => {
                if let Some(b) = boxes.iter_mut().find(|b| b.0 == id) {
                    b.1 = Some(r);
                }
                if boxes.iter().any(|b| b.1.is_none()) {
                    return (
                        Some(Stage::LookB {
                            vp,
                            cands,
                            truncated,
                            boxes,
                        }),
                        Out::Idle,
                    );
                }
                let result = self.finish_look(&vp, cands, truncated, &boxes);
                (None, Out::Done(Ok(result)))
            }
            Stage::PrepA {
                backend,
                then,
                enable,
                scroll,
                mut got,
            } => {
                // The answers of DOM.enable and of the scroll do not matter (a text node cannot be scrolled to, and
                // that is no reason to stop); both must be in before the position is asked.
                if id == enable || id == scroll {
                    got += 1;
                }
                if got < 2 {
                    return (
                        Some(Stage::PrepA {
                            backend,
                            then,
                            enable,
                            scroll,
                            got,
                        }),
                        Out::Idle,
                    );
                }
                let layout = call(ids, "Page.getLayoutMetrics", json!({}));
                let quads = call(
                    ids,
                    "DOM.getContentQuads",
                    json!({"backendNodeId": backend}),
                );
                (
                    Some(Stage::PrepB {
                        backend,
                        then,
                        layout: slot(&layout),
                        quads: slot(&quads),
                    }),
                    Out::Calls(vec![layout, quads]),
                )
            }
            Stage::PrepB {
                backend,
                then,
                mut layout,
                mut quads,
            } => {
                if id == layout.0 {
                    layout.1 = Some(r);
                } else if id == quads.0 {
                    quads.1 = Some(r);
                }
                let (Some(l), Some(q)) = (layout.1.clone(), quads.1.clone()) else {
                    return (
                        Some(Stage::PrepB {
                            backend,
                            then,
                            layout,
                            quads,
                        }),
                        Out::Idle,
                    );
                };
                let Some(vp) = l.ok().and_then(|v| viewport_of(&v)) else {
                    return done(err(Fail::Unavailable, "the page's size could not be read"));
                };
                let Some((x, y)) = q.ok().and_then(|q| click_point(&q, &vp)) else {
                    return done(err(
                        Fail::NotFound,
                        "that element is gone or has no place on the page; take a snapshot again",
                    ));
                };
                match then {
                    // A click by ref says what it means to hit, so the page is asked first, in the app's world.
                    Then::Click { button, double } => {
                        let c = call(ids, "Page.getFrameTree", json!({}));
                        (
                            Some(Stage::HitFrame {
                                id: c.id,
                                backend,
                                click: HeldClick {
                                    button,
                                    double,
                                    x,
                                    y,
                                },
                            }),
                            Out::Calls(vec![c]),
                        )
                    }
                    then => pointer_then(then, x, y, ids),
                }
            }
            Stage::HitFrame { backend, click, .. } => {
                // A page that cannot say is clicked as it always was.
                let Some(frame) = r.ok().as_ref().and_then(web::main_frame) else {
                    return self.press(click, None, ids);
                };
                let c = call(ids, "Page.createIsolatedWorld", web::world_params(&frame));
                (
                    Some(Stage::HitWorld {
                        id: c.id,
                        backend,
                        click,
                    }),
                    Out::Calls(vec![c]),
                )
            }
            Stage::HitWorld { backend, click, .. } => {
                let Some(ctx) = r.ok().as_ref().and_then(web::world_context) else {
                    return self.press(click, None, ids);
                };
                let c = call(
                    ids,
                    "DOM.resolveNode",
                    json!({"backendNodeId": backend, "executionContextId": ctx}),
                );
                (
                    Some(Stage::HitNode { id: c.id, click }),
                    Out::Calls(vec![c]),
                )
            }
            Stage::HitNode { click, .. } => {
                let object = r.ok().and_then(|v| {
                    v.pointer("/object/objectId")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
                let Some(object) = object else {
                    return self.press(click, None, ids);
                };
                let c = call(
                    ids,
                    "Runtime.callFunctionOn",
                    web::hit_test_params(&object, click.x, click.y),
                );
                (
                    Some(Stage::HitCheck {
                        id: c.id,
                        object,
                        click,
                    }),
                    Out::Calls(vec![c]),
                )
            }
            Stage::HitCheck { object, click, .. } => {
                let release = release_object(ids, &object);
                let answer = r.ok();
                if let Some(what) = answer.as_ref().and_then(web::covered_by) {
                    self.release.push(release);
                    return done(err(Fail::Covered, what));
                }
                // The check could not say (an element in a frame, a page that threw): the click goes, marked as such.
                let checked = answer.as_ref().is_some_and(web::hit_ok);
                let (stage, out) = self.press(click, Some(release), ids);
                (if checked { stage } else { unchecked(stage) }, out)
            }
            Stage::Metrics {
                then,
                mut layout,
                at,
            } => {
                if id == layout.0 {
                    layout.1 = Some(r);
                }
                let Some(res) = layout.1.clone() else {
                    return (Some(Stage::Metrics { then, layout, at }), Out::Idle);
                };
                let vp = res.ok().and_then(|v| viewport_of(&v));
                match at {
                    // A click by point goes where it was told.
                    Some((x, y)) => pointer_then(then, x, y, ids),
                    // A wheel with nothing named turns in the middle.
                    None => {
                        let Some(vp) = vp else {
                            return done(err(
                                Fail::Unavailable,
                                "the page's size could not be read",
                            ));
                        };
                        pointer_then(then, vp.w / 2.0, vp.h / 2.0, ids)
                    }
                }
            }
            Stage::Seq {
                queue,
                cur_call,
                result,
                ..
            } => self.seq_answered(queue, &cur_call, result, r, ids),
            Stage::Focus {
                typing,
                enable,
                focus,
                mut got,
            } => {
                if id == focus {
                    if let Err(e) = &r {
                        return done(err(
                            Fail::NotFound,
                            format!(
                                "that element could not be given the keyboard ({}); click it first or take a snapshot again",
                                crate::helper::clean_text(e, 200)
                            ),
                        ));
                    }
                    got += 1;
                } else if id == enable {
                    got += 1;
                }
                if got < 2 {
                    return (
                        Some(Stage::Focus {
                            typing,
                            enable,
                            focus,
                            got,
                        }),
                        Out::Idle,
                    );
                }
                let (stage, first) = typing_seq(typing, ids);
                (Some(stage), Out::Calls(vec![first]))
            }
            Stage::Wait {
                what,
                end_ms,
                next_ms,
                in_flight,
                world,
                checked,
            } => {
                let Some(ask) = in_flight.filter(|a| a.id() == id) else {
                    return (
                        Some(Stage::Wait {
                            what,
                            end_ms,
                            next_ms,
                            in_flight,
                            world,
                            checked,
                        }),
                        Out::Idle,
                    );
                };
                let wait = |in_flight, world, checked| Stage::Wait {
                    what: what.clone(),
                    end_ms,
                    next_ms,
                    in_flight,
                    world,
                    checked,
                };
                match ask {
                    // The frame, then the world, then the check, each at once.
                    Ask::Frame(_) => match r.ok().as_ref().and_then(web::main_frame) {
                        Some(frame) => {
                            let c =
                                call(ids, "Page.createIsolatedWorld", web::world_params(&frame));
                            (
                                Some(wait(Some(Ask::World(c.id)), None, checked)),
                                Out::Calls(vec![c]),
                            )
                        }
                        None => (Some(wait(None, None, checked)), Out::Idle),
                    },
                    Ask::World(_) => match r.ok().as_ref().and_then(web::world_context) {
                        Some(ctx) => {
                            let c = check_call(ids, &what, ctx);
                            (
                                Some(wait(Some(Ask::Check(c.id)), Some(ctx), checked)),
                                Out::Calls(vec![c]),
                            )
                        }
                        None => (Some(wait(None, None, checked)), Out::Idle),
                    },
                    Ask::Check(_) => {
                        let v = match r {
                            Ok(v) if v.get("exceptionDetails").is_none() => v,
                            // The world went with a navigation: the next poll makes another.
                            _ => return (Some(wait(None, None, true)), Out::Idle),
                        };
                        let met = v
                            .pointer("/result/value")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        // A load wait the window holds is not met yet: the document that is complete may be the one
                        // being left.
                        let held = self.held && what == WaitFor::Load;
                        if met && !held {
                            return (None, Out::Done(Ok(json!({"met": true}))));
                        }
                        let _ = now_ms;
                        (Some(wait(None, world, true)), Out::Idle)
                    }
                }
            }
        }
    }

    /// A snapshot's first answers (the layout and the accessibility tree; DOM.enable's does not matter): once both
    /// are in, the boxes of the chosen elements are asked for (finding 9: moved out of `step` as it was).
    fn look_answered(
        &mut self,
        mut layout: Slot,
        mut ax: Slot,
        enable: u64,
        id: u64,
        r: Result<Value, String>,
        ids: &mut Ids<'_>,
    ) -> (Option<Stage>, Out) {
        if id == layout.0 {
            layout.1 = Some(r);
        } else if id == ax.0 {
            ax.1 = Some(r);
        }
        if layout.1.is_none() || ax.1.is_none() {
            return (Some(Stage::LookA { layout, ax, enable }), Out::Idle);
        }
        // Moved out, never copied: the accessibility tree of a heavy page is many megabytes, on the UI thread
        // (audit 2026-12-13, 4).
        let (Some(l), Some(a)) = (layout.1.take(), ax.1.take()) else {
            return done(err(Fail::Internal, "the snapshot's answers went missing"));
        };
        let Some(vp) = l.ok().and_then(|v| viewport_of(&v)) else {
            return done(err(
                Fail::Unavailable,
                "the page's size could not be read; is a page open and loaded?",
            ));
        };
        let tree = match a {
            Ok(v) => v,
            Err(e) => {
                return done(err(
                    Fail::Unavailable,
                    format!(
                        "the page could not be read: {}",
                        crate::helper::clean_text(&e, 200)
                    ),
                ));
            }
        };
        let (cands, truncated) = web::candidates(&tree);
        let mut calls = Vec::with_capacity(cands.len());
        let mut boxes = Vec::with_capacity(cands.len());
        for c in &cands {
            let q = call(
                ids,
                "DOM.getContentQuads",
                json!({"backendNodeId": c.backend_id}),
            );
            boxes.push(slot(&q));
            calls.push(q);
        }
        if calls.is_empty() {
            let result = self.finish_look(&vp, Vec::new(), truncated, &[]);
            return (None, Out::Done(Ok(result)));
        }
        (
            Some(Stage::LookB {
                vp,
                cands,
                truncated,
                boxes,
            }),
            Out::Calls(calls),
        )
    }

    /// The input event in flight (`cur_call`) was answered: the next one goes, or the sequence is done. A refused
    /// one ends it, and what it pressed is let go of (finding 9: moved out of `step` as it was).
    fn seq_answered(
        &mut self,
        mut queue: VecDeque<(&'static str, Value)>,
        cur_call: &Call,
        result: Value,
        r: Result<Value, String>,
        ids: &mut Ids<'_>,
    ) -> (Option<Stage>, Out) {
        if let Err(e) = r {
            // What the sequence pressed is let go of all the same: the releases still queued, and the one that just
            // failed (a press went out, its release did not).
            self.release = releases_of(&queue, ids);
            if is_release(&cur_call.params) {
                self.release
                    .insert(0, call(ids, &cur_call.method, cur_call.params.clone()));
            }
            return done(err(
                Fail::Internal,
                format!(
                    "the page refused the input: {}",
                    crate::helper::clean_text(&e, 200)
                ),
            ));
        }
        match queue.pop_front() {
            Some((method, params)) => {
                let c = call(ids, method, params);
                (
                    Some(Stage::Seq {
                        queue,
                        cur: c.id,
                        cur_call: c.clone(),
                        result,
                    }),
                    Out::Calls(vec![c]),
                )
            }
            None => (None, Out::Done(Ok(result))),
        }
    }

    /// The events of a click by ref the page has let through. `release` lets go of the element the hit test held,
    /// and goes out with the first event.
    fn press(
        &mut self,
        click: HeldClick,
        release: Option<Call>,
        ids: &mut Ids<'_>,
    ) -> (Option<Stage>, Out) {
        let then = Then::Click {
            button: click.button,
            double: click.double,
        };
        let (stage, out) = pointer_then(then, click.x, click.y, ids);
        match (out, release) {
            (Out::Calls(calls), Some(r)) => {
                let mut all = vec![r];
                all.extend(calls);
                (stage, Out::Calls(all))
            }
            // No element was resolved to check: the click is not checked.
            (out, None) => (unchecked(stage), out),
            (out, Some(_)) => (stage, out),
        }
    }

    fn finish_look(
        &mut self,
        vp: &Viewport,
        cands: Vec<Candidate>,
        truncated: bool,
        boxes: &[Slot],
    ) -> Value {
        let mut refs = HashMap::new();
        let mut elements = Vec::new();
        for (c, b) in cands.into_iter().zip(boxes) {
            let rect =
                b.1.as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .and_then(element_rect);
            let Some(rect) = rect else { continue };
            let n = elements.len() + 1;
            let r = format!("e{n}");
            refs.insert(r.clone(), c.backend_id);
            let offscreen = rect[0] + rect[2] <= 0.0
                || rect[1] + rect[3] <= 0.0
                || rect[0] >= vp.w
                || rect[1] >= vp.h;
            let mut e = json!({
                "ref": r,
                "role": c.role,
                "name": c.name,
                "rect": [r1(rect[0]), r1(rect[1]), r1(rect[2]), r1(rect[3])],
            });
            if !c.value.is_empty() {
                e["value"] = json!(c.value);
            }
            if !c.states.is_empty() {
                e["state"] = json!(c.states);
            }
            if let Some(l) = c.level {
                e["level"] = json!(l);
            }
            if let Some(h) = c.href {
                e["href"] = json!(h);
            }
            if offscreen {
                e["offscreen"] = json!(true);
            }
            elements.push(e);
        }
        self.refs = Some(RefMap(refs));
        json!({
            "viewport": {"width": r1(vp.w), "height": r1(vp.h), "scroll": [r1(vp.page_x), r1(vp.page_y)]},
            "elements": elements,
            "truncated": truncated,
        })
    }
}

/// Marks a click by ref whose hit test did not run or could not say: its answer says so (review of PR 24, 10).
fn unchecked(stage: Option<Stage>) -> Option<Stage> {
    match stage {
        Some(Stage::Seq {
            queue,
            cur,
            cur_call,
            mut result,
        }) => {
            result["unchecked"] = json!(true);
            Some(Stage::Seq {
                queue,
                cur,
                cur_call,
                result,
            })
        }
        other => other,
    }
}

/// The events of a click or a wheel at (x, y).
fn pointer_then(then: Then, x: f64, y: f64, ids: &mut Ids<'_>) -> (Option<Stage>, Out) {
    let (events, result) = match then {
        Then::Click { button, double } => (
            click_events(x, y, button, double),
            json!({"clicked": {"x": r1(x), "y": r1(y)}}),
        ),
        Then::Wheel { dx, dy } => (
            vec![
                json!({"type": "mouseMoved", "x": x, "y": y, "button": "none", "buttons": 0}),
                wheel_event(x, y, dx, dy),
            ],
            json!({"scrolled": {"x": r1(x), "y": r1(y)}}),
        ),
    };
    let (queue, first) = seq_of(events, "Input.dispatchMouseEvent", ids);
    (
        Some(Stage::Seq {
            queue,
            cur: first.id,
            cur_call: first.clone(),
            result,
        }),
        Out::Calls(vec![first]),
    )
}

/// The calls of `type` for the element that has the keyboard: Control+A first when the old text goes, the text, and
/// Enter after when it submits.
fn typing_seq(t: Typing, ids: &mut Ids<'_>) -> (Stage, Call) {
    let n = t.text.chars().count();
    let mut events: Vec<(&'static str, Value)> = Vec::new();
    if t.clear {
        let select_all = web::KeySpec {
            key: "a".into(),
            code: "KeyA".into(),
            vk: 65,
            text: None,
            modifiers: 2,
        };
        let mut keys = key_events(&select_all);
        // The editing command too: the key alone selects nothing where the platform has no such shortcut.
        keys[0]["commands"] = json!(["selectAll"]);
        events.extend(keys.into_iter().map(|k| ("Input.dispatchKeyEvent", k)));
        if t.text.is_empty() {
            let del = web::parse_key("Delete").unwrap_or(select_all);
            events.extend(
                key_events(&del)
                    .into_iter()
                    .map(|k| ("Input.dispatchKeyEvent", k)),
            );
        }
    }
    if !t.text.is_empty() {
        events.push(("Input.insertText", json!({"text": t.text})));
    }
    if t.submit
        && let Ok(enter) = web::parse_key("Enter")
    {
        events.extend(
            key_events(&enter)
                .into_iter()
                .map(|k| ("Input.dispatchKeyEvent", k)),
        );
    }
    let mut queue: VecDeque<(&'static str, Value)> = events.into();
    let (method, params) = queue
        .pop_front()
        .unwrap_or(("Input.insertText", json!({"text": ""})));
    let first = call(ids, method, params);
    (
        Stage::Seq {
            queue,
            cur: first.id,
            cur_call: first.clone(),
            result: json!({"typed": n, "cleared": t.clear, "submitted": t.submit}),
        },
        first,
    )
}

/// One poll of a wait: the fixed check in the app's world `ctx`.
fn check_call(ids: &mut Ids<'_>, what: &WaitFor, ctx: i64) -> Call {
    call(
        ids,
        "Runtime.evaluate",
        json!({
            "expression": web::wait_expression(what).unwrap_or_default(),
            "contextId": ctx,
            "returnByValue": true,
            "timeout": CHECK_TIMEOUT_MS,
        }),
    )
}

fn prep_a(
    backend: i64,
    then: Then,
    now_ms: u64,
    name: &'static str,
    ids: &mut Ids<'_>,
) -> (Option<Job>, Out) {
    let enable = call(ids, "DOM.enable", json!({}));
    let scroll = call(
        ids,
        "DOM.scrollIntoViewIfNeeded",
        json!({"backendNodeId": backend}),
    );
    (
        Some(Job::new(
            name,
            Stage::PrepA {
                backend,
                then,
                enable: enable.id,
                scroll: scroll.id,
                got: 0,
            },
            now_ms + ACT_BUDGET_MS,
        )),
        Out::Calls(vec![enable, scroll]),
    )
}

/// The events of a sequence: the first call, and the rest queued.
fn seq_of(
    events: Vec<Value>,
    method: &'static str,
    ids: &mut Ids<'_>,
) -> (VecDeque<(&'static str, Value)>, Call) {
    let mut it = events.into_iter();
    let first = call(ids, method, it.next().unwrap_or_else(|| json!({})));
    let queue = it.map(|p| (method, p)).collect();
    (queue, first)
}

/// Is this input event a release (a mouse button up, a key up)?
fn is_release(p: &Value) -> bool {
    matches!(
        p.get("type").and_then(Value::as_str),
        Some("mouseReleased" | "keyUp")
    )
}

/// Is `p` the press that the release `r` lets go of (the same mouse button, the same key)?
fn presses(p: &Value, r: &Value) -> bool {
    let kind = p.get("type").and_then(Value::as_str);
    match r.get("type").and_then(Value::as_str) {
        Some("mouseReleased") => kind == Some("mousePressed") && p.get("button") == r.get("button"),
        Some("keyUp") => {
            matches!(kind, Some("keyDown" | "rawKeyDown"))
                && p.get("windowsVirtualKeyCode") == r.get("windowsVirtualKeyCode")
        }
        _ => false,
    }
}

/// The call that lets go of the element the hit test held in the app's world.
fn release_object(ids: &mut Ids<'_>, object: &str) -> Call {
    call(ids, "Runtime.releaseObject", json!({"objectId": object}))
}

/// The release events left in a queue of input (a mouse button up, a key up), as calls.
fn releases_of(queue: &VecDeque<(&'static str, Value)>, ids: &mut Ids<'_>) -> Vec<Call> {
    queue
        .iter()
        .filter(|(_, p)| is_release(p))
        .map(|(m, p)| call(ids, m, p.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays the browser for a job: answers each call from `respond` in the order sent, the clock stepping, until
    /// the job is done.
    struct Rig {
        ids: u64,
        now: u64,
        log: Vec<(String, Value)>,
        /// Before each real answer, an answer for a call the job never made is handed in first: it must leave
        /// the job where it was (finding 9's one check for every stage).
        stray: bool,
    }

    impl Rig {
        fn new() -> Self {
            Rig {
                ids: 0,
                now: 1_000,
                log: Vec::new(),
                stray: false,
            }
        }

        fn run(
            &mut self,
            op: Op,
            refs: &RefMap,
            mut respond: impl FnMut(&str, &Value) -> Result<String, String>,
        ) -> (Result<Value, JobError>, Option<RefMap>) {
            let (job, mut out) = Job::start(op, refs, self.now, &mut Ids(&mut self.ids));
            let mut job = job;
            let mut guard = 0;
            loop {
                guard += 1;
                assert!(guard < 5_000, "the job never finished");
                match out {
                    Out::Done(r) => {
                        let refs = job.as_mut().and_then(Job::take_refs);
                        return (r, refs);
                    }
                    Out::Idle => {
                        self.now += POLL_MS;
                        out = job
                            .as_mut()
                            .expect("an idle job exists")
                            .on_tick(self.now, &mut Ids(&mut self.ids));
                    }
                    Out::Calls(calls) => {
                        let mut next = Out::Idle;
                        for c in calls {
                            self.log.push((c.method.clone(), c.params.clone()));
                            let reply = respond(&c.method, &c.params);
                            self.now += 3;
                            if self.stray {
                                let o = job.as_mut().expect("calls need a job").on_reply(
                                    u64::MAX - 7,
                                    Ok("{}".into()),
                                    self.now,
                                    &mut Ids(&mut self.ids),
                                );
                                assert_eq!(
                                    o,
                                    Out::Idle,
                                    "a stray answer to {} moved the job",
                                    c.method
                                );
                            }
                            let o = job.as_mut().expect("calls need a job").on_reply(
                                c.id,
                                reply,
                                self.now,
                                &mut Ids(&mut self.ids),
                            );
                            match o {
                                Out::Idle => {}
                                other => next = other,
                            }
                        }
                        out = next;
                    }
                }
            }
        }

        fn methods(&self) -> Vec<&str> {
            self.log.iter().map(|(m, _)| m.as_str()).collect()
        }
    }

    fn metrics(w: f64, h: f64) -> String {
        json!({"cssVisualViewport": {"pageX": 0, "pageY": 0, "clientWidth": w, "clientHeight": h}})
            .to_string()
    }

    fn quad(x: f64, y: f64, w: f64, h: f64) -> String {
        json!({"quads": [[x, y, x + w, y, x + w, y + h, x, y + h]]}).to_string()
    }

    fn page_ax() -> String {
        json!({"nodes": [
            {"nodeId": "1", "role": {"value": "RootWebArea"}, "name": {"value": "Shop"}, "backendDOMNodeId": 1, "childIds": ["2", "3", "4"]},
            {"nodeId": "2", "role": {"value": "searchbox"}, "name": {"value": "Search"}, "backendDOMNodeId": 20, "childIds": []},
            {"nodeId": "3", "role": {"value": "button"}, "name": {"value": "Go"}, "backendDOMNodeId": 30, "childIds": []},
            {"nodeId": "4", "role": {"value": "button"}, "name": {"value": "Hidden"}, "backendDOMNodeId": 40, "childIds": []}
        ]})
        .to_string()
    }

    /// The browser of a small page: every call answered as a real one would.
    fn browser(method: &str, params: &Value) -> Result<String, String> {
        Ok(match method {
            "Page.getLayoutMetrics" => metrics(800.0, 600.0),
            "Accessibility.getFullAXTree" => page_ax(),
            "DOM.getContentQuads" => match params["backendNodeId"].as_i64() {
                Some(20) => quad(10.0, 10.0, 200.0, 20.0),
                Some(30) => quad(220.0, 10.0, 40.0, 20.0),
                _ => json!({"quads": []}).to_string(),
            },
            "Page.getFrameTree" => json!({"frameTree": {"frame": {"id": "F1"}}}).to_string(),
            "Page.createIsolatedWorld" => json!({"executionContextId": 77}).to_string(),
            "DOM.resolveNode" => json!({"object": {"objectId": "o1"}}).to_string(),
            "Runtime.callFunctionOn" => json!({"result": {"value": {"ok": true}}}).to_string(),
            _ => "{}".to_string(),
        })
    }

    fn snapshot(rig: &mut Rig) -> (Value, RefMap) {
        let (r, refs) = rig.run(Op::Look, &RefMap::default(), browser);
        (r.unwrap(), refs.unwrap())
    }

    #[test]
    fn a_snapshot_numbers_what_has_a_box() {
        let mut rig = Rig::new();
        let (v, refs) = snapshot(&mut rig);
        let els = v["elements"].as_array().unwrap();
        assert_eq!(els.len(), 2, "{v}");
        assert_eq!(els[0]["ref"], "e1");
        assert_eq!(els[0]["role"], "searchbox");
        assert_eq!(els[1]["name"], "Go");
        assert_eq!(refs.get("e2"), Some(30));
        assert_eq!(refs.len(), 2);
        assert!(
            !rig.methods().contains(&"Runtime.evaluate"),
            "no script runs"
        );
    }

    #[test]
    fn a_click_by_ref_scrolls_checks_in_the_apps_world_and_presses() {
        let mut rig = Rig::new();
        let (_, refs) = snapshot(&mut rig);
        rig.log.clear();
        let (r, _) = rig.run(
            Op::Click {
                target: Target::Ref("e2".into()),
                button: Button::Left,
                double: false,
            },
            &refs,
            browser,
        );
        assert_eq!(r.unwrap()["clicked"]["x"], 240.0);
        let m = rig.methods();
        assert_eq!(
            m,
            [
                "DOM.enable",
                "DOM.scrollIntoViewIfNeeded",
                "Page.getLayoutMetrics",
                "DOM.getContentQuads",
                "Page.getFrameTree",
                "Page.createIsolatedWorld",
                "DOM.resolveNode",
                "Runtime.callFunctionOn",
                "Runtime.releaseObject",
                "Input.dispatchMouseEvent",
                "Input.dispatchMouseEvent",
                "Input.dispatchMouseEvent",
            ]
        );
        let resolve = &rig.log[6].1;
        assert_eq!(
            resolve["executionContextId"], 77,
            "resolved in the app's world"
        );
        assert_eq!(rig.log[5].1["worldName"], web::WORLD);
    }

    #[test]
    fn a_covered_click_presses_nothing() {
        let mut rig = Rig::new();
        let (_, refs) = snapshot(&mut rig);
        let (r, _) = rig.run(
            Op::Click {
                target: Target::Ref("e1".into()),
                button: Button::Left,
                double: false,
            },
            &refs,
            |m, p| {
                if m == "Runtime.callFunctionOn" {
                    return Ok(json!({"result": {"value": {"covered": true, "tag": "div", "name": "Cookies"}}}).to_string());
                }
                browser(m, p)
            },
        );
        let e = r.unwrap_err();
        assert_eq!(e.fail, Fail::Covered);
        assert_eq!(e.message, "div: Cookies");
        assert!(!rig.methods().contains(&"Input.dispatchMouseEvent"));
    }

    #[test]
    fn a_page_without_a_world_is_clicked_as_before() {
        let mut rig = Rig::new();
        let (_, refs) = snapshot(&mut rig);
        let (r, _) = rig.run(
            Op::Click {
                target: Target::Ref("e1".into()),
                button: Button::Left,
                double: false,
            },
            &refs,
            |m, p| {
                if m == "Page.createIsolatedWorld" {
                    return Err("no".into());
                }
                browser(m, p)
            },
        );
        assert!(r.is_ok());
        assert!(rig.methods().contains(&"Input.dispatchMouseEvent"));
    }

    #[test]
    fn a_stale_ref_sends_nothing() {
        let mut rig = Rig::new();
        let (r, _) = rig.run(
            Op::Click {
                target: Target::Ref("e9".into()),
                button: Button::Left,
                double: false,
            },
            &RefMap::default(),
            browser,
        );
        assert_eq!(r.unwrap_err().fail, Fail::NotFound);
        assert!(rig.log.is_empty());
    }

    #[test]
    fn typing_focuses_clears_types_and_submits() {
        let mut rig = Rig::new();
        let (_, refs) = snapshot(&mut rig);
        rig.log.clear();
        let (r, _) = rig.run(
            Op::Type {
                text: "charger".into(),
                target: Some("e1".into()),
                clear: true,
                submit: true,
            },
            &refs,
            browser,
        );
        let v = r.unwrap();
        assert_eq!(v["typed"], 7);
        assert_eq!(v["submitted"], true);
        let m = rig.methods();
        assert_eq!(m[1], "DOM.focus");
        assert_eq!(rig.log[1].1["backendNodeId"], 20);
        assert_eq!(rig.log[2].1["commands"][0], "selectAll");
        assert_eq!(m[4], "Input.insertText");
        assert_eq!(rig.log[4].1["text"], "charger");
        assert_eq!(rig.log[5].1["key"], "Enter");
        assert_eq!(rig.log[6].1["type"], "keyUp");
    }

    #[test]
    fn typing_where_the_keyboard_is_sends_only_the_text() {
        let mut rig = Rig::new();
        let (r, _) = rig.run(
            Op::Type {
                text: "hi".into(),
                target: None,
                clear: false,
                submit: false,
            },
            &RefMap::default(),
            browser,
        );
        assert!(r.is_ok());
        assert_eq!(rig.methods(), ["Input.insertText"]);
    }

    #[test]
    fn a_key_goes_down_then_up() {
        let mut rig = Rig::new();
        let key = web::parse_key("Enter").unwrap();
        let (r, _) = rig.run(Op::Press { key }, &RefMap::default(), browser);
        assert_eq!(r.unwrap()["pressed"], "Enter");
        assert_eq!(rig.log[0].1["type"], "keyDown");
        assert_eq!(rig.log[1].1["type"], "keyUp");
    }

    #[test]
    fn a_rejected_press_lets_go() {
        let mut rig = Rig::new();
        let (job, out) = Job::start(
            Op::Click {
                target: Target::Point(5.0, 5.0),
                button: Button::Left,
                double: false,
            },
            &RefMap::default(),
            0,
            &mut Ids(&mut rig.ids),
        );
        let mut job = job.unwrap();
        let Out::Calls(c) = out else { panic!() };
        let Out::Calls(c) = job.on_reply(
            c[0].id,
            Ok(metrics(800.0, 600.0)),
            1,
            &mut Ids(&mut rig.ids),
        ) else {
            panic!()
        };
        // The move goes through, the press too; then time runs out with the release still queued.
        let Out::Calls(c) = job.on_reply(c[0].id, Ok("{}".into()), 2, &mut Ids(&mut rig.ids))
        else {
            panic!()
        };
        assert_eq!(c[0].params["type"], "mousePressed");
        let out = job.on_tick(ACT_BUDGET_MS + 10, &mut Ids(&mut rig.ids));
        assert!(matches!(
            out,
            Out::Done(Err(JobError {
                fail: Fail::Timeout,
                ..
            }))
        ));
        let rel = job.release_calls(&mut Ids(&mut rig.ids));
        assert_eq!(rel.len(), 1);
        assert_eq!(rel[0].params["type"], "mouseReleased");
    }

    #[test]
    fn scrolling_with_nothing_named_wheels_in_the_middle() {
        let mut rig = Rig::new();
        let (r, _) = rig.run(
            Op::Scroll {
                dx: 0.0,
                dy: 400.0,
                target: None,
            },
            &RefMap::default(),
            browser,
        );
        assert_eq!(r.unwrap()["scrolled"]["y"], 300.0);
        assert_eq!(rig.log.last().unwrap().1["deltaY"], 400.0);
    }

    #[test]
    fn a_wait_polls_in_the_apps_world_until_the_text_is_there() {
        let mut rig = Rig::new();
        let mut polls = 0;
        let (r, _) = rig.run(
            Op::Wait {
                what: WaitFor::Text("Results".into()),
                timeout_ms: 5_000,
            },
            &RefMap::default(),
            |m, p| {
                if m == "Runtime.evaluate" {
                    assert_eq!(p["contextId"], 77);
                    polls += 1;
                    return Ok(json!({"result": {"value": polls >= 3}}).to_string());
                }
                browser(m, p)
            },
        );
        assert_eq!(r.unwrap()["met"], true);
        // The world is made once while it lasts.
        let worlds = rig
            .methods()
            .iter()
            .filter(|m| **m == "Page.createIsolatedWorld")
            .count();
        assert_eq!(worlds, 1);
    }

    #[test]
    fn a_world_that_went_is_made_again() {
        let mut rig = Rig::new();
        let mut polls = 0;
        let (r, _) = rig.run(
            Op::Wait {
                what: WaitFor::Load,
                timeout_ms: 5_000,
            },
            &RefMap::default(),
            |m, p| {
                if m == "Runtime.evaluate" {
                    polls += 1;
                    if polls == 1 {
                        return Err("Cannot find context with specified id".into());
                    }
                    return Ok(json!({"result": {"value": true}}).to_string());
                }
                browser(m, p)
            },
        );
        assert_eq!(r.unwrap()["met"], true);
        let worlds = rig
            .methods()
            .iter()
            .filter(|m| **m == "Page.createIsolatedWorld")
            .count();
        assert_eq!(worlds, 2);
    }

    #[test]
    fn a_wait_that_never_comes_true_ends_unmet() {
        let mut rig = Rig::new();
        let (r, _) = rig.run(
            Op::Wait {
                what: WaitFor::Text("never".into()),
                timeout_ms: 1_000,
            },
            &RefMap::default(),
            |m, p| {
                if m == "Runtime.evaluate" {
                    return Ok(json!({"result": {"value": false}}).to_string());
                }
                browser(m, p)
            },
        );
        assert_eq!(r.unwrap()["met"], false);
    }

    #[test]
    fn a_pause_asks_the_page_nothing() {
        let mut rig = Rig::new();
        let (r, _) = rig.run(
            Op::Wait {
                what: WaitFor::Ms(600),
                timeout_ms: 600,
            },
            &RefMap::default(),
            browser,
        );
        assert_eq!(r.unwrap()["met"], true);
        assert!(rig.log.is_empty());
    }

    #[test]
    fn answers_for_other_calls_are_ignored() {
        let mut ids = 0;
        let (job, _) = Job::start(Op::Look, &RefMap::default(), 0, &mut Ids(&mut ids));
        let mut job = job.unwrap();
        assert_eq!(
            job.on_reply(9_999, Ok("{}".into()), 1, &mut Ids(&mut ids)),
            Out::Idle
        );
        assert_eq!(job.op(), "snapshot");
    }

    /// Finding 9: an answer for a call the job did not make leaves every stage as it was. Each kind of job (a
    /// snapshot, a click by ref with its hit test, typing, a scroll, a wait that makes its world again) is run with
    /// a stray answer before each real one, and ends with the same result after the same calls as without.
    #[test]
    fn a_stray_answer_leaves_every_stage_as_it_was() {
        let ops = |refs: &RefMap| -> Vec<(Op, RefMap)> {
            vec![
                (Op::Look, RefMap::default()),
                (
                    Op::Click {
                        target: Target::Ref("e2".into()),
                        button: Button::Left,
                        double: true,
                    },
                    refs.clone(),
                ),
                (
                    Op::Click {
                        target: Target::Point(5.0, 5.0),
                        button: Button::Right,
                        double: false,
                    },
                    RefMap::default(),
                ),
                (
                    Op::Type {
                        text: "charger".into(),
                        target: Some("e1".into()),
                        clear: true,
                        submit: true,
                    },
                    refs.clone(),
                ),
                (
                    Op::Scroll {
                        dx: 0.0,
                        dy: 400.0,
                        target: Some("e1".into()),
                    },
                    refs.clone(),
                ),
                (
                    Op::Wait {
                        what: WaitFor::Text("Results".into()),
                        timeout_ms: 5_000,
                    },
                    RefMap::default(),
                ),
            ]
        };
        let (_, refs) = snapshot(&mut Rig::new());
        let run = |stray: bool| {
            let mut out = Vec::new();
            for (op, refs) in ops(&refs) {
                let mut rig = Rig::new();
                rig.stray = stray;
                let mut polls = 0;
                let (r, _) = rig.run(op, &refs, |m, p| {
                    if m == "Runtime.evaluate" {
                        polls += 1;
                        // The first check finds the world gone: the frame and the world are asked for again.
                        if polls == 1 {
                            return Err("Cannot find context with specified id".into());
                        }
                        return Ok(json!({"result": {"value": polls >= 3}}).to_string());
                    }
                    browser(m, p)
                });
                let methods: Vec<String> = rig.methods().iter().map(|m| (*m).to_string()).collect();
                out.push((format!("{r:?}"), methods));
            }
            out
        };
        let plain = run(false);
        assert!(plain.iter().all(|(r, _)| r.starts_with("Ok(")), "{plain:?}");
        assert_eq!(run(true), plain);
    }

    /// Runs a load wait whose page always says `complete`; the window holds it for the first `held_ticks` ticks.
    fn load_wait(held_ticks: u32, timeout_ms: u64) -> Value {
        let mut ids = 0;
        let mut now = 0;
        let (job, mut out) = Job::start(
            Op::Wait {
                what: WaitFor::Load,
                timeout_ms,
            },
            &RefMap::default(),
            now,
            &mut Ids(&mut ids),
        );
        let mut job = job.unwrap();
        assert!(job.waits_for_load());
        assert_eq!(out, Out::Idle, "a load is not looked at at once");
        let mut ticks = 0;
        for _ in 0..1_000 {
            match out {
                Out::Done(r) => return r.unwrap(),
                Out::Calls(calls) => {
                    let mut next = Out::Idle;
                    for c in calls {
                        let reply = if c.method == "Runtime.evaluate" {
                            Ok(json!({"result": {"value": true}}).to_string())
                        } else {
                            browser(&c.method, &c.params)
                        };
                        job.hold(ticks < held_ticks);
                        match job.on_reply(c.id, reply, now, &mut Ids(&mut ids)) {
                            Out::Idle => {}
                            o => next = o,
                        }
                    }
                    out = next;
                }
                Out::Idle => {
                    now += POLL_MS;
                    ticks += 1;
                    job.hold(ticks < held_ticks);
                    out = job.on_tick(now, &mut Ids(&mut ids));
                }
            }
        }
        panic!("the wait never ended")
    }

    #[test]
    fn a_load_wait_ends_only_once_the_window_lets_it() {
        // The page being left says `complete` at once: held, the wait goes on.
        assert_eq!(load_wait(6, 5_000)["met"], true);
        // Held to the end: it did not come.
        assert_eq!(load_wait(u32::MAX, 1_000)["met"], false);
    }

    #[test]
    fn a_cancelled_click_lets_go_only_of_what_it_pressed() {
        let mut ids = 0;
        let (job, out) = Job::start(
            Op::Click {
                target: Target::Point(5.0, 5.0),
                button: Button::Left,
                double: true,
            },
            &RefMap::default(),
            0,
            &mut Ids(&mut ids),
        );
        let mut job = job.unwrap();
        let Out::Calls(c) = out else { panic!() };
        let Out::Calls(c) = job.on_reply(c[0].id, Ok(metrics(800.0, 600.0)), 1, &mut Ids(&mut ids))
        else {
            panic!()
        };
        // Before the move: nothing was pressed, nothing to let go of.
        assert_eq!(c[0].params["type"], "mouseMoved");
        let mut fresh = 0;
        let (j2, _) = Job::start(
            Op::Press {
                key: web::parse_key("Enter").unwrap(),
            },
            &RefMap::default(),
            0,
            &mut Ids(&mut fresh),
        );
        assert!(j2.unwrap().cancel(&mut Ids(&mut fresh)).is_empty());
        // The move and the first press went out; the first release too; cut before the second press.
        let Out::Calls(c) = job.on_reply(c[0].id, Ok("{}".into()), 2, &mut Ids(&mut ids)) else {
            panic!()
        };
        assert_eq!(c[0].params["type"], "mousePressed");
        let Out::Calls(c) = job.on_reply(c[0].id, Ok("{}".into()), 3, &mut Ids(&mut ids)) else {
            panic!()
        };
        assert_eq!(c[0].params["type"], "mouseReleased");
        let Out::Calls(c) = job.on_reply(c[0].id, Ok("{}".into()), 4, &mut Ids(&mut ids)) else {
            panic!()
        };
        assert_eq!(c[0].params["type"], "mousePressed");
        assert!(
            job.cancel(&mut Ids(&mut ids)).is_empty(),
            "its release pairs with the unsent press"
        );
        // A release whose press went out is sent.
        let down = json!({"type": "mousePressed", "button": "left"});
        let up = json!({"type": "mouseReleased", "button": "left"});
        assert!(presses(&down, &up));
        assert!(!presses(
            &json!({"type": "mousePressed", "button": "right"}),
            &up
        ));
    }

    #[test]
    fn a_hit_test_that_cannot_say_marks_the_click_and_a_late_one_lets_go() {
        let mut rig = Rig::new();
        let (_, refs) = snapshot(&mut rig);
        let click = Op::Click {
            target: Target::Ref("e1".into()),
            button: Button::Left,
            double: false,
        };
        let (r, _) = rig.run(click.clone(), &refs, |m, p| {
            if m == "Runtime.callFunctionOn" {
                return Ok(json!({"result": {"value": null}}).to_string());
            }
            browser(m, p)
        });
        assert_eq!(r.unwrap()["unchecked"], true);
        let (r, _) = rig.run(click.clone(), &refs, browser);
        assert!(r.unwrap().get("unchecked").is_none());
        // The check never answers: the time runs out and the element it held is let go of.
        let mut ids = 100;
        let (job, out) = Job::start(click, &refs, 0, &mut Ids(&mut ids));
        let mut job = job.unwrap();
        let mut out = out;
        let mut guard = 0;
        loop {
            guard += 1;
            assert!(guard < 50);
            let Out::Calls(calls) = out else {
                panic!("{out:?}")
            };
            if calls.iter().any(|c| c.method == "Runtime.callFunctionOn") {
                break;
            }
            let mut next = Out::Idle;
            for c in calls {
                match job.on_reply(c.id, browser(&c.method, &c.params), 1, &mut Ids(&mut ids)) {
                    Out::Idle => {}
                    o => next = o,
                }
            }
            out = next;
        }
        let o = job.on_tick(ACT_BUDGET_MS + 10, &mut Ids(&mut ids));
        assert!(matches!(
            o,
            Out::Done(Err(JobError {
                fail: Fail::Timeout,
                ..
            }))
        ));
        let rel = job.release_calls(&mut Ids(&mut ids));
        assert_eq!(rel.len(), 1);
        assert_eq!(rel[0].method, "Runtime.releaseObject");
        assert_eq!(rel[0].params["objectId"], "o1");
    }

    #[test]
    fn refs_of_another_document_are_none() {
        let mut rig = Rig::new();
        let (_, refs) = snapshot(&mut rig);
        let mut store = RefStore::default();
        let a = Who::Term(1);
        store.put(a, "t1", 7, refs);
        assert_eq!(store.get(a, "t1", 7).get("e1"), Some(20));
        let other = store.get(Who::Term(2), "t1", 7);
        assert_eq!(other.get("e1"), None, "another agent's snapshot");
        assert_eq!(store.get(a, "t1", 8).get("e1"), None, "a load ended them");
        assert_eq!(store.get(a, "t2", 7).get("e1"), None);
        store.keep(&["t2".to_string()]);
        assert_eq!(store.get(a, "t1", 7).get("e1"), None, "a closed tab's go");
        let (_, refs) = snapshot(&mut rig);
        store.put(a, "t2", 1, refs);
        store.drop_tab("t2");
        assert_eq!(store.get(a, "t2", 1).get("e1"), None);
    }
}
