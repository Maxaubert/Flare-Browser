//! Tab row motion (look PR G1, Max's page 4 picks 4.3C, 4.4D and 4.5D), with the capped times of the look:
//! no step is longer than 150 ms (`Motion.d`).
//!
//! The sidebar's rows sit in slots of 32 px (`y: i * 32px` in `sidebar.slint`). This module is pure: it gets the
//! rows the shell shows and a clock in ms, and hands back, per row, how far the row is from its slot (`offset`,
//! which the row's card already takes), how much it is "not yet born" (`unborn`, opening and pin flights) and its
//! bump, plus the ghost rows (a closing row that keeps its slot and shrinks, a pinned row in flight) and how far the
//! list's tail (the New tab row) is from where the slots put it.
//!
//! * 4.3C open and close: an opening row's slot grows from 0 to 32 px and its row fades in; a closing row stays as a
//!   ghost in its slot and its height shrinks to 0, then it is dropped. The rows under it follow the slot.
//! * 4.4D drag with inertia: neighbours slide aside in 100 ms (they jumped before); a released row keeps the speed
//!   of the pointer's last 80 ms and settles in its slot in 150 ms (an ease with a push on top, so a throw runs a
//!   little past and comes back).
//! * 4.5D pin: the pinned row hides at its new place while a ghost copy of it flies there along an arc, then the
//!   row bumps (a stepped size, no element scale).
//!
//! Time is an argument everywhere, so the tests run without it. The glue (`main.rs`) steps it per frame, as the
//! sidebar's slide is stepped. Off (the plain rows) when `enabled` is false: reduced motion and the e2e.

use std::collections::{HashMap, VecDeque};

/// One slot of the list (logical px).
pub const ROW_H: f64 = 32.0;
/// The longest step of a motion (ms): `Motion.d`'s cap.
pub const STEP_MS: f64 = 150.0;
/// A neighbour sliding aside for a carried row (ms).
pub const ASIDE_MS: f64 = 100.0;
/// How far the pointer's speed is read back at the release (ms).
pub const SPEED_WINDOW_MS: f64 = 80.0;
/// The fastest release speed that counts (px per ms): a push of at most about 27 px.
pub const SPEED_MAX: f64 = 1.2;
/// How far a flight bows out of its straight line (px).
pub const ARC_PX: f64 = 10.0;
/// A pin that moves the row less than this far is a bump only (px).
const FLIGHT_MIN: f64 = 16.0;

/// Where a value is at progress `s` (0 to 1) when it goes from `from` to `to` with an ease-out and a push: the
/// push is a hump that starts at the speed of the release and is gone at the end (so the end is exactly `to`).
pub fn glide_at(from: f64, to: f64, push: f64, s: f64) -> f64 {
    let s = s.clamp(0.0, 1.0);
    let u = 1.0 - s;
    from + (to - from) * (1.0 - u * u * u) + push * s * u * u
}

/// One value on its way (the ends are exact; the first frame is the start of the curve).
#[derive(Clone, Debug, PartialEq)]
struct Glide {
    from: f64,
    to: f64,
    push: f64,
    dur: f64,
    t0: f64,
    active: bool,
    /// No ease: the progress itself (the bump's hump).
    lin: bool,
    shown: f64,
}

impl Glide {
    fn at(v: f64) -> Self {
        Self {
            from: v,
            to: v,
            push: 0.0,
            dur: 0.0,
            t0: 0.0,
            active: false,
            lin: false,
            shown: v,
        }
    }

    fn linear(mut self) -> Self {
        self.lin = true;
        self
    }

    /// Heads from what it shows now to `to`.
    fn aim(&mut self, to: f64, dur: f64, push: f64, now: f64) {
        if dur <= 0.0 || ((to - self.shown).abs() < 1e-6 && push.abs() < 1e-6) {
            self.set(to);
            return;
        }
        self.from = self.shown;
        self.to = to;
        self.push = push;
        self.dur = dur;
        self.t0 = now;
        self.active = true;
    }

    /// Jumps (a followed value, or no motion).
    fn set(&mut self, v: f64) {
        let lin = self.lin;
        *self = Self::at(v);
        self.lin = lin;
    }

    /// The row moved in its list under the value: it shows `shown` in the new frame of reference, and goes on to
    /// the same target (`to`).
    fn rebase(&mut self, shown: f64) {
        if self.active {
            // Keep the curve: the end stays, the start moves.
            self.from += shown - self.shown;
        } else {
            self.from = shown;
        }
        self.shown = shown;
    }

    fn frame(&mut self, now: f64) -> f64 {
        if self.active {
            let s = ((now - self.t0) / self.dur).clamp(0.0, 1.0);
            self.shown = if self.lin {
                self.from + (self.to - self.from) * s
            } else {
                glide_at(self.from, self.to, self.push, s)
            };
            if s >= 1.0 {
                self.shown = self.to;
                self.from = self.to;
                self.push = 0.0;
                self.active = false;
            }
        }
        self.shown
    }
}

/// A row as the shell shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct RowIn {
    pub id: String,
    pub pinned: bool,
    /// The shell's offset of the row (the carry for the carried row, the slide aside for the others).
    pub offset: f64,
    /// This row is the carried one.
    pub carried: bool,
}

/// What a row needs besides its slot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowOut {
    /// Added to the slot's y (replaces the shell's own offset).
    pub offset: f64,
    /// 1 not there yet (an opening row; a pinned row in flight), 0 shown.
    pub unborn: f64,
    /// 0 to 1 and back: the pin's bump.
    pub bump: f64,
}

/// A ghost row: a closing row (`f` is its height, 1 to 0) or a pinned row in flight (`f` is 1).
#[derive(Clone, Debug, PartialEq)]
pub struct GhostOut {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub f: f64,
}

#[derive(Clone, Debug)]
struct Ghost {
    id: String,
    slot: usize,
    h: Glide,
}

#[derive(Clone, Debug)]
struct Flight {
    id: String,
    y0: f64,
    p: Glide,
}

/// The tab list's motion state.
#[derive(Clone, Debug, Default)]
pub struct TabMotion {
    live: bool,
    ids: Vec<(String, bool)>,
    grow: HashMap<String, Glide>,
    ghosts: Vec<Ghost>,
    extra: HashMap<String, Glide>,
    flights: Vec<Flight>,
    bumps: HashMap<String, Glide>,
    /// Each row's last shown y in the list (slot plus everything).
    total: HashMap<String, f64>,
    carried: Option<String>,
    samples: VecDeque<(f64, f64)>,
    rows: Vec<RowOut>,
    ghosts_out: Vec<GhostOut>,
    tail: f64,
}

impl TabMotion {
    /// The pointer is at `y` (the window's y) at `now`: read back at a release.
    pub fn note_pointer(&mut self, now: f64, y: f64) {
        self.samples.push_back((now, y));
        while self.samples.front().is_some_and(|s| now - s.0 > 200.0) {
            self.samples.pop_front();
        }
    }

    /// The pointer's speed at `now` (px per ms, down is plus): the last 80 ms; 0 when it had stopped.
    fn speed(&self, now: f64) -> f64 {
        let recent: Vec<&(f64, f64)> = self
            .samples
            .iter()
            .filter(|s| now - s.0 <= SPEED_WINDOW_MS)
            .collect();
        match (recent.first(), recent.last()) {
            (Some(a), Some(b)) if b.0 - a.0 >= 4.0 => {
                ((b.1 - a.1) / (b.0 - a.0)).clamp(-SPEED_MAX, SPEED_MAX)
            }
            _ => 0.0,
        }
    }

    /// The rows the window shows now. `enabled` false (reduced motion, the e2e) shows them plain and forgets every
    /// motion. True while a frame is owed.
    pub fn update(&mut self, rows: &[RowIn], now: f64, enabled: bool) -> bool {
        let new_ids: Vec<(String, bool)> = rows.iter().map(|r| (r.id.clone(), r.pinned)).collect();
        if !enabled || !self.live {
            self.reset();
            self.ids = new_ids;
            self.live = enabled;
            self.carried = rows.iter().find(|r| r.carried).map(|r| r.id.clone());
            self.samples.clear();
            if enabled {
                for r in rows {
                    self.extra.insert(r.id.clone(), Glide::at(r.offset));
                }
                self.out(rows);
            } else {
                self.plain(rows);
            }
            return false;
        }
        let prev_carried = self.carried.take();
        self.carried = rows.iter().find(|r| r.carried).map(|r| r.id.clone());
        let old_pairs = std::mem::replace(&mut self.ids, new_ids.clone());
        let old: Vec<String> = old_pairs.iter().map(|p| p.0.clone()).collect();
        let new: Vec<&str> = new_ids.iter().map(|p| p.0.as_str()).collect();
        let removed: Vec<usize> = (0..old.len())
            .filter(|&i| !new.contains(&old[i].as_str()))
            .collect();
        let added: Vec<usize> = (0..new.len())
            .filter(|&i| !old.iter().any(|o| o == new[i]))
            .collect();
        self.step(now);
        let mut reorder = false;
        if removed.len() + added.len() > 1 {
            // Many at once (a session, a filter): no motion for them.
            self.clear();
            self.total.clear();
        } else {
            for &i in &removed {
                let id = old[i].clone();
                self.grow.remove(&id);
                self.extra.remove(&id);
                self.bumps.remove(&id);
                self.flights.retain(|f| f.id != id);
                let mut h = Glide::at(1.0);
                h.aim(0.0, STEP_MS, 0.0, now);
                self.ghosts.push(Ghost { id, slot: i, h });
            }
            for &i in &added {
                let mut g = Glide::at(0.0);
                g.aim(1.0, STEP_MS, 0.0, now);
                self.grow.insert(new[i].to_string(), g);
            }
            let oc: Vec<&str> = old
                .iter()
                .map(String::as_str)
                .filter(|o| new.contains(o))
                .collect();
            let nc: Vec<&str> = new
                .iter()
                .copied()
                .filter(|n| old.iter().any(|o| o == n))
                .collect();
            reorder = oc != nc;
        }
        // A ghost whose row is back (a tab the shell shows again) is not a ghost.
        self.ghosts.retain(|g| !new.contains(&g.id.as_str()));
        let layout = self.layout(rows.len()).0;
        let speed = self.speed(now);
        for (k, r) in rows.iter().enumerate() {
            let nominal = layout[k];
            let prior = self.total.get(&r.id).copied();
            let ex = self
                .extra
                .entry(r.id.clone())
                .or_insert_with(|| Glide::at(r.offset));
            if reorder && let Some(p) = prior {
                ex.rebase(p - nominal);
            }
            if r.carried {
                ex.set(r.offset);
            } else if prev_carried.as_deref() == Some(r.id.as_str()) {
                // The release: the speed of the pointer goes on as a push, and the row settles.
                ex.aim(r.offset, STEP_MS, speed * STEP_MS * 0.5, now);
            } else if !(ex.active && (ex.to - r.offset).abs() < 1e-6)
                && ((ex.shown - r.offset).abs() > 1e-6 || (ex.to - r.offset).abs() > 1e-6)
            {
                ex.aim(r.offset, ASIDE_MS, 0.0, now);
            }
            let was_pinned = old_pairs
                .iter()
                .find(|p| p.0 == r.id)
                .map(|p| p.1)
                .unwrap_or(r.pinned);
            if was_pinned != r.pinned && !r.carried {
                match prior {
                    Some(p) if (p - nominal).abs() >= FLIGHT_MIN => {
                        self.extra.insert(r.id.clone(), Glide::at(r.offset));
                        let mut f = Glide::at(0.0);
                        f.aim(1.0, STEP_MS, 0.0, now);
                        self.flights.retain(|x| x.id != r.id);
                        self.flights.push(Flight {
                            id: r.id.clone(),
                            y0: p,
                            p: f,
                        });
                    }
                    _ => self.start_bump(&r.id, now),
                }
            }
        }
        self.extra.retain(|id, _| new.contains(&id.as_str()));
        self.step(now);
        self.out(rows);
        self.running()
    }

    /// A frame begins at `now`: everything takes its place on its curve. True while more frames are owed.
    pub fn frame(&mut self, rows: &[RowIn], now: f64) -> bool {
        if !self.live {
            return false;
        }
        self.step(now);
        self.out(rows);
        self.running()
    }

    pub fn rows(&self) -> &[RowOut] {
        &self.rows
    }

    pub fn ghosts(&self) -> &[GhostOut] {
        &self.ghosts_out
    }

    /// How far the end of the list is from where the slots put it (the New tab row follows it).
    pub fn tail(&self) -> f64 {
        self.tail
    }

    /// Ids of the ghosts that show a copy of a row that is no longer in the list (a closed tab).
    pub fn closed_ids(&self) -> Vec<&str> {
        self.ghosts.iter().map(|g| g.id.as_str()).collect()
    }

    pub fn running(&self) -> bool {
        !self.ghosts.is_empty()
            || !self.flights.is_empty()
            || self.grow.values().any(|g| g.active)
            || self.bumps.values().any(|g| g.active)
            || self.extra.values().any(|g| g.active)
    }

    fn reset(&mut self) {
        self.clear();
        self.extra.clear();
        self.total.clear();
        self.rows.clear();
        self.ghosts_out.clear();
        self.tail = 0.0;
    }

    fn clear(&mut self) {
        self.grow.clear();
        self.ghosts.clear();
        self.flights.clear();
        self.bumps.clear();
        for g in self.extra.values_mut() {
            let to = g.to;
            g.set(to);
        }
    }

    fn plain(&mut self, rows: &[RowIn]) {
        self.rows = rows
            .iter()
            .map(|r| RowOut {
                offset: r.offset,
                unborn: 0.0,
                bump: 0.0,
            })
            .collect();
        self.ghosts_out.clear();
        self.tail = 0.0;
    }

    fn start_bump(&mut self, id: &str, now: f64) {
        let mut b = Glide::at(0.0).linear();
        // 0 to 1; the output is a hump (`sin`) of it.
        b.aim(1.0, STEP_MS, 0.0, now);
        self.bumps.insert(id.to_string(), b);
    }

    /// Everything takes its place at `now`; finished things go.
    fn step(&mut self, now: f64) {
        for g in self.grow.values_mut() {
            g.frame(now);
        }
        self.grow.retain(|_, g| g.active);
        for g in &mut self.ghosts {
            g.h.frame(now);
        }
        self.ghosts.retain(|g| g.h.active);
        for g in self.extra.values_mut() {
            g.frame(now);
        }
        for g in self.bumps.values_mut() {
            g.frame(now);
        }
        self.bumps.retain(|_, g| g.active);
        let mut done = Vec::new();
        for f in &mut self.flights {
            f.p.frame(now);
            if !f.p.active {
                done.push(f.id.clone());
            }
        }
        self.flights.retain(|f| f.p.active);
        for id in done {
            self.start_bump(&id, now);
        }
    }

    /// Each row's y from the slots (heights of the rows and ghosts before it), and the ghosts' y, and the tail.
    fn layout(&self, n: usize) -> (Vec<f64>, Vec<f64>, f64) {
        let mut ys = Vec::with_capacity(n);
        let mut gy = vec![0.0; self.ghosts.len()];
        let mut acc = 0.0;
        for k in 0..=n {
            for (gi, g) in self.ghosts.iter().enumerate() {
                if g.slot.min(n) == k {
                    gy[gi] = acc * ROW_H;
                    acc += g.h.shown;
                }
            }
            if k < n {
                ys.push(acc * ROW_H);
                let id = &self.ids_at(k);
                acc += self.grow.get(id).map_or(1.0, |g| g.shown);
            }
        }
        (ys, gy, (acc - n as f64) * ROW_H)
    }

    fn ids_at(&self, k: usize) -> String {
        self.ids.get(k).map(|p| p.0.clone()).unwrap_or_default()
    }

    fn out(&mut self, rows: &[RowIn]) {
        if self.ids.len() != rows.len() {
            self.plain(rows);
            return;
        }
        let (ys, gy, tail) = self.layout(rows.len());
        self.tail = tail;
        let mut total = HashMap::new();
        let mut out = Vec::with_capacity(rows.len());
        for (k, r) in rows.iter().enumerate() {
            let ex = self.extra.get(&r.id).map_or(r.offset, |g| g.shown);
            let flying = self.flights.iter().any(|f| f.id == r.id);
            let unborn = if flying {
                1.0
            } else {
                1.0 - self.grow.get(&r.id).map_or(1.0, |g| g.shown)
            };
            let bump = self
                .bumps
                .get(&r.id)
                .map_or(0.0, |b| (b.shown * std::f64::consts::PI).sin());
            let offset = ys[k] - k as f64 * ROW_H + ex;
            total.insert(r.id.clone(), k as f64 * ROW_H + offset);
            out.push(RowOut {
                offset,
                unborn,
                bump,
            });
        }
        self.total = total;
        self.rows = out;
        let mut ghosts: Vec<GhostOut> = self
            .ghosts
            .iter()
            .enumerate()
            .map(|(gi, g)| GhostOut {
                id: g.id.clone(),
                x: 0.0,
                y: gy[gi],
                f: g.h.shown,
            })
            .collect();
        for f in &self.flights {
            let Some(k) = rows.iter().position(|r| r.id == f.id) else {
                continue;
            };
            let p = f.p.shown;
            ghosts.push(GhostOut {
                id: f.id.clone(),
                x: ARC_PX * (p * std::f64::consts::PI).sin(),
                y: f.y0 + (ys[k] - f.y0) * p,
                f: 1.0,
            });
        }
        self.ghosts_out = ghosts;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str) -> RowIn {
        RowIn {
            id: id.into(),
            pinned: false,
            offset: 0.0,
            carried: false,
        }
    }

    fn rows(ids: &[&str]) -> Vec<RowIn> {
        ids.iter().map(|i| row(i)).collect()
    }

    fn started(ids: &[&str]) -> (TabMotion, Vec<RowIn>) {
        let mut m = TabMotion::default();
        let r = rows(ids);
        m.update(&r, 0.0, true);
        (m, r)
    }

    #[test]
    fn the_glide_keeps_its_ends_and_rises_without_a_push() {
        assert_eq!(glide_at(10.0, 50.0, 0.0, 0.0), 10.0);
        assert_eq!(glide_at(10.0, 50.0, 0.0, 1.0), 50.0);
        let mut last = 10.0;
        for i in 1..=20 {
            let v = glide_at(10.0, 50.0, 0.0, f64::from(i) / 20.0);
            assert!(v >= last);
            last = v;
        }
    }

    #[test]
    fn a_push_runs_past_and_comes_back() {
        let top = (1..20)
            .map(|i| glide_at(0.0, 0.0, 30.0, f64::from(i) / 20.0))
            .fold(0.0, f64::max);
        assert!(top > 3.0);
        assert_eq!(glide_at(0.0, 0.0, 30.0, 1.0), 0.0);
    }

    #[test]
    fn the_first_update_is_plain() {
        let (m, _) = started(&["a", "b"]);
        assert!(!m.running());
        assert_eq!(m.rows().len(), 2);
        assert!(m.rows().iter().all(|r| r.offset == 0.0 && r.unborn == 0.0));
        assert!(m.ghosts().is_empty());
    }

    #[test]
    fn a_closed_row_keeps_its_slot_and_shrinks_then_goes() {
        let (mut m, _) = started(&["a", "b", "c"]);
        let after = rows(&["a", "c"]);
        assert!(m.update(&after, 10.0, true));
        // At the start the ghost still holds its whole slot: c is where it was.
        assert_eq!(m.rows()[1].offset, 32.0);
        assert_eq!(m.ghosts().len(), 1);
        assert_eq!(m.ghosts()[0].id, "b");
        assert_eq!(m.ghosts()[0].y, 32.0);
        assert_eq!(m.ghosts()[0].f, 1.0);
        m.frame(&after, 10.0 + STEP_MS / 2.0);
        let mid = m.rows()[1].offset;
        assert!(mid > 0.0 && mid < 32.0);
        assert!(m.ghosts()[0].f > 0.0 && m.ghosts()[0].f < 1.0);
        assert!(m.tail() > 0.0);
        assert!(!m.frame(&after, 10.0 + STEP_MS));
        assert_eq!(m.rows()[1].offset, 0.0);
        assert!(m.ghosts().is_empty());
        assert_eq!(m.tail(), 0.0);
    }

    #[test]
    fn an_opened_row_grows_in_and_pushes_the_rows_under_it() {
        let (mut m, _) = started(&["a", "b"]);
        let after = rows(&["a", "x", "b"]);
        assert!(m.update(&after, 0.0, true));
        assert_eq!(m.rows()[1].unborn, 1.0);
        // b is still where it was.
        assert_eq!(m.rows()[2].offset, -32.0);
        m.frame(&after, STEP_MS / 2.0);
        assert!(m.rows()[1].unborn > 0.0 && m.rows()[1].unborn < 1.0);
        assert!(m.rows()[2].offset > -32.0 && m.rows()[2].offset < 0.0);
        assert!(!m.frame(&after, STEP_MS));
        assert_eq!(m.rows()[1].unborn, 0.0);
        assert_eq!(m.rows()[2].offset, 0.0);
    }

    #[test]
    fn no_step_is_longer_than_the_cap() {
        const { assert!(STEP_MS <= 150.0 && ASIDE_MS <= 150.0) };
    }

    #[test]
    fn a_neighbour_slides_aside_instead_of_jumping() {
        let (mut m, _) = started(&["a", "b", "c"]);
        let mut r = rows(&["a", "b", "c"]);
        r[0].carried = true;
        r[0].offset = 40.0;
        r[1].offset = -32.0;
        assert!(m.update(&r, 0.0, true));
        // The carried row follows at once; the neighbour has not moved yet.
        assert_eq!(m.rows()[0].offset, 40.0);
        assert_eq!(m.rows()[1].offset, 0.0);
        m.frame(&r, ASIDE_MS / 2.0);
        assert!(m.rows()[1].offset < 0.0 && m.rows()[1].offset > -32.0);
        m.frame(&r, ASIDE_MS);
        assert_eq!(m.rows()[1].offset, -32.0);
    }

    #[test]
    fn a_drop_keeps_every_row_where_it_is_then_settles() {
        let (mut m, _) = started(&["a", "b", "c"]);
        let mut r = rows(&["a", "b", "c"]);
        r[0].carried = true;
        r[0].offset = 64.0;
        r[1].offset = -32.0;
        r[2].offset = -32.0;
        m.update(&r, 0.0, true);
        m.frame(&r, 200.0);
        // Dropped in the last slot: the order changes, the offsets go to 0.
        let after = rows(&["b", "c", "a"]);
        m.update(&after, 210.0, true);
        let at = |m: &TabMotion, k: usize| k as f64 * ROW_H + m.rows()[k].offset;
        assert_eq!(at(&m, 0), 0.0);
        assert_eq!(at(&m, 1), 32.0);
        assert_eq!(at(&m, 2), 64.0);
    }

    #[test]
    fn a_throw_runs_past_its_slot() {
        let (mut m, _) = started(&["a", "b", "c"]);
        let mut r = rows(&["a", "b", "c"]);
        r[0].carried = true;
        r[0].offset = 20.0;
        m.update(&r, 0.0, true);
        for t in 0..8 {
            m.note_pointer(100.0 + f64::from(t) * 10.0, 40.0 + f64::from(t) * 20.0);
        }
        let after = rows(&["a", "b", "c"]);
        m.update(&after, 175.0, true);
        let first = m.rows()[0].offset;
        assert!(first > 0.0);
        let mut top = first;
        for i in 1..40 {
            m.frame(&after, 175.0 + f64::from(i) * 5.0);
            top = top.max(m.rows()[0].offset);
        }
        assert!(top > first);
        assert_eq!(m.rows()[0].offset, 0.0);
    }

    #[test]
    fn a_stopped_pointer_has_no_speed() {
        let mut m = TabMotion::default();
        m.note_pointer(0.0, 0.0);
        m.note_pointer(30.0, 60.0);
        assert!(m.speed(40.0) > 0.0);
        assert_eq!(m.speed(500.0), 0.0);
    }

    #[test]
    fn a_pin_flies_then_bumps() {
        let (mut m, _) = started(&["a", "b", "c"]);
        let mut after = rows(&["c", "a", "b"]);
        after[0].pinned = true;
        assert!(m.update(&after, 0.0, true));
        // c hides at its new slot, a ghost of it starts at the old one, a and b keep their places.
        assert_eq!(m.rows()[0].unborn, 1.0);
        assert_eq!(m.ghosts().len(), 1);
        assert_eq!(m.ghosts()[0].id, "c");
        assert_eq!(m.ghosts()[0].y, 64.0);
        assert_eq!(m.rows()[1].offset, -32.0);
        m.frame(&after, STEP_MS / 2.0);
        let g = &m.ghosts()[0];
        assert!(g.y < 64.0 && g.y > 0.0);
        assert!(g.x > 0.0, "the flight bows out");
        // The flight ends and the bump starts.
        assert!(m.frame(&after, STEP_MS));
        assert!(m.ghosts().is_empty());
        assert_eq!(m.rows()[0].unborn, 0.0);
        m.frame(&after, STEP_MS * 1.5);
        assert!(m.rows()[0].bump > 0.9);
        assert!(!m.frame(&after, STEP_MS * 2.0 + 1.0));
        assert_eq!(m.rows()[0].bump, 0.0);
    }

    #[test]
    fn a_pin_that_stays_in_its_slot_only_bumps() {
        let (mut m, _) = started(&["a", "b"]);
        let mut after = rows(&["a", "b"]);
        after[0].pinned = true;
        assert!(m.update(&after, 0.0, true));
        assert!(m.ghosts().is_empty());
        m.frame(&after, STEP_MS / 2.0);
        assert!(m.rows()[0].bump > 0.9);
    }

    #[test]
    fn many_rows_at_once_have_no_motion() {
        let (mut m, _) = started(&["a", "b", "c"]);
        let after = rows(&["x", "y"]);
        assert!(!m.update(&after, 0.0, true));
        assert!(m.ghosts().is_empty());
        assert!(m.rows().iter().all(|r| r.offset == 0.0 && r.unborn == 0.0));
    }

    #[test]
    fn disabled_is_instant_and_plain() {
        let mut m = TabMotion::default();
        m.update(&rows(&["a", "b", "c"]), 0.0, false);
        let mut after = rows(&["a", "c"]);
        after[1].offset = 5.0;
        assert!(!m.update(&after, 10.0, false));
        assert_eq!(m.rows()[1].offset, 5.0);
        assert!(m.ghosts().is_empty());
        assert_eq!(m.tail(), 0.0);
    }

    #[test]
    fn closing_the_last_row_shrinks_the_tail() {
        let (mut m, _) = started(&["a", "b"]);
        let after = rows(&["a"]);
        m.update(&after, 0.0, true);
        assert_eq!(m.tail(), 32.0);
        m.frame(&after, STEP_MS);
        assert_eq!(m.tail(), 0.0);
    }
}
