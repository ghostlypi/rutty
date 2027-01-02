//! What the window knows about one of its panes: how much of it is drawn, and when it will be again.
use crate::config::Config;
use crate::ease::Ease;
use crate::flow::Mode;
use crate::font::Fonts;
use crate::gpu::Pictures;
use crate::graphics::Draw;
use crate::layout::Id;
use crate::screen::{Atlas, Compose, Screen};
use crate::session::{Session, front, window_size};
use crate::tire;
use rutty_term::{Errors, Input, Modes as TermMode, Number, Scroll, Shape, Size};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// Time between two looks for errors while output comes.
const LOOK: Duration = Duration::from_millis(100);
/// Most that is lost if rutty is killed.
const SAVE: Duration = Duration::from_secs(1);

/// The cursor and the colors around it, as last drawn.
#[derive(Clone, Copy, Default)]
pub struct Caret {
    pub col: usize,
    pub row: usize,
    /// In cells.
    pub width: usize,
    pub shape: Shape,
    pub shown: bool,
    pub blinks: bool,
    pub color: u32,
    pub background: u32,
    /// Text of an input method is in the same row, with its own cursor.
    pub composing: bool,
    pub compose_col: Option<usize>,
}

pub struct Pane {
    pub id: Id,
    pub session: Session,
    pub screen: Screen,
    /// Pictures in it, counting from its corner.
    pub draws: Vec<Draw>,
    pub size: Size,
    cell: (usize, usize),
    pub caret: Caret,
    /// Something changed, and it may be drawn now.
    pub dirty: bool,
    pub mode: Mode,
    pub ease: Ease,
    pub title: String,
    /// The program in front and its folder, as of a moment ago.
    pub front: String,
    dir: Option<std::path::PathBuf>,
    /// A bell rang while nobody saw it.
    pub rang: bool,
    /// When the shell started, unless it is a command that was asked for. If it ends at once its text
    /// stays, or nobody could read why.
    pub shell_started: Option<Instant>,
    /// The shell is gone and any key closes the window.
    pub ended: bool,
    errors: Errors,
    /// The one that was jumped to.
    error: Option<Number>,
    /// Something was typed since the last Enter.
    typed: bool,
    /// When to look for errors in what came, and value of `flow.bytes` when that was last done.
    pub look_at: Option<Instant>,
    looked: u64,
    /// Output is waiting to be drawn at this time.
    pub due: Option<Instant>,
    last_draw: Instant,
    /// Value of `flow.bytes` at the last draw, when last looked at, and when last saved.
    drawn_bytes: u64,
    seen_bytes: u64,
    saved_bytes: u64,
    /// When something last came, as far as `save` saw, or when it was last the active one.
    pub used: Instant,
    pub save_at: Option<Instant>,
    row: Vec<rutty_term::Cell>,
}

impl Pane {
    pub fn new(id: Id, session: Session, mode: Mode, cell: (usize, usize)) -> Pane {
        let t = session.term.lock();
        let (size, title) = (Size { cols: t.cols(), lines: t.lines() }, t.title().unwrap_or_default().to_owned());
        drop(t);
        session.flow.log.store(mode == Mode::Log, Ordering::Release);
        let p = Pane {
            id,
            screen: Screen::new(cell),
            draws: vec![],
            size,
            cell,
            caret: Caret::default(),
            dirty: true,
            mode,
            ease: Ease::new(mode == Mode::Auto),
            title,
            front: String::new(),
            dir: None,
            rang: false,
            shell_started: None,
            ended: false,
            errors: Errors::default(),
            error: None,
            typed: false,
            look_at: Some(Instant::now()),
            looked: 0,
            due: None,
            last_draw: Instant::now() - Duration::from_secs(1),
            drawn_bytes: 0,
            seen_bytes: 0,
            saved_bytes: 0,
            used: Instant::now(),
            save_at: Some(Instant::now() + SAVE),
            row: vec![],
            session,
        };
        p.update_flow();
        p
    }

    fn bytes(&self) -> u64 {
        self.session.flow.bytes.load(Ordering::Relaxed)
    }

    pub fn modes(&self) -> TermMode {
        self.session.term.lock().modes()
    }

    /// Bring `screen` up to date. What an input method is composing goes to the active pane.
    pub fn update(&mut self, atlas: &mut Atlas, fonts: &mut Fonts, cfg: &Config, preedit: Option<&(String, Option<(usize, usize)>)>, pictures: &mut Pictures, sheet: &mut Option<(usize, usize, u32)>) {
        let now = Instant::now();
        self.session.pending.store(false, Ordering::Release);
        self.dirty = false;
        (self.due, self.last_draw) = (self.ease.after_drawing(now), now);
        self.drawn_bytes = self.bytes();
        if self.looked != self.drawn_bytes && self.look_at.is_none() {
            self.look_at = Some(now + LOOK);
        }
        self.changed(now);

        let mut term = self.session.term.lock();
        self.screen.compose = preedit.map(|(text, at)| {
            let c = term.cursor();
            Compose { text: text.clone(), at: *at, row: c.line + term.offset(), col: c.col }
        });
        let alternate = term.modes().contains(TermMode::ALT_SCREEN);
        self.screen.errors = cfg.errors.filter(|_| !alternate);
        self.screen.error = self.error;
        if alternate {
            self.screen.note = None;
        }
        if let Some(n) = &mut self.screen.note {
            n.0 = if self.ease.tire.is_some() && cfg.tire == Some(tire::Corner::TopRight) && term.offset() == 0 { tire::ROWS } else { 0 };
        }
        let shown = term.modes().contains(TermMode::SHOW_CURSOR);
        self.screen.cursor = shown.then(|| (term.cursor().line + term.offset(), term.cursor().col));
        self.screen.update_in(atlas, &mut term, &cfg.palette, fonts);
        let cell = (fonts.m.w, fonts.m.h);
        let [cursor_color, background] = [258, 257].map(|i| term.color(i).unwrap_or(cfg.palette[i]));

        let mut g = self.session.graphics.lock().unwrap();
        if g.crowded() {
            g.drop_unused(term.links());
        }
        self.draws = g.visible(&self.screen.tags, &self.screen.text, alternate);
        pictures.uploads.extend(g.uploads(&self.draws));
        // Not over what somebody reads.
        if let (Some(i), Some(corner), 0) = (self.ease.tire, cfg.tire, term.offset())
            && let Some(d) = tire::place(i, corner, (self.screen.cols, self.screen.rows), cell)
        {
            let look = (cell.0, cell.1, background);
            if *sheet != Some(look) {
                pictures.uploads.extend(tire::picture(cell, background));
                *sheet = Some(look);
            }
            self.draws.push(d);
        }
        pictures.freed.append(&mut g.freed);
        drop(g);

        let (shape, blinks) = term.cursor_style();
        let cursor = term.cursor();
        let (line, mut col) = (cursor.line, cursor.col);
        let row = line + term.offset();
        let mut width = 1;
        if shown && row < self.screen.rows {
            term.read(line as i32, &mut self.row);
            col -= (self.row[col].is_spacer() && col > 0) as usize;
            width += self.row[col].is_wide() as usize;
        }
        self.caret = Caret { col, row, width, shape, shown, blinks, color: cursor_color, background, composing: self.screen.compose.as_ref().is_some_and(|c| c.row < self.screen.rows), compose_col: self.screen.compose_col };
    }

    /// `frame`: when the window was drawn last, which goes for all panes.
    /// New output has arrived: says if it is to be drawn now. Otherwise `due` tells when.
    pub fn output(&mut self, cfg: &Config, hz: f32, frame: Instant) -> bool {
        let now = Instant::now();
        let bytes = self.bytes();
        let (interval, _) = cfg.fps.interval(hz);
        let mut at = frame + Duration::from_secs_f32(interval);
        let screenful = (self.size.cols * self.size.lines) as u64;
        let alternate = self.modes().contains(TermMode::ALT_SCREEN);
        if self.mode == Mode::Jump && bytes - self.drawn_bytes > screenful && !alternate {
            // Wait for a pause, but show a sign of life when there is none.
            let quiet = bytes == self.seen_bytes;
            let settled = if quiet { now } else { now + Duration::from_millis(20) };
            at = at.max(settled.min((self.last_draw + Duration::from_millis(500)).max(now)));
        }
        let new = bytes != self.seen_bytes;
        if let Some(t) = self.ease.next(now, self.last_draw, new, alternate) {
            at = at.max(t);
        }
        self.seen_bytes = bytes;
        self.due = (at > now).then_some(at);
        self.dirty |= at <= now;
        at <= now
    }

    /// It is time to save it, soon.
    pub fn changed(&mut self, now: Instant) {
        if self.save_at.is_none() && self.saved_bytes != self.bytes() {
            self.save_at = Some(now + SAVE);
        }
    }

    /// `hidden`: nobody draws it, so it is told here that it may report new output again.
    pub fn save(&mut self, hidden: bool) {
        self.save_at = None;
        let bytes = self.bytes();
        if std::mem::replace(&mut self.saved_bytes, bytes) != bytes {
            self.used = Instant::now();
        }
        if hidden {
            self.session.pending.store(false, Ordering::Release);
            let mut t = self.session.term.lock();
            let mut g = self.session.graphics.lock().unwrap();
            if g.crowded() {
                g.drop_unused(t.links());
            }
        }
        if self.session.save() {
            self.save_at = Some(Instant::now() + SAVE);
        }
    }

    /// Look for errors, a little at a time so that nothing waits for it, and say how many there are.
    pub fn look(&mut self, arrows: bool, time: Duration) {
        self.look_at = None;
        let bytes = self.bytes();
        let more = std::mem::replace(&mut self.looked, bytes) != bytes;
        let term = self.session.term.lock();
        if term.modes().contains(TermMode::ALT_SCREEN) {
            return;
        }
        if !self.errors.look(&term, time) {
            self.look_at = Some(Instant::now() + if more { LOOK } else { Duration::from_millis(10) });
        }
        let note = arrows.then(|| {
            let (all, commands) = (self.errors.all(&term), term.commands());
            // Those of one command: where somebody is, or the last.
            let next = self.error.map_or(commands.len(), |n| commands.partition_point(|c| *c <= n));
            let from = next.checked_sub(1).map_or(0, |i| commands[i]);
            let to = commands.get(next).copied().unwrap_or(Number::MAX);
            let here = &all[all.partition_point(|n| *n < from)..all.partition_point(|n| *n < to)];
            Some(match (self.error.and_then(|n| here.binary_search(&n).ok()), here.len()) {
                (_, 0) => return None,
                (Some(i), n) => format!(" ‹ {} of {n} › ", i + 1),
                (None, 1) => " ‹ 1 error › ".into(),
                (None, n) => format!(" ‹ {n} errors › "),
            })
        });
        drop(term);
        let note = note.flatten();
        if note.as_ref() != self.screen.note.as_ref().map(|n| &n.1) {
            self.screen.note = note.map(|n| (0, n));
            self.dirty = true;
        }
    }

    /// Look on for errors, for as long as that is no burden.
    pub fn look_on(&mut self, arrows: bool) {
        let streams = self.ease.streams(Instant::now());
        self.look(arrows, if streams { Duration::from_millis(1) } else { Duration::from_millis(4) });
    }

    /// To the next error or the one before, from the last one if that is still there to see.
    pub fn go_to_error(&mut self, forward: bool, arrows: bool) {
        self.look(arrows, Duration::from_millis(100));
        let streams = self.ease.streams(Instant::now());
        let mut term = self.session.term.lock();
        let all = self.errors.all(&term);
        let view = term.top() - term.offset() as Number;
        let view = view..view + term.lines() as Number;
        let i = match self.error.filter(|n| view.contains(n)) {
            Some(n) if forward => all.partition_point(|e| *e <= n),
            Some(n) => all.partition_point(|e| *e < n).wrapping_sub(1),
            None if forward => all.partition_point(|e| *e < view.start),
            None => all.partition_point(|e| *e < view.end).wrapping_sub(1),
        };
        let Some(n) = all.get(i) else { return };
        self.error = Some(*n);
        let third = term.lines() / 3;
        term.show(*n, third);
        if streams && term.offset() == 0 {
            term.scroll(Scroll::Lines(1)); // or the text would move on with the output
        }
        drop(term);
        self.dirty = true;
        self.update_flow();
        self.look(arrows, Duration::from_millis(1));
    }

    pub fn go_to_command(&mut self, forward: bool) {
        let mut term = self.session.term.lock();
        let view = term.top() - term.offset() as Number;
        let commands = term.commands();
        match if forward { commands.iter().find(|c| **c > view) } else { commands.iter().rfind(|c| **c < view) } {
            Some(n) => term.show(*n, 0),
            None if forward => term.scroll(Scroll::Bottom),
            None => {}
        }
        drop(term);
        self.dirty = true;
        self.update_flow();
    }

    /// Tell the reading side how far back the user is, so that text stays put in log mode.
    pub fn update_flow(&self) {
        let term = self.session.term.lock();
        let reading = self.mode == Mode::Log && term.offset() > 0;
        self.session.flow.set_room(reading.then(|| term.room()), term.cols());
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.session.flow.log.store(mode == Mode::Log, Ordering::Release);
        self.ease.switch(mode == Mode::Auto);
        self.update_flow();
        self.dirty = true;
    }

    pub fn resize(&mut self, size: Size, cell: (usize, usize)) {
        let glyphs = cell != self.cell;
        if glyphs {
            self.cell = cell;
            self.session.graphics.lock().unwrap().cell = (cell.0 as u32, cell.1 as u32);
        }
        if size != self.size || glyphs {
            self.size = size;
            self.dirty = true;
            self.session.term.lock().resize(size);
            self.session.pty.send(Input::Resize(window_size(size, cell)));
            // What was packed may be somewhere else now.
            self.save_at = Some(Instant::now() + Duration::from_millis(200));
            self.update_flow();
        }
    }

    /// See what it is doing.
    pub fn look_ahead(&mut self) {
        let (name, dir) = front(&self.session.file);
        (self.front, self.dir) = (name.unwrap_or_default(), dir.or(self.dir.take()));
    }

    /// What is not in the session itself.
    pub fn describe(&self) -> Value {
        json!({ "mode": self.mode.name(), "dir": self.dir, "front": self.front })
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        self.session.pty.send(Input::Bytes(bytes.into()));
    }

    /// Send user input: also jumps to the bottom and clears the selection.
    pub fn input(&mut self, bytes: Cow<'static, [u8]>) {
        // Something and then Enter, at the shell, is a command. Its output is kept together.
        let entered = bytes.contains(&b'\r') && (self.typed || bytes.len() > 1);
        self.typed = !bytes.is_empty() && !bytes.ends_with(b"\r") || self.typed && !bytes.contains(&b'\r');
        self.error = None;
        let mut t = self.session.term.lock();
        if entered && rutty_term::at_shell(&self.session.file) {
            t.entered();
        }
        if t.offset() != 0 {
            t.scroll(Scroll::Bottom);
            self.dirty = true;
        }
        self.dirty |= t.selection.take().is_some();
        drop(t);
        self.update_flow();
        self.write(bytes);
    }

    pub fn scroll(&mut self, s: Scroll) {
        self.session.term.lock().scroll(s);
        self.dirty = true;
        self.update_flow();
    }
}
