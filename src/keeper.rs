//! What goes on without a window.
//!
//! One small process for all windows has another handle on each of their terminals and on the memory
//! with their text. While a window is there it does nothing. Once one is gone, closed or killed, it
//! reads on, and hands all of it to the next window. It ends with the last session.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]
use crate::config::{Config, Restore};
use crate::layout::{Id, Layout};
use crate::session::{Handles, Session, Tell, window_size, write_down};
use polling::{Event as Poll, Events, PollMode, Poller};
use rutty_term::save::FORMAT;
use rutty_term::{Event as TermEvent, Input};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A session that had nothing to say for so long is put away again.
const QUIET: Duration = Duration::from_secs(10);
/// How long after a change the file with all windows is written: if there are others, or if only
/// something about them is new, such as a folder.
const SOON: Duration = Duration::from_secs(3);
const SELDOM: Duration = Duration::from_secs(30);
/// How often text goes to disk while there is a window, if it is to survive the computer being off.
const WRITE: Duration = Duration::from_secs(120);

/// A new number for a pane or a window, unlike any other.
pub fn number() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    // JSON has whole numbers of 53 bits everywhere.
    std::hash::RandomState::new().build_hasher().finish() >> 12 | 1
}

/// Messages with open files, over a socket.
pub struct Wire {
    socket: UnixStream,
    sending: Mutex<()>,
}

impl Wire {
    fn new(socket: UnixStream) -> Wire {
        Wire { socket, sending: Mutex::new(()) }
    }

    fn send(&self, v: &Value, fds: &[BorrowedFd]) -> io::Result<()> {
        let body = v.to_string().into_bytes();
        let mut head = [0u8; 8];
        head[..4].copy_from_slice(&(body.len() as u32).to_le_bytes());
        head[4..].copy_from_slice(&(fds.len() as u32).to_le_bytes());
        let _one = self.sending.lock().unwrap();
        // SAFETY: all pointers are to our own variables, which live until the call is over.
        unsafe {
            let mut io = libc::iovec { iov_base: head.as_mut_ptr().cast(), iov_len: 8 };
            let mut room = [0u64; 16];
            let mut m: libc::msghdr = std::mem::zeroed();
            (m.msg_iov, m.msg_iovlen) = (&mut io, 1);
            if !fds.is_empty() {
                let raw: Vec<RawFd> = fds.iter().map(|f| f.as_raw_fd()).collect();
                let size = size_of_val(&raw[..]) as u32;
                m.msg_control = room.as_mut_ptr().cast();
                m.msg_controllen = libc::CMSG_SPACE(size) as _;
                let c = libc::CMSG_FIRSTHDR(&m);
                ((*c).cmsg_level, (*c).cmsg_type, (*c).cmsg_len) = (libc::SOL_SOCKET, libc::SCM_RIGHTS, libc::CMSG_LEN(size) as _);
                std::ptr::copy_nonoverlapping(raw.as_ptr().cast::<u8>(), libc::CMSG_DATA(c), size as usize);
            }
            loop {
                let n = libc::sendmsg(self.socket.as_raw_fd(), &m, SEND);
                if n == 8 {
                    break;
                }
                let e = io::Error::last_os_error();
                if n >= 0 || e.kind() != io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
        }
        (&self.socket).write_all(&body)
    }

    fn receive(&self) -> io::Result<(Value, Vec<OwnedFd>)> {
        let mut head = [0u8; 8];
        let mut fds = vec![];
        // SAFETY: as above, and the descriptors that arrive are nobody else's.
        let n = unsafe {
            let mut io = libc::iovec { iov_base: head.as_mut_ptr().cast(), iov_len: 8 };
            let mut room = [0u64; 16];
            let mut m: libc::msghdr = std::mem::zeroed();
            (m.msg_iov, m.msg_iovlen) = (&mut io, 1);
            (m.msg_control, m.msg_controllen) = (room.as_mut_ptr().cast(), size_of_val(&room) as _);
            let n = loop {
                let n = libc::recvmsg(self.socket.as_raw_fd(), &mut m, RECEIVE);
                if n >= 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                    break n;
                }
            };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            let mut c = libc::CMSG_FIRSTHDR(&m);
            while !c.is_null() {
                if ((*c).cmsg_level, (*c).cmsg_type) == (libc::SOL_SOCKET, libc::SCM_RIGHTS) {
                    let count = ((*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / size_of::<RawFd>();
                    let data = libc::CMSG_DATA(c).cast::<RawFd>();
                    fds.extend((0..count).map(|i| OwnedFd::from_raw_fd(data.add(i).read_unaligned())));
                }
                c = libc::CMSG_NXTHDR(&m, c);
            }
            n as usize
        };
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        (&self.socket).read_exact(&mut head[n..])?;
        let size = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        if size > 16 << 20 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut body = vec![0; size];
        (&self.socket).read_exact(&mut body)?;
        Ok((serde_json::from_slice(&body)?, fds))
    }

    fn give(&self, v: &Value, h: &Handles) -> io::Result<()> {
        use std::os::fd::AsFd;
        self.send(v, &[h.file.as_fd(), h.pidfd.as_fd(), h.vault.as_fd()])
    }
}

#[cfg(target_os = "linux")]
const SEND: i32 = libc::MSG_NOSIGNAL;
#[cfg(target_os = "linux")]
const RECEIVE: i32 = libc::MSG_CMSG_CLOEXEC;
#[cfg(not(target_os = "linux"))]
const SEND: i32 = 0;
#[cfg(not(target_os = "linux"))]
const RECEIVE: i32 = 0;

fn handles(fds: Vec<OwnedFd>) -> Option<Handles> {
    let [file, pidfd, vault] = <[OwnedFd; 3]>::try_from(fds).ok()?;
    Some(Handles { file: file.into(), pidfd, vault: vault.into() })
}

/// Where the keeper listens. None if there is none: the system cannot do it, or nobody wants it.
fn address() -> Option<PathBuf> {
    if cfg!(not(target_os = "linux")) {
        return None;
    }
    if let Some(p) = std::env::var_os("RUTTY_KEEPER") {
        return Some(PathBuf::from(p)).filter(|p| p.is_absolute());
    }
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("rutty/keeper")).filter(|p| p.is_absolute())
}

fn folder() -> Option<PathBuf> {
    let home = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state"));
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(home)?;
    Some(state.join("rutty"))
}

fn private(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

/// This program, also if an update has replaced it.
fn program() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or("rutty".into());
    let text = exe.to_string_lossy();
    match text.strip_suffix(" (deleted)") {
        Some(p) if Path::new(p).exists() => p.into(),
        Some(_) => "/proc/self/exe".into(),
        None => exe,
    }
}

fn version() -> [u64; 4] {
    let mut v = [FORMAT, 0, 0, 0];
    // A test cannot wait for the next version.
    let ours = std::env::var("RUTTY_VERSION").unwrap_or(env!("CARGO_PKG_VERSION").into());
    ours.split('.').zip(&mut v[1..]).for_each(|(s, n)| *n = s.parse().unwrap_or(0));
    v
}

// The side of a window.

/// Which window to show.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Want {
    /// One that was closed, if there is any.
    Any,
    This(u64),
    New,
}

/// A window as it was.
pub struct Stored {
    /// See `App::describe`.
    pub what: Value,
    pub panes: HashMap<Id, Stuff>,
}

/// What is there of a pane.
pub enum Stuff {
    Running(Handles),
    /// Its program is gone, but this is what was written.
    Text(Vec<u8>),
}

pub enum Message {
    /// There is a keeper now.
    Up(Link),
    /// And now there is not.
    Down,
    /// It wants to hear everything once more.
    Again,
    /// The other windows.
    Others(Vec<(u64, String)>),
    /// A pane that somebody moved here.
    Pane { id: Id, what: Value, handles: Handles },
}

/// The connection of a window.
#[derive(Clone)]
pub struct Link {
    wire: Arc<Wire>,
    pub key: u64,
}

impl Link {
    fn say(&self, v: Value) -> bool {
        self.wire.send(&v, &[]).is_ok()
    }
    pub fn add(&self, id: Id, s: &Session) -> bool {
        s.handles().is_some_and(|h| self.wire.give(&json!({ "do": "pane", "id": id }), &h).is_ok())
    }
    pub fn gone(&self, id: Id) {
        self.say(json!({ "do": "gone", "id": id }));
    }
    /// These are all.
    pub fn only(&self, ids: &[Id]) {
        self.say(json!({ "do": "only", "ids": ids }));
    }
    pub fn window(&self, what: &Value) {
        self.say(json!({ "do": "window", "what": what }));
    }
    /// The pane is to go on in another window, which may not exist yet. We must be done with it.
    pub fn pass(&self, id: Id, to: u64, what: Value) -> bool {
        self.say(json!({ "do": "pass", "id": id, "to": to, "what": what }))
    }

    /// Pass on all that it says from now on.
    pub fn listen(&self, tell: impl Fn(Message) + Send + 'static) {
        let wire = self.wire.clone();
        let _ = std::thread::Builder::new().name("keeper".into()).stack_size(256 << 10).spawn(move || {
            while let Ok((v, fds)) = wire.receive() {
                match v["do"].as_str() {
                    Some("others") => tell(Message::Others(
                        v["windows"].as_array().into_iter().flatten().filter_map(|w| Some((w[0].as_u64()?, w[1].as_str()?.to_owned()))).collect(),
                    )),
                    Some("again") => tell(Message::Again),
                    Some("pane") => if let (Some(id), Some(handles)) = (v["id"].as_u64(), handles(fds)) {
                        tell(Message::Pane { id, what: v["what"].clone(), handles });
                    },
                    _ => {}
                }
            }
            tell(Message::Down);
        });
    }
}

fn hello(cfg: &Config, key: u64, want: Want) -> Option<(Link, Option<Stored>, Vec<u64>)> {
    let socket = UnixStream::connect(address()?).ok()?;
    let wire = Wire::new(socket);
    let take = match want {
        Want::Any => json!("any"),
        Want::This(k) => json!(k),
        Want::New => Value::Null,
    };
    wire.send(&json!({ "do": "hello", "version": version(), "program": program(), "key": key, "take": take, "restore": cfg.restore.name(), "config": cfg.file }), &[]).ok()?;
    // Nobody waits for a keeper that hangs.
    wire.socket.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    let (v, _) = wire.receive().ok()?;
    if v["do"] != "welcome" || v["format"].as_u64()? > FORMAT {
        eprintln!("rutty: a newer rutty is running, so this window's programs end with it");
        return None;
    }
    let mut stored = None;
    let mut key = key;
    if let Some(what) = v.get("window").filter(|w| !w.is_null()) {
        key = v["key"].as_u64()?;
        let mut panes = HashMap::new();
        for _ in 0..v["panes"].as_u64()? {
            let (p, fds) = wire.receive().ok()?;
            let id = p["id"].as_u64()?;
            if let Some(h) = handles(fds) {
                panes.insert(id, Stuff::Running(h));
            } else if let Some(text) = p["text"].as_str().and_then(|t| std::fs::read(t).ok()) {
                panes.insert(id, Stuff::Text(text));
            }
        }
        stored = Some(Stored { what: what.clone(), panes });
    }
    wire.socket.set_read_timeout(None).ok()?;
    let more = v["more"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    Some((Link { wire: Arc::new(wire), key }, stored, more))
}

/// Start the keeper, if there can be one.
fn summon() -> bool {
    let Some(at) = address() else { return false };
    let null = std::process::Stdio::null;
    let mut c = std::process::Command::new(program());
    c.arg("--keeper").env("RUTTY_KEEPER", &at).current_dir("/").stdin(null()).stdout(null());
    if std::env::var_os("RUTTY_KEEPER").is_none() {
        c.env_remove("RUTTY_KEEPER");
        c.stderr(null());
    }
    // SAFETY: only async-signal-safe calls between fork and exec. It is nobody's child: that one ends at
    // once, so that there is nothing to wait for.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            match libc::fork() {
                0 => Ok(()),
                -1 => Err(io::Error::last_os_error()),
                _ => libc::_exit(0),
            }
        });
    }
    let Ok(mut child) = c.spawn() else { return false };
    let _ = child.wait();
    (0..200).any(|_| {
        std::thread::sleep(Duration::from_millis(5));
        UnixStream::connect(&at).is_ok()
    })
}

/// Before there is a window: the one to show, if it was there before, and others that wait for one.
pub fn arrive(cfg: &Config, want: Want) -> (Option<Link>, Option<Stored>, Vec<u64>) {
    let key = number();
    let none = (None, None, vec![]);
    if address().is_none() {
        return none;
    }
    let mut got = hello(cfg, key, want);
    if got.is_none() && want == Want::Any && cfg.restore != Restore::Off && folder().is_some_and(|f| f.join("windows.json").exists()) && summon() {
        got = hello(cfg, key, want);
    }
    // Somebody made room for it just now, and that may take a moment.
    for _ in 0..50 {
        if !matches!(want, Want::This(_)) || got.as_ref().is_none_or(|g| g.1.is_some()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        got = hello(cfg, key, want);
    }
    got.map_or(none, |(l, s, m)| (Some(l), s, m))
}

/// Whether windows can be closed without ending what is in them.
pub fn possible() -> bool {
    address().is_some()
}

/// A connection for a window that has none yet, with a keeper if need be. Takes a moment.
pub fn connect(cfg: &Config, key: u64) -> Option<Link> {
    let again = || hello(cfg, key, Want::New).map(|h| h.0);
    again().or_else(|| summon().then(again)?)
}

/// Open a window in a process of its own.
pub fn open_window(args: &[String]) {
    let null = std::process::Stdio::null;
    let mut c = std::process::Command::new(program());
    c.args(args).stdin(null()).stdout(null()).process_group(0);
    match c.spawn() {
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("rutty: cannot open a window: {e}"),
    }
}

// The side of the keeper.

/// The process at the other end. None if it is gone, or somebody else's, who cannot get here anyway.
#[cfg(target_os = "linux")]
fn peer(s: &UnixStream) -> Option<OwnedFd> {
    // SAFETY: our own variables, and a descriptor that is nobody else's.
    unsafe {
        let mut who: libc::ucred = std::mem::zeroed();
        let mut size = size_of::<libc::ucred>() as u32;
        let asked = libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut who).cast(), &mut size);
        if asked != 0 || who.uid != libc::getuid() {
            return None;
        }
        let fd = libc::syscall(libc::SYS_pidfd_open, who.pid, 0) as RawFd;
        (fd >= 0).then(|| OwnedFd::from_raw_fd(fd))
    }
}
#[cfg(not(target_os = "linux"))]
fn peer(_: &UnixStream) -> Option<OwnedFd> {
    None
}

fn wait_for_end(p: &OwnedFd) {
    let mut poll = libc::pollfd { fd: p.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // SAFETY: our own variable.
    while unsafe { libc::poll(&mut poll, 1, -1) } < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {}
}

fn has_ended(s: &UnixStream) -> bool {
    let Some(p) = peer(s) else { return true };
    let mut poll = libc::pollfd { fd: p.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // SAFETY: our own variable.
    unsafe { libc::poll(&mut poll, 1, 0) > 0 }
}

enum Event {
    New(UnixStream),
    Said(usize, Value, Vec<OwnedFd>),
    Left(usize),
    /// A session without a window wrote something, or ended.
    Stirred(Id),
    Term(Id, TermEvent),
    /// Reading it went wrong, in a way that should not happen.
    Broke(Id),
    /// The computer is about to be switched off, or somebody wants us gone.
    End,
}

struct Window {
    what: Value,
    client: Option<usize>,
    /// When it was closed: the last one comes back first.
    closed: u64,
}

struct Kept {
    window: u64,
    /// None if there is no program any more, since the computer was off.
    handles: Option<Handles>,
    /// While it is read from here.
    live: Option<Session>,
    bytes: u64,
    /// What is on disk, as of when.
    written: Option<std::time::SystemTime>,
}

struct Keeper {
    cfg: Config,
    restore: Restore,
    listener: UnixListener,
    lock: File,
    clients: HashMap<usize, Arc<Wire>>,
    next: usize,
    windows: BTreeMap<u64, Window>,
    sessions: HashMap<Id, Kept>,
    count: u64,
    to: Sender<Event>,
    poller: Arc<Poller>,
    /// Numbers of those that are watched, since the poller wants small ones.
    watched: HashMap<Id, usize>,
    names: Arc<Mutex<HashMap<usize, Id>>>,
    /// What the file says, for how many sessions, and when to write it again.
    saved: (String, usize),
    file_at: Option<Instant>,
    /// When to see which sessions have become quiet.
    tidy_at: Option<Instant>,
    write_at: Instant,
    writing: Option<std::thread::JoinHandle<()>>,
}

fn pidfd_key(n: usize) -> usize {
    n * 2 + 1
}

/// Be the keeper. `state` is what an older version hands over.
pub fn run(state: Option<RawFd>) -> Result<(), String> {
    let text = |e: io::Error| e.to_string();
    let at = address().ok_or("there is no folder for a keeper")?;
    let mut set = std::mem::MaybeUninit::uninit();
    // SAFETY: our own variable, and no other thread yet, so that all of them leave these to one.
    unsafe {
        libc::sigemptyset(set.as_mut_ptr());
        libc::sigaddset(set.as_mut_ptr(), libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, set.as_ptr(), std::ptr::null_mut());
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGINT, libc::SIG_IGN);
    }
    let old: Option<Value> = state.and_then(|fd| {
        // SAFETY: whoever started us gave us this one.
        let mut f = unsafe { File::from_raw_fd(fd) };
        io::Seek::seek(&mut f, io::SeekFrom::Start(0)).ok()?;
        serde_json::from_reader(f).ok()
    });
    let fd = |v: &Value| {
        let fd = v.as_i64()? as RawFd;
        // SAFETY: as above. It is not for programs that are started later.
        unsafe {
            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            Some(OwnedFd::from_raw_fd(fd))
        }
    };
    let (listener, lock) = match &old {
        Some(o) => (UnixListener::from(fd(&o["listener"]).ok_or("no listener")?), File::from(fd(&o["lock"]).ok_or("no lock")?)),
        None => {
            private(at.parent().ok_or("no folder")?).map_err(text)?;
            let lock = File::options().create(true).truncate(false).write(true).mode(0o600).open(at.with_extension("lock")).map_err(text)?;
            // SAFETY: a plain system call. There is one keeper: the others were late, and that is fine.
            if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                return Ok(());
            }
            // For whoever wants to stop it.
            let _ = lock.set_len(0).and_then(|()| writeln!(&lock, "{}", std::process::id()));
            let _ = std::fs::remove_file(&at);
            (UnixListener::bind(&at).map_err(text)?, lock)
        }
    };
    let (to, from) = channel();
    let mut k = Keeper {
        cfg: Config::load(None),
        restore: Restore::Off,
        listener,
        lock,
        clients: HashMap::new(),
        next: 1,
        windows: BTreeMap::new(),
        sessions: HashMap::new(),
        count: 1,
        to,
        poller: Arc::new(Poller::new().map_err(text)?),
        watched: HashMap::new(),
        names: Arc::default(),
        saved: Default::default(),
        file_at: None,
        tidy_at: None,
        write_at: Instant::now() + WRITE,
        writing: None,
    };
    k.restore = k.cfg.restore;
    k.threads(unsafe { set.assume_init() }).map_err(text)?;
    match old {
        Some(o) => k.resume(&o, fd),
        None => k.read_file(),
    }
    // A mistake in one session is not the end of the others.
    let (to, usual) = (Mutex::new(k.to.clone()), std::panic::take_hook());
    std::panic::set_hook(Box::new(move |info| {
        usual(info);
        if let Some(id) = crate::session::READS.get() {
            let _ = to.lock().unwrap().send(Event::Broke(id));
            loop {
                std::thread::park();
            }
        }
    }));
    k.serve(from)
}

impl Keeper {
    fn threads(&self, set: libc::sigset_t) -> io::Result<()> {
        let small = |name: &str| std::thread::Builder::new().name(name.into()).stack_size(128 << 10);
        let (listener, to) = (self.listener.try_clone()?, self.to.clone());
        small("arrivals")
            .spawn(move || for s in listener.incoming().flatten() {
                if to.send(Event::New(s)).is_err() {
                    break;
                }
            })?;
        let to = self.to.clone();
        small("end").spawn(move || {
            let mut n = 0;
            // SAFETY: our own variables.
            while unsafe { libc::sigwait(&set, &mut n) } == 0 {
                let _ = to.send(Event::End);
            }
        })?;
        let (to, poller, names) = (self.to.clone(), self.poller.clone(), self.names.clone());
        small("sessions").spawn(move || {
            let mut events = Events::new();
            loop {
                events.clear();
                if poller.wait(&mut events, None).is_err_and(|e| e.kind() != io::ErrorKind::Interrupted) {
                    return;
                }
                for e in events.iter() {
                    if let Some(id) = names.lock().unwrap().get(&(e.key / 2)) {
                        let _ = to.send(Event::Stirred(*id));
                    }
                }
            }
        })?;
        Ok(())
    }

    fn serve(mut self, from: Receiver<Event>) -> Result<(), String> {
        // Whoever started us says so right away.
        let mut until = Some(Instant::now() + Duration::from_secs(10));
        loop {
            let writes = self.restore == Restore::Text && !self.sessions.is_empty();
            let wake = [until, self.tidy_at, self.file_at, writes.then_some(self.write_at)].into_iter().flatten().min();
            let event = match wake {
                Some(t) => from.recv_timeout(t.saturating_duration_since(Instant::now())),
                None => from.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match event {
                Ok(Event::New(s)) => self.arrived(s),
                Ok(Event::Said(c, v, fds)) => {
                    until = None;
                    if v["do"] == "hello" && v["version"].as_array().is_some_and(|n| n.iter().filter_map(Value::as_u64).collect::<Vec<_>>() > version().to_vec()) {
                        self.replace(c, v, &from);
                        continue;
                    }
                    self.said(c, v, fds);
                }
                Ok(Event::Left(c)) => self.left(c),
                Ok(Event::Stirred(id)) => self.wake(id),
                Ok(Event::Term(id, e)) => self.term(id, e),
                Ok(Event::Broke(id)) => self.broke(id),
                Ok(Event::End) => {
                    self.put_away(true);
                    // At the end of a day many programs end just before us. That is not what somebody wanted,
                    // so then the file stays as it is.
                    if self.file_at.is_none() || self.sessions.len() >= self.saved.1 {
                        self.write_file(true);
                    }
                    self.write_texts(true);
                    return Ok(());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            let over = |t: Option<Instant>| t.is_some_and(|t| t <= Instant::now());
            if over(self.tidy_at) {
                self.put_away(false);
            }
            if over(self.file_at) {
                self.write_file(false);
            }
            if writes && over(Some(self.write_at)) {
                self.write_texts(false);
            }
            if self.clients.is_empty() && self.windows.is_empty() && until.is_none_or(|t| t <= Instant::now()) {
                // A window that comes right now would find us gone, and start another one.
                let _ = address().map(std::fs::remove_file);
                let _ = &self.lock;
                return Ok(());
            }
        }
    }

    fn arrived(&mut self, s: UnixStream) {
        let wire = Arc::new(Wire::new(s));
        // One that does not listen must not stop us.
        let _ = wire.socket.set_write_timeout(Some(Duration::from_secs(5)));
        self.hear(self.next, wire);
        self.next += 1;
    }

    fn hear(&mut self, n: usize, wire: Arc<Wire>) {
        self.clients.insert(n, wire.clone());
        let to = self.to.clone();
        let _ = std::thread::Builder::new().name("window".into()).stack_size(128 << 10).spawn(move || {
            while let Ok((v, fds)) = wire.receive() {
                if to.send(Event::Said(n, v, fds)).is_err() {
                    return;
                }
            }
            // It may be alive and only have trouble with us. Then it comes back, and until it is gone nobody
            // else may touch its sessions.
            let _ = wire.socket.shutdown(std::net::Shutdown::Both);
            if let Some(p) = peer(&wire.socket) {
                wait_for_end(&p);
            }
            let _ = to.send(Event::Left(n));
        });
    }

    fn window_of(&self, client: usize) -> Option<u64> {
        self.windows.iter().find(|w| w.1.client == Some(client)).map(|w| *w.0)
    }

    fn said(&mut self, c: usize, v: Value, fds: Vec<OwnedFd>) {
        let id = v["id"].as_u64();
        match v["do"].as_str() {
            Some("hello") => self.hello(c, &v),
            Some("pane") => if let (Some(id), Some(h), Some(w)) = (id, handles(fds), self.window_of(c)) {
                self.sessions.insert(id, Kept { window: w, handles: Some(h), live: None, bytes: 0, written: None });
                self.tell_others();
            },
            Some("only") => if let (Some(w), Some(ids)) = (self.window_of(c), v["ids"].as_array()) {
                let gone: Vec<Id> = self.sessions.iter().filter(|s| s.1.window == w && !ids.contains(&json!(s.0))).map(|s| *s.0).collect();
                gone.into_iter().for_each(|id| self.forget(id));
            },
            Some("gone") => if let Some(id) = id {
                self.forget(id);
                self.tell_others();
            },
            Some("window") => if let Some(w) = self.window_of(c).and_then(|w| self.windows.get_mut(&w)) {
                let named = w.what["title"] != v["what"]["title"];
                w.what = v["what"].clone();
                if named {
                    self.tell_others();
                }
                self.file_soon();
            },
            Some("pass") => if let (Some(id), Some(to)) = (id, v["to"].as_u64()) {
                self.pass(id, to, &v["what"]);
            },
            _ => {}
        }
    }

    fn hello(&mut self, c: usize, v: &Value) {
        if let Some(r) = v["restore"].as_str().and_then(Restore::parse) {
            self.restore = r;
        }
        if let Some(f) = v["config"].as_str() {
            self.cfg = Config::load(Some(f.into()));
        }
        // One that has just ended may not have been heard of yet.
        let ended: Vec<usize> = self.windows.values().filter_map(|w| w.client).filter(|n| *n != c && self.clients.get(n).is_none_or(|w| has_ended(&w.socket))).collect();
        ended.into_iter().for_each(|n| self.left(n));
        let waiting = |k: &Keeper| {
            let mut w: Vec<_> = k.windows.iter().filter(|w| w.1.client.is_none()).map(|w| (w.1.closed, *w.0)).collect();
            w.sort_unstable();
            w.into_iter().map(|w| w.1).collect::<Vec<_>>()
        };
        let take = match &v["take"] {
            Value::String(_) => waiting(self).pop(),
            n => n.as_u64().filter(|n| self.windows.get(n).is_some_and(|w| w.client.is_none())),
        };
        let Some(wire) = self.clients.get(&c).cloned() else { return };
        let mut welcome = json!({ "do": "welcome", "format": FORMAT, "more": [] });
        let Some(key) = take else {
            let key = v["key"].as_u64().unwrap_or_else(number);
            // One of ours that lost us comes back with what it had.
            let what = self.windows.get(&key).map_or(Value::Null, |w| w.what.clone());
            if v["take"].is_null() || v["take"].is_string() {
                self.windows.insert(key, Window { what, client: Some(c), closed: 0 });
            }
            let _ = wire.send(&welcome, &[]);
            return self.tell_others();
        };
        let ids: Vec<Id> = self.sessions.iter().filter(|s| s.1.window == key).map(|s| *s.0).collect();
        ids.iter().for_each(|id| self.rest(*id));
        let Some(w) = self.windows.get_mut(&key) else { return };
        w.client = Some(c);
        (welcome["window"], welcome["key"], welcome["panes"]) = (w.what.clone(), json!(key), json!(ids.len()));
        if v["take"].is_string() {
            welcome["more"] = json!(waiting(self));
        }
        let mut sent = wire.send(&welcome, &[]).is_ok();
        for id in &ids {
            let note = json!({ "do": "pane", "id": id, "text": self.text_file(*id) });
            sent &= match self.sessions.get(id).and_then(|s| s.handles.as_ref()) {
                Some(h) => wire.give(&note, h).is_ok(),
                None => wire.send(&note, &[]).is_ok(),
            };
        }
        if sent {
            // Those without a program get a new one from the window, and then come back to us.
            self.sessions.retain(|id, s| s.handles.is_some() || !ids.contains(id));
        } else {
            let _ = wire.socket.shutdown(std::net::Shutdown::Both);
        }
        self.tell_others();
    }

    /// The window is gone. What was in it is not.
    fn left(&mut self, c: usize) {
        self.clients.remove(&c);
        let Some(key) = self.window_of(c) else { return };
        self.count += 1;
        if let Some(w) = self.windows.get_mut(&key) {
            (w.client, w.closed) = (None, self.count);
        }
        let ids: Vec<Id> = self.sessions.iter().filter(|s| s.1.window == key).map(|s| *s.0).collect();
        // It may have been killed before it said so.
        let layout = self.windows.get(&key).and_then(|w| Layout::load(&w.what["layout"]));
        let known = layout.as_ref().map(Layout::ids).unwrap_or_default();
        if ids.is_empty() {
            self.windows.remove(&key);
        } else if let Some(w) = self.windows.get_mut(&key) {
            let mut l = layout.unwrap_or_else(|| Layout::new(ids[0]));
            ids.iter().filter(|i| !known.contains(i) && **i != ids[0]).for_each(|i| l.add_tab(*i));
            if !known.is_empty() && !known.contains(&ids[0]) {
                l.add_tab(ids[0]);
            }
            for i in known.iter().filter(|i| !ids.contains(i)) {
                l.remove(*i);
            }
            w.what["layout"] = l.save();
        }
        ids.iter().for_each(|id| self.watch(*id));
        self.file_soon();
        self.write_at = self.write_at.min(Instant::now() + Duration::from_secs(1));
        self.tell_others();
    }

    fn pass(&mut self, id: Id, to: u64, what: &Value) {
        let Some(s) = self.sessions.get_mut(&id) else { return };
        let Some(h) = s.handles.as_ref().and_then(|h| h.try_clone().ok()) else { return };
        s.window = to;
        match self.windows.get(&to).map(|w| w.client) {
            Some(Some(c)) => {
                if let Some(w) = self.clients.get(&c) && w.give(&json!({ "do": "pane", "id": id, "what": what }), &h).is_err() {
                    let _ = w.socket.shutdown(std::net::Shutdown::Both);
                }
            }
            Some(None) => {
                if let Some(w) = self.windows.get_mut(&to) && let Some(mut l) = Layout::load(&w.what["layout"]) {
                    l.add_tab(id);
                    w.what["layout"] = l.save();
                    w.what["panes"][id.to_string()] = what.clone();
                }
                self.watch(id);
            }
            None => {
                self.count += 1;
                let mut panes = serde_json::Map::new();
                panes.insert(id.to_string(), what.clone());
                let what = json!({ "layout": Layout::new(id).save(), "panes": panes, "title": what["title"] });
                self.windows.insert(to, Window { what, client: None, closed: self.count });
                self.watch(id);
            }
        }
        self.tell_others();
        self.file_soon();
    }

    /// Wait for it to say something. Until then there is nothing to do, and no memory to use.
    fn watch(&mut self, id: Id) {
        let Some(h) = self.sessions.get(&id).and_then(|s| s.handles.as_ref()) else { return };
        if self.watched.contains_key(&id) {
            return;
        }
        let n = self.next;
        self.next += 1;
        self.names.lock().unwrap().insert(n, id);
        // SAFETY: both stay open until `unwatch`.
        unsafe {
            let _ = self.poller.add_with_mode(&h.file, Poll::readable(n * 2), PollMode::Oneshot);
            let _ = self.poller.add_with_mode(&h.pidfd, Poll::readable(pidfd_key(n)), PollMode::Oneshot);
        }
        self.watched.insert(id, n);
    }

    fn unwatch(&mut self, id: Id) {
        if let (Some(n), Some(h)) = (self.watched.remove(&id), self.sessions.get(&id).and_then(|s| s.handles.as_ref())) {
            let _ = self.poller.delete(&h.file);
            let _ = self.poller.delete(&h.pidfd);
            self.names.lock().unwrap().remove(&n);
        }
    }

    /// Read on where the window stopped.
    fn wake(&mut self, id: Id) {
        if !self.watched.contains_key(&id) {
            return;
        }
        self.unwatch(id);
        let to = self.to.clone();
        let tell: Tell = Arc::new(move |id, e| drop(to.send(Event::Term(id, e))));
        let Some(s) = self.sessions.get_mut(&id) else { return };
        let Some(h) = s.handles.as_ref().and_then(|h| h.try_clone().ok()) else { return };
        match Session::open(id, h, &self.cfg, tell) {
            Ok(live) => {
                s.live = Some(live);
                self.tidy_at.get_or_insert(Instant::now() + QUIET);
                self.budget();
            }
            Err(e) => eprintln!("rutty: cannot go on with a session: {e}"),
        }
    }

    /// The thread that read it stands still, maybe with a lock. Go on without it, from what was last saved.
    fn broke(&mut self, id: Id) {
        if let Some(s) = self.sessions.get_mut(&id) {
            std::mem::forget(s.live.take());
        }
        self.watch(id);
    }

    /// Stop reading.
    fn rest(&mut self, id: Id) {
        self.unwatch(id);
        if let Some(s) = self.sessions.get_mut(&id) && let Some(live) = s.live.take() {
            live.leave();
        }
    }

    /// Those that are quiet need no memory. Or all of them.
    fn put_away(&mut self, all: bool) {
        let mut quiet = vec![];
        for (id, s) in &mut self.sessions {
            if let Some(l) = &s.live {
                let bytes = l.flow.bytes.load(std::sync::atomic::Ordering::Relaxed);
                if all || std::mem::replace(&mut s.bytes, bytes) == bytes {
                    quiet.push(*id);
                } else {
                    l.save();
                }
            }
        }
        for id in quiet {
            self.rest(id);
            if !all {
                self.watch(id);
            }
        }
        self.tidy_at = self.sessions.values().any(|s| s.live.is_some()).then(|| Instant::now() + QUIET);
        self.budget();
    }

    /// All sessions together get as much memory as the settings say.
    /// A window has its own memory, also while it is closed.
    fn budget(&self) {
        let all = self.cfg.memory << 20;
        for window in self.windows.keys() {
            let mut live: Vec<_> = self.sessions.values().filter(|s| s.window == *window).filter_map(|s| s.live.as_ref()).map(|l| (l, l.memory())).collect();
            // Nobody looks at any of them, so the short ones stay whole.
            live.sort_by_key(|l| l.1);
            for ((keep, most), (l, used)) in share(all, &live.iter().map(|l| l.1).collect::<Vec<_>>()).into_iter().zip(live) {
                let mut term = l.term.lock();
                term.set_memory(if keep < used { keep } else { most }, rutty_term::lax(all));
                let less = keep < used && term.shrink(keep);
                drop(term);
                if less {
                    l.save();
                }
            }
        }
    }

    fn term(&mut self, id: Id, e: TermEvent) {
        let Some(l) = self.sessions.get(&id).and_then(|s| s.live.as_ref()) else { return };
        let write = |s: String| l.pty.send(Input::Bytes(s.into_bytes().into()));
        match e {
            TermEvent::Wakeup => {
                l.pending.store(false, std::sync::atomic::Ordering::Release);
                let mut g = l.graphics.lock().unwrap();
                if g.crowded() {
                    drop(g);
                    // In this order, as everywhere.
                    let mut t = l.term.lock();
                    g = l.graphics.lock().unwrap();
                    g.drop_unused(t.links());
                }
            }
            // Questions are answered as a window would.
            TermEvent::Reply(s) => write(s),
            TermEvent::Color { index, prefix, end } => {
                let set = l.term.lock().color(index);
                let [_, r, g, b] = set.unwrap_or(self.cfg.palette[index]).to_be_bytes();
                write(format!("\x1b]{prefix};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}{end}"));
            }
            TermEvent::PixelSize | TermEvent::ImageSize => {
                let t = l.term.lock();
                let size = rutty_term::Size { cols: t.cols(), lines: t.lines() };
                drop(t);
                let (w, h) = l.graphics.lock().unwrap().cell;
                let [cols, lines, w, h] = window_size(size, (w as usize, h as usize)).map(u32::from);
                write(match e {
                    TermEvent::PixelSize => format!("\x1b[4;{};{}t", lines * h, cols * w),
                    _ => format!("\x1b[?2;0;{};{}S", cols * w, lines * h),
                });
            }
            TermEvent::Paste { prefix, end, .. } => write(format!("\x1b]{prefix}{end}")),
            TermEvent::Exit => {
                self.forget(id);
                self.file_soon();
                self.tell_others();
            }
            _ => {}
        }
    }

    /// It has ended.
    fn forget(&mut self, id: Id) {
        self.unwatch(id);
        let Some(s) = self.sessions.remove(&id) else { return };
        if let Some(f) = self.text_file(id) {
            let _ = std::fs::remove_file(f);
        }
        if let Some(w) = self.windows.get_mut(&s.window) && w.client.is_none() {
            let left = Layout::load(&w.what["layout"]).and_then(|mut l| l.remove(id).then(|| l.save()));
            match left {
                Some(l) => w.what["layout"] = l,
                None => drop(self.windows.remove(&s.window)),
            }
        }
    }

    fn tell_others(&self) {
        let titled = |w: (&u64, &Window)| json!([w.0, w.1.what["title"].as_str().unwrap_or("rutty")]);
        for (key, w) in &self.windows {
            let Some(wire) = w.client.and_then(|c| self.clients.get(&c)) else { continue };
            let others: Vec<Value> = self.windows.iter().filter(|o| o.0 != key && o.1.client.is_some()).map(titled).collect();
            let _ = wire.send(&json!({ "do": "others", "windows": others }), &[]);
        }
    }

    // What is left once the computer was off.

    fn text_file(&self, id: Id) -> Option<PathBuf> {
        Some(folder()?.join(format!("{id}.text")))
    }

    /// The file is out of date. Not at once: disks are busy enough, and see `Event::End`.
    fn file_soon(&mut self) {
        if self.restore != Restore::Off || !self.saved.0.is_empty() {
            let at = Instant::now() + if self.sessions.len() == self.saved.1 { SELDOM } else { SOON };
            self.file_at = Some(self.file_at.map_or(at, |t| t.min(at)));
        }
    }

    fn write_file(&mut self, last: bool) {
        self.file_at = None;
        let Some(dir) = folder() else { return };
        let file = dir.join("windows.json");
        if self.restore == Restore::Off || self.windows.is_empty() {
            self.saved = Default::default();
            let _ = std::fs::remove_file(file);
            return;
        }
        let all: Vec<Value> = self.windows.iter().filter(|w| !w.1.what.is_null()).map(|(k, w)| json!({ "key": k, "what": w.what, "closed": w.closed })).collect();
        let text = json!({ "windows": all }).to_string();
        if text == self.saved.0 || all.is_empty() {
            return;
        }
        if private(&dir).and_then(|()| replace_file(&file, text.as_bytes(), last)).is_ok() {
            self.saved = (text, self.sessions.len());
        }
    }

    fn read_file(&mut self) {
        let Some(dir) = folder().filter(|_| self.restore != Restore::Off) else { return };
        let Ok(text) = std::fs::read(dir.join("windows.json")) else { return };
        let Ok(v) = serde_json::from_slice::<Value>(&text) else { return };
        for w in v["windows"].as_array().into_iter().flatten() {
            let (Some(key), Some(l)) = (w["key"].as_u64(), Layout::load(&w["what"]["layout"])) else { continue };
            self.count = self.count.max(w["closed"].as_u64().unwrap_or(0));
            self.windows.insert(key, Window { what: w["what"].clone(), client: None, closed: w["closed"].as_u64().unwrap_or(0) });
            for id in l.ids() {
                self.sessions.insert(id, Kept { window: key, handles: None, live: None, bytes: 0, written: None });
            }
        }
        // Text of sessions that are no more, in case the last keeper had no time for it.
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let id = f.file_name().to_str().and_then(|n| n.strip_suffix(".text")?.parse::<Id>().ok());
            if id.is_some_and(|id| !self.sessions.contains_key(&id)) {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }

    /// What changed since the last time goes to disk, on a thread that gives way to everything else.
    fn write_texts(&mut self, now: bool) {
        self.write_at = Instant::now() + WRITE;
        if self.restore != Restore::Text || self.writing.as_ref().is_some_and(|w| !w.is_finished()) && !now {
            return;
        }
        if let Some(w) = self.writing.take() {
            let _ = w.join();
        }
        let Some(dir) = folder().filter(|d| private(d).is_ok()) else { return };
        let mut jobs = vec![];
        for (id, s) in &mut self.sessions {
            if s.live.is_some() {
                s.live.iter().for_each(|l| {
                    l.save();
                });
            }
            let Some(vault) = s.handles.as_ref().and_then(|h| h.vault.try_clone().ok()) else { continue };
            let changed = vault.metadata().and_then(|m| m.modified()).ok();
            if changed.is_none() || changed != s.written {
                s.written = changed;
                jobs.push((dir.join(format!("{id}.text")), vault));
            }
        }
        let cfg = self.cfg.clone();
        let work = move || {
            for (file, vault) in jobs {
                if let Some(text) = write_down(vault, &cfg) {
                    let _ = replace_file(&file, &text, now);
                }
            }
        };
        if now {
            return work();
        }
        self.writing = std::thread::Builder::new().name("disk".into()).spawn(move || {
            #[cfg(target_os = "linux")]
            // SAFETY: a plain number, for this thread alone.
            unsafe {
                libc::setpriority(libc::PRIO_PROCESS, 0, 19);
            }
            work();
        }).ok();
    }

    // Updates.

    /// A newer version takes our place: same process, same windows, other program.
    fn replace(&mut self, c: usize, hello: Value, from: &Receiver<Event>) {
        let program = hello["program"].as_str().unwrap_or_default().to_owned();
        // What is on its way still counts.
        let end = Instant::now() + Duration::from_millis(50);
        let mut later = vec![json!([c, hello])];
        while let Ok(e) = from.recv_timeout(end.saturating_duration_since(Instant::now())) {
            match e {
                Event::Said(c, v, _) if v["do"] == "hello" => later.push(json!([c, v])),
                Event::Said(c, v, fds) => self.said(c, v, fds),
                Event::Left(c) => self.left(c),
                Event::New(s) => self.arrived(s),
                Event::Term(id, e) => self.term(id, e),
                Event::Stirred(id) => self.wake(id),
                Event::Broke(id) => self.broke(id),
                Event::End => drop(self.to.send(Event::End)),
            }
        }
        let ids: Vec<Id> = self.sessions.keys().copied().collect();
        ids.iter().for_each(|id| self.rest(*id));
        let mut open = vec![];
        let mut stay = |fd: RawFd| {
            open.push(fd);
            json!(fd)
        };
        let sessions: Vec<Value> = self.sessions.iter().map(|(id, s)| {
            let fds = s.handles.as_ref().map(|h| [h.file.as_raw_fd(), h.pidfd.as_raw_fd(), h.vault.as_raw_fd()].map(&mut stay));
            json!({ "id": id, "window": s.window, "fds": fds })
        }).collect();
        let state = json!({
            "listener": stay(self.listener.as_raw_fd()), "lock": stay(self.lock.as_raw_fd()), "sessions": sessions, "count": self.count, "restore": self.restore.name(), "config": self.cfg.file, "later": later,
            "clients": self.clients.iter().map(|(n, w)| json!([n, stay(w.socket.as_raw_fd())])).collect::<Vec<_>>(),
            "windows": self.windows.iter().map(|(k, w)| json!({ "key": k, "what": w.what, "client": w.client, "closed": w.closed })).collect::<Vec<_>>(),
        });
        let error = (|| {
            let mut f = memory()?;
            f.write_all(state.to_string().as_bytes())?;
            for fd in open.iter().chain([&f.as_raw_fd()]) {
                // SAFETY: a plain system call on a descriptor of ours.
                unsafe { libc::fcntl(*fd, libc::F_SETFD, 0) };
            }
            Err::<(), _>(std::process::Command::new(&program).args(["--keeper", &f.as_raw_fd().to_string()]).exec())
        })();
        // It did not work, so this one goes on.
        eprintln!("rutty: cannot start {program}: {}", error.err().map_or(String::new(), |e| e.to_string()));
        for fd in open {
            // SAFETY: as above.
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        }
        let asleep: Vec<Id> = self.sessions.iter().filter(|s| self.windows.get(&s.1.window).is_some_and(|w| w.client.is_none())).map(|s| *s.0).collect();
        asleep.iter().for_each(|id| self.watch(*id));
        for l in later {
            self.said(l[0].as_u64().unwrap_or(0) as usize, l[1].clone(), vec![]);
        }
    }

    fn resume(&mut self, o: &Value, fd: impl Fn(&Value) -> Option<OwnedFd>) {
        self.count = o["count"].as_u64().unwrap_or(1);
        self.restore = o["restore"].as_str().and_then(Restore::parse).unwrap_or(self.restore);
        if let Some(f) = o["config"].as_str() {
            self.cfg = Config::load(Some(f.into()));
        }
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        for c in list(&o["clients"]) {
            if let (Some(n), Some(f)) = (c[0].as_u64(), fd(&c[1])) {
                self.next = self.next.max(n as usize + 1);
                self.hear(n as usize, Arc::new(Wire::new(f.into())));
            }
        }
        for w in list(&o["windows"]) {
            let Some(key) = w["key"].as_u64() else { continue };
            self.windows.insert(key, Window { what: w["what"].clone(), client: w["client"].as_u64().map(|c| c as usize), closed: w["closed"].as_u64().unwrap_or(0) });
        }
        for s in list(&o["sessions"]) {
            let (Some(id), Some(window)) = (s["id"].as_u64(), s["window"].as_u64()) else { continue };
            let fds: Option<Vec<OwnedFd>> = s["fds"].as_array().and_then(|f| f.iter().map(&fd).collect());
            self.sessions.insert(id, Kept { window, handles: fds.and_then(handles), live: None, bytes: 0, written: None });
            if self.windows.get(&window).is_some_and(|w| w.client.is_none()) {
                self.watch(id);
            }
        }
        // Something may have been on its way.
        for w in self.windows.values().filter_map(|w| self.clients.get(&w.client?)) {
            let _ = w.send(&json!({ "do": "again" }), &[]);
        }
        for l in list(&o["later"]) {
            self.said(l[0].as_u64().unwrap_or(0) as usize, l[1].clone(), vec![]);
        }
    }
}

/// For each pane of a window, of which the first matters most: what it can keep of what it uses, and the
/// most it may use until this is looked at again. The first may take all that the others can give up, even
/// before they do: it must not lose lines only because it is faster than we look.
pub fn share(all: usize, used: &[usize]) -> Vec<(usize, usize)> {
    // So much is free after somebody had to give something up, or is about to.
    let room = all / 16;
    let full = used.iter().sum::<usize>() > all - room;
    // And so much nobody has to give up.
    let part = (all / 8).min(all / 2 / used.len().max(1));
    let mut later: usize = used.iter().map(|u| *u.min(&part)).sum();
    let first = all.saturating_sub(later - used.first().map_or(0, |u| *u.min(&part)));
    let mut left = all;
    let keep: Vec<usize> = used.iter().enumerate().map(|(i, u)| {
        later -= u.min(&part);
        let most = left.saturating_sub(later + if full && i > 0 { room * 2 } else { 0 });
        let keep = *u.min(&most.max(part));
        left = left.saturating_sub(keep);
        keep
    }).collect();
    keep.into_iter().enumerate().map(|(i, k)| (k, if i == 0 { first.max(k + left) } else { k + left })).collect()
}

/// Never half of it, also if the computer stops right now.
fn replace_file(file: &Path, text: &[u8], sync: bool) -> io::Result<()> {
    let new = file.with_extension("new");
    let mut f = File::options().create(true).truncate(true).write(true).mode(0o600).open(&new)?;
    f.write_all(text)?;
    if sync {
        f.sync_data()?;
    }
    std::fs::rename(new, file)
}

fn memory() -> io::Result<File> {
    #[cfg(target_os = "linux")]
    // SAFETY: a plain system call, and the descriptor is nobody else's.
    unsafe {
        let fd = libc::memfd_create(c"keeper".as_ptr(), 0);
        if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(File::from_raw_fd(fd)) }
    }
    #[cfg(not(target_os = "linux"))]
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd;

    #[test]
    fn open_files_go_over_the_wire() {
        let (a, b) = UnixStream::pair().unwrap();
        let (a, b) = (Wire::new(a), Wire::new(b));
        let (r, mut w) = io::pipe().unwrap();
        let long = "x".repeat(100_000);
        let there = std::thread::spawn(move || (b.receive().unwrap(), b.receive().unwrap(), b.receive().is_err()));
        a.send(&json!({ "do": "a", "text": long }), &[]).unwrap();
        a.send(&json!({ "do": "b" }), &[r.as_fd(), r.as_fd()]).unwrap();
        drop((a, r));
        let (first, (second, mut fds), end) = there.join().unwrap();
        assert!(first.0["text"] == long && first.1.is_empty() && end);
        assert_eq!((second["do"].as_str(), fds.len()), (Some("b"), 2));
        w.write_all(b"hi").unwrap();
        let mut got = [0; 2];
        File::from(fds.remove(0)).read_exact(&mut got).unwrap();
        assert_eq!(&got, b"hi");
    }

    #[test]
    fn memory_is_shared_out() {
        // While there is room, each may have all of it, and nobody gives anything up.
        assert_eq!(share(1600, &[0]), [(0, 1600)]);
        assert_eq!(share(1600, &[0, 600]), [(0, 1400), (600, 1600)]);
        assert_eq!(share(1600, &[1550]), [(1550, 1600)]);
        // Then those that matter least do, and a bit more so that it is not time again at once.
        assert_eq!(share(1600, &[900, 300, 400]), [(900, 1200), (300, 500), (200, 400)]);
        // Down to a small part, which stays. What is next gives up the rest.
        assert_eq!(share(1600, &[900, 300, 500]), [(900, 1200), (300, 500), (200, 400)]);
        assert_eq!(share(1600, &[1200, 300, 100]), [(1200, 1300), (200, 300), (100, 200)]);
    }
}
