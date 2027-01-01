//! What to do with a lot of output at once: how often to draw it, and whether to wait for a
//! reader who has scrolled back.
use polling::{Event, PollMode, Poller};
use std::fs::File;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    /// Like `Live`, but only ten times a second while programs wait for a processor.
    Auto,
    /// Draw it as it streams, at the configured rate.
    Live,
    /// Skip to the end of a big dump; what went by is in the scrollback.
    Jump,
    /// Follow the end. Scrolled back, nothing moves and nothing gets lost: once the scrollback
    /// is full, output waits, and comes in as fast as the reader scrolls towards it.
    Log,
}

impl Mode {
    pub const NAMES: [(&str, Mode); 4] = [("auto", Mode::Auto), ("live", Mode::Live), ("jump", Mode::Jump), ("log", Mode::Log)];

    pub fn parse(s: &str) -> Option<Mode> {
        Self::NAMES.iter().find(|n| n.0 == s).map(|n| n.1)
    }
    pub fn name(self) -> &'static str {
        Self::NAMES.iter().find(|n| n.1 == self).map_or("", |n| n.0)
    }
    pub fn next(self) -> Mode {
        let at = Self::NAMES.iter().position(|n| n.1 == self).unwrap_or(0);
        Self::NAMES[(at + 1) % 4].1
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Rate {
    /// Times the display's refresh rate.
    Refresh(f32),
    Fps(f32),
    Uncapped,
}

impl Rate {
    /// "vsync", "2x", "120" or "uncapped".
    pub fn parse(s: &str) -> Option<Rate> {
        let positive = |v: &str| v.parse::<f32>().ok().filter(|f| *f > 0.0 && f.is_finite());
        match s {
            "vsync" => Some(Rate::Refresh(1.0)),
            "uncapped" => Some(Rate::Uncapped),
            _ => match s.strip_suffix('x') {
                Some(n) => positive(n).map(Rate::Refresh),
                None => positive(s).map(|f| Rate::Fps(f.max(1.0))),
            },
        }
    }

    /// Seconds between frames, and whether that outruns the display.
    pub fn interval(self, hz: f32) -> (f32, bool) {
        match self {
            // The compositor's frame callbacks already pace this.
            Rate::Refresh(n) if n == 1.0 => (0.0, false),
            Rate::Refresh(n) => (1.0 / (n * hz), n > 1.0),
            Rate::Fps(f) => (1.0 / f, f > hz),
            Rate::Uncapped => (0.0, true),
        }
    }
}

const FREE: i64 = i64::MAX;
/// Most bytes one read returns while someone is reading back, so also most lines.
pub const STEP: usize = 4096;

/// Shared between the thread reading the PTY and the window.
#[derive(Default)]
pub struct Flow {
    /// Bytes read so far.
    pub bytes: AtomicU64,
    /// Lines that may still arrive before the text on screen would fall out of the scrollback.
    budget: AtomicI64,
    frozen: AtomicBool,
    pub log: AtomicBool,
    cols: AtomicI64,
    /// Lines read that the terminal may not have parsed yet.
    unparsed: AtomicI64,
    poll: Mutex<Poll>,
}

#[derive(Default)]
struct Poll {
    to: Option<(Arc<Poller>, File)>,
    /// What the PTY loop asked to be told about.
    wanted: Option<Event>,
    held: bool,
}

impl Flow {
    pub fn new() -> Arc<Flow> {
        let f = Flow::default();
        f.budget.store(FREE, Release);
        Arc::new(f)
    }

    /// Remember what the PTY loop registers for, and keep reading switched off while held.
    pub fn registered(&self, poller: &Arc<Poller>, pty: Option<File>, mut e: Event) -> Event {
        let mut p = self.poll.lock().unwrap();
        e.key = 0;
        p.wanted = Some(e);
        if let Some(f) = pty {
            p.to = Some((poller.clone(), f));
        }
        e.readable &= !p.held;
        e
    }

    fn hold(&self, held: bool) {
        let mut p = self.poll.lock().unwrap();
        if p.held == held {
            return;
        }
        p.held = held;
        if let (Some((poller, pty)), Some(mut e)) = (&p.to, p.wanted) {
            e.readable &= !held;
            let _ = poller.modify_with_mode(pty, e, PollMode::Level);
        }
    }

    /// `room`: lines the scrollback can take before the reader's place is lost; None if nobody
    /// is reading back.
    pub fn set_room(&self, room: Option<usize>, cols: usize) {
        self.cols.store(cols.max(1) as i64, Release);
        self.frozen.store(room.is_some(), Release);
        let budget = room.map_or(FREE, |r| r as i64 - STEP as i64 - self.unparsed.load(Acquire));
        self.budget.store(budget, Release);
        self.hold(budget <= 0);
    }

    /// How much may be read now, given `unparsed` bytes already waiting; 0 means not yet.
    pub fn allowance(&self, unparsed: usize) -> usize {
        if unparsed == 0 {
            self.unparsed.store(0, Release);
        }
        if self.frozen.load(Acquire) {
            if unparsed > 0 {
                return 0; // one step at a time, so the count stays honest
            }
            if self.budget.load(Acquire) <= 0 {
                self.hold(true);
                return 0;
            }
            return STEP;
        }
        // Never let much pile up, or a reader who starts scrolling would lose their place to it.
        if self.log.load(Acquire) && unparsed >= 64 << 10 { 0 } else { usize::MAX }
    }

    pub fn read(&self, b: &[u8]) {
        self.bytes.fetch_add(b.len() as u64, Relaxed);
        if self.log.load(Acquire) {
            let lines = memchr::memchr_iter(b'\n', b).count() as i64 + b.len() as i64 / self.cols.load(Acquire).max(1);
            self.unparsed.fetch_add(lines, AcqRel);
            if self.frozen.load(Acquire) {
                self.budget.fetch_sub(lines, AcqRel);
            }
        }
    }

    #[cfg(test)]
    pub fn held(&self) -> bool {
        self.poll.lock().unwrap().held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates() {
        assert_eq!(Rate::parse("vsync"), Some(Rate::Refresh(1.0)));
        assert_eq!(Rate::parse("2x").unwrap().interval(100.0), (0.005, true));
        assert_eq!(Rate::parse("50").unwrap().interval(100.0), (0.02, false));
        assert_eq!(Rate::parse("uncapped").unwrap().interval(60.0), (0.0, true));
        assert!(["", "x", "0", "-3", "nan", "fast"].iter().all(|s| Rate::parse(s).is_none()));
    }

    #[test]
    fn reader_holds_output() {
        let f = Flow::new();
        f.log.store(true, Release);
        assert_eq!(f.allowance(0), usize::MAX);
        f.set_room(Some(STEP + 5), 80);
        assert_eq!((f.allowance(0), f.allowance(9)), (STEP, 0));
        f.read(b"a\nb\nc\nd\ne\n");
        assert_eq!((f.allowance(0), f.held()), (0, true));
        f.set_room(Some(STEP + 3), 80); // scrolled three lines closer
        assert_eq!((f.allowance(0), f.held()), (STEP, false));
        f.set_room(None, 80);
        assert_eq!(f.allowance(0), usize::MAX);
    }
}
