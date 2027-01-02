//! A program in its terminal, apart from any window: a window shows it, and the keeper has it while
//! there is none.
use crate::config::Config;
use crate::flow::Flow;
use crate::graphics::{self, Graphics};
use crate::layout::Id;
use polling::{Event as PollEvent, Poller};
use rutty_term::save::{FORMAT, In, Out, Vault};
use rutty_term::{Child, Command, Config as TermConfig, Event as TermEvent, FairMutex, Input, Listener, Sender, Size, Tap, Term};
use std::fs::File;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Takes what a terminal has to say.
pub type Tell = Arc<dyn Fn(Id, TermEvent) + Send + Sync>;

/// Forwards a terminal's events; wakeups collapse into one until somebody had a look.
#[derive(Clone)]
pub struct Proxy {
    id: Id,
    tell: Tell,
    pending: Arc<AtomicBool>,
    graphics: graphics::Shared,
}

impl Listener for Proxy {
    fn event(&self, event: TermEvent) {
        if matches!(event, TermEvent::Wakeup) && self.pending.swap(true, Ordering::AcqRel) {
            return;
        }
        // Markers the graphics filter left in the stream; see graphics.rs.
        let ours = match &event {
            TermEvent::Copy { text, .. } => self.graphics.lock().unwrap().marker(text),
            TermEvent::Reply(s) => self.graphics.lock().unwrap().cursor_report(s),
            _ => false,
        };
        if !ours {
            (self.tell)(self.id, event);
        }
    }
}

/// Takes image commands out of a program's output, and holds it back for a reader.
struct Tapped {
    id: Id,
    filter: graphics::Filter<File>,
    flow: Arc<Flow>,
}

thread_local! {
    /// The session whose output this thread reads.
    pub static READS: std::cell::Cell<Option<Id>> = const { std::cell::Cell::new(None) };
}

impl Tap for Tapped {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        READS.set(Some(self.id));
        std::io::Read::read(&mut self.filter, buf)
    }
    fn idle(&self) -> bool {
        self.filter.idle()
    }
    fn waiting(&mut self, p: &Arc<Poller>, file: Option<File>, e: PollEvent) -> PollEvent {
        self.flow.registered(p, file, e)
    }
}

/// What it takes to go on with a session in another process.
pub struct Handles {
    /// Our end of its terminal.
    pub file: File,
    /// The program that it was started with.
    pub pidfd: OwnedFd,
    pub vault: File,
}

impl Handles {
    pub fn try_clone(&self) -> std::io::Result<Handles> {
        Ok(Handles { file: self.file.try_clone()?, pidfd: self.pidfd.try_clone()?, vault: self.vault.try_clone()? })
    }
}

pub struct Session {
    pub term: Arc<FairMutex<Term<Proxy>>>,
    pub pty: Sender,
    pub file: File,
    pidfd: OwnedFd,
    pub graphics: graphics::Shared,
    pub flow: Arc<Flow>,
    pub pending: Arc<AtomicBool>,
    /// None where memory cannot be shared like that, or if there is no keeper to share it with.
    vault: Option<Arc<Vault>>,
}

fn settings(cfg: &Config) -> TermConfig {
    TermConfig { history: cfg.history, commands: cfg.commands, memory: cfg.memory << 20, graphemes: cfg.graphemes, sixel: true }
}

pub fn window_size(s: Size, (w, h): (usize, usize)) -> [u16; 4] {
    [s.cols as u16, s.lines as u16, w as u16, h as u16]
}

impl Session {
    /// Run a program. `text` is what an earlier session left, see `write_down`.
    pub fn start(id: Id, command: Command, size: Size, cell: (usize, usize), cfg: &Config, text: Option<&[u8]>, shared: bool, tell: Tell) -> Result<Session, String> {
        let proxy = Proxy { id, tell, pending: Arc::default(), graphics: Graphics::new() };
        let vault = Vault::new().ok().filter(|_| shared);
        let old = text.and_then(|t| read(t, cfg, &proxy, &vault)).map(|mut t| {
            t.succeed();
            t.resize(size);
            t
        });
        let mut term = old.unwrap_or_else(|| Term::new(settings(cfg), size, proxy.clone()));
        if let Some(v) = &vault {
            term.share(v.clone());
        }
        let child = rutty_term::spawn(command, window_size(size, cell)).map_err(|e| e.to_string())?;
        Self::run(child, term, proxy, vault, cell, cfg)
    }

    /// Go on with one of another process.
    pub fn open(id: Id, handles: Handles, cfg: &Config, tell: Tell) -> Result<Session, String> {
        let proxy = Proxy { id, tell, pending: Arc::default(), graphics: Graphics::new() };
        let opened = Vault::open(handles.vault);
        let (vault, state) = opened.map_or((Vault::new().ok(), vec![]), |(v, s)| (Some(v), s));
        let term = read(&state, cfg, &proxy, &vault).unwrap_or_else(|| {
            // The program is more important than what it wrote.
            let mut t = Term::new(settings(cfg), Size { cols: 80, lines: 24 }, proxy.clone());
            vault.iter().for_each(|v| t.share(v.clone()));
            t
        });
        vault.iter().for_each(|v| v.read_all());
        let cell = proxy.graphics.lock().unwrap().cell;
        Self::run(Child::adopt(handles.file, handles.pidfd), term, proxy, vault, (cell.0 as usize, cell.1 as usize), cfg)
    }

    fn run(child: Child, term: Term<Proxy>, proxy: Proxy, vault: Option<Arc<Vault>>, cell: (usize, usize), cfg: &Config) -> Result<Session, String> {
        let text = |e: std::io::Error| e.to_string();
        let (file, pidfd) = child.handles().map_err(text)?;
        {
            let mut g = proxy.graphics.lock().unwrap();
            g.cell = (cell.0 as u32, cell.1 as u32);
            let [_, red, green, blue] = cfg.palette[257].to_be_bytes();
            g.background = [red, green, blue];
        }
        let (flow, graphics, pending) = (Flow::new(), proxy.graphics.clone(), proxy.pending.clone());
        let (id, tell) = (proxy.id, proxy.tell.clone());
        let reply = Box::new(move |s| tell(id, TermEvent::Reply(s)));
        let mut filter = graphics::Filter::new(file.try_clone().map_err(text)?, flow.clone(), graphics.clone(), reply);
        filter.start_at(term.modes().contains(rutty_term::Modes::ALT_SCREEN));
        let tap = Tapped { id, flow: flow.clone(), filter };
        let term = Arc::new(FairMutex::new(term));
        let pty = rutty_term::run(child, tap, term.clone(), proxy).map_err(text)?;
        Ok(Session { term, pty, file, pidfd, graphics, flow, pending, vault })
    }

    /// Where others find it if we are gone all of a sudden. And tidy up. Returns whether there is soon
    /// more of that to do, even if nothing comes.
    pub fn save(&self) -> bool {
        let Some(v) = &self.vault else { return self.term.lock().tidy() };
        // Output that waits to be packed goes there once, and not each time. The program can write meanwhile.
        let new = self.term.lock().unsaved();
        let mut new = new.into_iter().peekable();
        while new.peek().is_some() {
            // A little at a time, since it is there twice until it is taken.
            new.by_ref().take(16).for_each(|b| b.store(v));
            self.term.lock().take_stored();
        }
        let mut o = Out::default();
        o.num(FORMAT);
        let mut term = self.term.lock();
        let more = term.tidy();
        // What is let go after this may be in what we write now.
        let late = v.late();
        term.save(&mut o, false);
        self.graphics.lock().unwrap().save(&mut o);
        drop(term);
        match v.save_without(&o.0, late) {
            Ok(late) => more || late,
            Err(e) => {
                eprintln!("rutty: cannot save a session: {e}");
                more
            }
        }
    }

    pub fn handles(&self) -> Option<Handles> {
        Some(Handles { file: self.file.try_clone().ok()?, pidfd: self.pidfd.try_clone().ok()?, vault: self.vault.as_ref()?.file().try_clone().ok()? })
    }

    /// Stop reading, and leave it to somebody else. The program does not notice. False if that failed:
    /// then nobody can go on with it.
    pub fn leave(self) -> bool {
        let (done, wait) = std::sync::mpsc::channel();
        self.pty.send(Input::Stop(done));
        let stopped = wait.recv_timeout(std::time::Duration::from_secs(2)).is_ok();
        self.term.lock().pack();
        self.save();
        if let Some(v) = &self.vault {
            v.give_away();
        }
        stopped && self.vault.is_some()
    }

    /// Bytes that the program's output takes, without what will be much smaller soon.
    pub fn memory(&self) -> usize {
        self.term.lock().firm_memory()
    }
}

fn read(state: &[u8], cfg: &Config, proxy: &Proxy, vault: &Option<Arc<Vault>>) -> Option<Term<Proxy>> {
    let mut i = In(state);
    if !(1..=FORMAT).contains(&i.num()?) {
        return None;
    }
    let term = Term::load(&mut i, settings(cfg), proxy.clone(), vault.clone())?;
    proxy.graphics.lock().unwrap().load(&mut i);
    Some(term)
}

/// All of a session's text, on its own. `vault` is left as it is.
pub fn write_down(vault: File, cfg: &Config) -> Option<Vec<u8>> {
    let proxy = Proxy { id: 0, tell: Arc::new(|_, _| {}), pending: Arc::default(), graphics: Graphics::new() };
    let (vault, state) = Vault::peek(vault)?;
    let term = read(&state, cfg, &proxy, &Some(vault))?;
    let mut o = Out::default();
    o.num(FORMAT);
    term.save(&mut o, true);
    Graphics::new().lock().unwrap().save(&mut o);
    Some(o.0)
}

/// The program in the foreground of a terminal: its name and the folder it is in.
pub fn front(file: &File) -> (Option<String>, Option<std::path::PathBuf>) {
    // SAFETY: only asks.
    let (group, leader) = unsafe {
        use std::os::fd::AsRawFd;
        (libc::tcgetpgrp(file.as_raw_fd()), libc::tcgetsid(file.as_raw_fd()))
    };
    let name = std::fs::read_to_string(format!("/proc/{group}/comm")).ok().map(|s| s.trim_end().to_owned());
    let dir = [group, leader].iter().filter(|p| **p > 0).find_map(|p| std::fs::read_link(format!("/proc/{p}/cwd")).ok());
    (name, dir.filter(|d| d.is_dir()))
}
