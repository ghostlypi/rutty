//! Out of the way while the computer is busy: output is read as always, and all of it is kept, but
//! drawn ten times a second. Each frame costs the compositor more than us, and a compiler both.
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};

const LOOK: Duration = Duration::from_millis(250);
/// So long after the last sign of it the computer still counts as busy.
const CALM: Duration = Duration::from_secs(2);
/// Time between frames then. Ten a second cost a busy computer next to nothing, the 165 of a fast
/// display one compiler in twenty.
const FRAME: Duration = Duration::from_millis(100);
/// Output that goes on for this long is a stream, until it pauses for as long.
const STREAM: Duration = Duration::from_millis(500);
/// What somebody does is followed at full speed, for so long after.
const TOUCH: Duration = Duration::from_millis(500);

enum Source {
    /// Microseconds during which something had to wait for a processor: nothing until all are taken.
    Pressure(File),
    /// Systems without that: how many threads want to run now, and the number of processors.
    Running(File, u64),
}

/// Whether programs have to wait for a processor. Only looks when asked, so it costs nothing else.
struct Load {
    source: Option<Source>,
    last: Option<(Instant, u64)>,
    until: Option<Instant>,
}

impl Load {
    fn new() -> Load {
        // The variable is for the tests, which also run on busy computers.
        let pressure = std::env::var_os("RUTTY_PRESSURE").unwrap_or("/proc/pressure/cpu".into());
        let pressure = File::open(&pressure).ok().filter(|f| total(&read(f)).is_some()).map(Source::Pressure);
        let source = pressure.or_else(|| {
            // SAFETY: only asks for a number.
            let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
            Some(Source::Running(File::open("/proc/loadavg").ok()?, u64::try_from(n).ok()?))
        });
        Load { source, last: None, until: None }
    }

    fn busy(&mut self, now: Instant) -> bool {
        if self.last.is_none_or(|l| now - l.0 >= LOOK) {
            let value = match &self.source {
                Some(Source::Pressure(f)) => total(&read(f)),
                Some(Source::Running(f, _)) => running(&read(f)),
                None => None,
            };
            self.look(now, value.unwrap_or(0));
        }
        self.until.is_some_and(|t| now < t)
    }

    fn look(&mut self, now: Instant, value: u64) {
        let last = self.last.replace((now, value));
        let busy = match (&self.source, last) {
            (Some(Source::Running(_, processors)), _) => value > *processors,
            // A twentieth of the time.
            (_, Some((then, old))) => value.saturating_sub(old) as u128 * 20 > (now - then).as_micros(),
            _ => false,
        };
        if busy {
            self.until = Some(now + CALM);
        }
    }
}

fn read(f: &File) -> String {
    let mut b = [0; 256];
    let n = f.read_at(&mut b, 0).unwrap_or(0);
    String::from_utf8_lossy(&b[..n]).into_owned()
}

fn total(pressure: &str) -> Option<u64> {
    pressure.lines().next()?.strip_prefix("some ")?.split_once("total=")?.1.parse().ok()
}

fn running(loadavg: &str) -> Option<u64> {
    loadavg.split(' ').nth(3)?.split_once('/')?.0.parse().ok()
}

pub struct Ease {
    load: Load,
    on: bool,
    touched: Option<Instant>,
    /// When the output began that came without a pause, and when the last of it came.
    stream: Option<(Instant, Instant)>,
    born: Instant,
    /// Which frame of the tire goes with the next one, to say that they are fewer than usual.
    pub tire: Option<u32>,
}

impl Ease {
    pub fn new(on: bool) -> Ease {
        Ease { load: Load::new(), on, touched: None, stream: None, born: Instant::now(), tire: None }
    }

    pub fn switch(&mut self, on: bool) {
        (self.on, self.tire) = (on, None);
    }

    /// Somebody uses the window.
    pub fn touch(&mut self) {
        self.touched = Some(Instant::now());
    }

    /// Not to draw before this time. None: as if there was nothing else to do. `new`: output came
    /// since the last time. Programs that fill the screen get no tire on it.
    pub fn next(&mut self, now: Instant, drawn: Instant, new: bool, full_screen: bool) -> Option<Instant> {
        if new {
            let goes_on = self.stream.filter(|s| now < s.1 + STREAM);
            self.stream = Some((goes_on.map_or(now, |s| s.0), now));
        }
        if !self.on || !self.load.busy(now) {
            self.tire = None;
            return None;
        }
        self.tire = (self.streams(now) && !full_screen).then(|| ((now - self.born).as_millis() / FRAME.as_millis()) as u32);
        let touched = self.touched.is_some_and(|t| now < t + TOUCH);
        (!touched).then(|| drawn + FRAME)
    }

    /// Output goes on and on.
    pub fn streams(&self, now: Instant) -> bool {
        self.stream.is_some_and(|(from, last)| last >= from + STREAM && now < last + STREAM)
    }

    /// When to ask again although nothing comes: the tire rolls, and must not outlive the stream.
    pub fn after_drawing(&self, now: Instant) -> Option<Instant> {
        self.tire.map(|_| now + FRAME)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn reads_what_linux_says() {
        let p = "some avg10=12.00 avg60=0.10 avg300=0.00 total=1151183395\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=7\n";
        assert_eq!((total(p), total("")), (Some(1151183395), None));
        assert_eq!((running("0.20 0.18 0.12 25/3104 11206\n"), running("x")), (Some(25), None));
    }

    #[test]
    fn busy_when_programs_wait() {
        let mut l = Load { source: None, last: None, until: None };
        let t = Instant::now();
        let busy = |l: &Load, n| l.until.is_some_and(|u| t + ms(n) < u);
        l.look(t, 5_000_000);
        assert!(!busy(&l, 0), "one number says nothing");
        l.look(t + ms(1000), 5_040_000);
        assert!(!busy(&l, 1000), "a little is normal");
        l.look(t + ms(1250), 5_060_000);
        assert!(busy(&l, 1250) && busy(&l, 3200) && !busy(&l, 3300));
        l.source = Some(Source::Running(File::open("/dev/null").unwrap(), 4));
        l.look(t + ms(5000), 4);
        assert!(!busy(&l, 5000));
        l.look(t + ms(5250), 5);
        assert!(busy(&l, 5250));
    }

    /// Output at these times, in ms: when it is drawn, and whether with the tire.
    fn drawn(ease: &mut Ease, start: Instant, output: &[u64], full_screen: bool) -> Vec<(u64, bool)> {
        let (mut frames, mut due, mut last, mut new) = (vec![], None, start - ms(5000), false);
        for t in 0..9000 {
            let time = start + ms(t);
            let came = output.contains(&t);
            new |= came;
            if !came && due.is_none_or(|d| d > time) {
                continue;
            }
            match ease.next(time, last, new, full_screen) {
                Some(at) if at > time => due = Some(at),
                _ => {
                    frames.push((t, ease.tire.is_some()));
                    (last, due) = (time, ease.after_drawing(time));
                }
            }
            new = false;
        }
        frames
    }

    #[test]
    fn ten_frames_a_second_and_always_the_end() {
        let start = Instant::now();
        let busy = || Ease { load: Load { source: None, last: Some((start + ms(60_000), 0)), until: Some(start + ms(60_000)) }, born: start, ..Ease::new(true) };
        let stream: Vec<u64> = (0..2000).step_by(10).collect();
        let all = drawn(&mut busy(), start, &stream, false);
        assert!(all.iter().take(20).map(|f| f.0).eq((0..2000).step_by(100)), "{all:?}");
        // It rolls from when this is clearly a stream until it is clearly over, and then goes.
        let rolls: Vec<u64> = all.iter().filter(|f| f.1).map(|f| f.0).collect();
        assert!((500..=600).contains(&rolls[0]) && (2400..2500).contains(rolls.last().unwrap()), "{all:?}");
        assert!(!all.last().unwrap().1 && all.last().unwrap().0 < 2600, "{all:?}");
        // What comes alone is drawn when it comes, and a second part soon after.
        assert_eq!(drawn(&mut busy(), start, &[0, 1500, 1510], false), [(0, false), (1500, false), (1600, false)]);
        assert!(drawn(&mut busy(), start, &stream, true).iter().all(|f| !f.1));
        // At full speed when switched off, when not busy, and for somebody who types.
        let mut touched = busy();
        touched.touched = Some(start + ms(9000));
        let calm = Ease { load: Load { source: None, last: Some((start + ms(60_000), 0)), until: None }, ..Ease::new(true) };
        for mut e in [Ease { on: false, ..busy() }, calm, touched] {
            assert!(drawn(&mut e, start, &stream, false).len() >= stream.len());
        }
    }
}
