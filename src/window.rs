//! A window: its panes, and drawing them.
use crate::canvas::{self, Canvas};
use crate::config::{Config, Keys};
use crate::flow::Mode;
use crate::font::Fonts;
use crate::gpu::{self, Boot, Gpu, Params, Pictures};
use crate::input::{Grab, Mouse};
use crate::keeper::{self, Link, Message, Stored, Stuff};
use crate::layout::{Id, Layout, Rect};
use crate::pane::Pane;
use crate::screen::{self, Atlas, CLEAN, Cell};
use crate::session::{Session, Tell, front, window_size};
use crate::ui::{self, Menu, Scene};
use crate::{DPP, Options, grid_size, px_str, refresh_rate, viewer};
#[cfg(target_os = "macos")]
use crate::mac::{self, Clipboard};
use base64::Engine;
use rutty_term::{Command, Event as TermEvent, Modes as TermMode, Parser, Shape, Size};
use serde_json::{Value, json};
#[cfg(not(target_os = "macos"))]
use smithay_clipboard::Clipboard;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::ModifiersState;
#[cfg(not(target_os = "macos"))]
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
#[cfg(not(target_os = "macos"))]
use winit::raw_window_handle::RawDisplayHandle;
use winit::window::{CursorIcon, Theme, Window, WindowId};

/// A pane without output for so long is quiet.
const BUSY: Duration = Duration::from_secs(10);
/// Memory is shared out at most this often if it is tight.
const SHARE: Duration = Duration::from_millis(100);
const BLINK: Duration = Duration::from_millis(530);
/// A window with fewer rows has none to spare for the keys.
const LOW: usize = 6;
/// How long a notice stays.
const NOTICE: Duration = Duration::from_millis(1800);
/// The keeper hears of changes this much later, so that many at once are one.
const TELL: Duration = Duration::from_millis(100);

pub enum Event {
    Term(Id, TermEvent),
    Keeper(Message),
}

#[derive(Default)]
pub struct Bench {
    start: Option<Instant>,
    frames: u32,
    one_row: bool,
}

#[derive(Default)]
pub struct Stats {
    pub frames: u32,
    pub skipped: u32,
    pub build: Duration,
    pub draw: Duration,
    pub worst: Duration,
    last: Option<Instant>,
    pub gaps: Vec<f32>,
}

/// Everything that exists once the window does. Field order is drop order.
pub struct Win {
    pub gpu: Gpu,
    /// Shared with the thread that answers a program: whoever holds the clipboard may be slow.
    pub clipboard: Arc<Mutex<Clipboard>>,
    /// Such a thread is at work.
    answering: Arc<AtomicBool>,
    pub window: Arc<Window>,
    pub fonts: Fonts,
    atlas: Atlas,
    pictures: Pictures,
    /// Cell size and background of the tire that the GPU has.
    tire: Option<(usize, usize, u32)>,
    last: Params,
    pub resized: bool,
    /// All panes, unless there is only one: then the GPU gets that as it is.
    canvas: Canvas,
    direct: bool,
    /// As last drawn, and its cells.
    scene: Scene,
    paper: Vec<Option<Cell>>,
    paper_age: u64,
}

impl Win {
    pub fn store(&self, primary: bool, text: String) {
        let put = move |c: &Clipboard| if primary { c.store_primary(text) } else { c.store(text) };
        if let Ok(c) = self.clipboard.try_lock() {
            return put(&c);
        }
        let c = self.clipboard.clone();
        std::thread::spawn(move || put(&c.lock().unwrap()));
    }
    fn cell(&self) -> (usize, usize) {
        (self.fonts.m.w, self.fonts.m.h)
    }
    /// The GPU's pictures of a pane that goes elsewhere.
    fn fetch(&mut self, p: &Pane) {
        let mut g = p.session.graphics.lock().unwrap();
        let taken = g.taken();
        if taken.is_empty() {
            return;
        }
        match self.gpu.read_back(&taken) {
            Ok(all) => all.into_iter().for_each(|(key, data)| g.keep(key, data)),
            Err(e) => eprintln!("rutty: pictures are lost: {e}"),
        }
    }
}

pub type Starting<T> = Option<JoinHandle<Result<T, String>>>;

pub struct App {
    pub cfg: Config,
    pub opts: Options,
    pub tx: EventLoopProxy<Event>,
    fonts: Starting<Fonts>,
    boot: Starting<Boot>,
    /// See `keeper::arrive`.
    arriving: Option<JoinHandle<(Option<Link>, Option<Stored>, Vec<u64>)>>,
    restricted: bool,
    pub win: Option<Win>,
    pub layout: Layout,
    pub panes: HashMap<Id, Pane>,
    /// Of the whole window, in cells.
    pub grid: (usize, usize),
    scale: f64,
    pub points: f32,
    initial_grid: bool,

    /// What an input method is composing, and its cursor in it.
    pub preedit: Option<(String, Option<(usize, usize)>)>,
    /// Where the desktop thinks the cursor is, for the list of suggestions.
    ime_at: Option<[i32; 2]>,
    ime_on: bool,
    pub mods: ModifiersState,
    /// The group that keys are from right now.
    pub keys: Keys,
    pub mouse: Mouse,
    pub grab: Option<Grab>,
    pub menu: Option<Menu>,
    pub renaming: Option<String>,
    /// A pane of the tab that was there before this one.
    pub last_tab: Option<Id>,
    /// Closing these ends a program, so it takes the same key once more.
    pub sure: Option<(Vec<Id>, Instant)>,
    pub focused: bool,
    /// The program that was last told that it has the focus.
    told: Option<Id>,
    /// Entirely behind other windows, which only macOS tells. It would make us wait for a frame.
    hidden: bool,
    /// The Option key that is held types characters, so it is no Alt.
    pub composes: bool,
    blink_on: bool,
    pub blink_at: Option<Instant>,
    /// When the group of keys in `keys` ends.
    pub keys_at: Option<Instant>,
    notice: Option<(Instant, String)>,
    title: String,

    started: Instant,
    last_draw: Instant,
    pub stats: Stats,
    pub bench: Option<Bench>,
    /// Ends the program. Empty: with no complaint.
    pub error: Option<String>,

    /// None while there is no keeper.
    pub link: Option<Link>,
    key: u64,
    /// Ask for a keeper at this time, and how long to wait if that fails.
    link_at: Option<Instant>,
    patience: Duration,
    /// The other windows, and what they take: sessions and bytes.
    pub others: Vec<(u64, String)>,
    /// The button under the mouse.
    pub over: Option<ui::Button>,
    pub over_hint: Option<usize>,
    /// What the last row says at any time.
    groups: (String, Vec<ui::Hint>),
    /// When memory was last shared out.
    shared_at: Instant,
    tell_at: Option<Instant>,
    told_what: Value,
}

impl App {
    pub fn new(cfg: Config, opts: Options, tx: EventLoopProxy<Event>, started: Instant, restricted: bool) -> App {
        let groups = ui::groups(&cfg);
        App {
            bench: opts.bench.then(Bench::default),
            points: cfg.size,
            initial_grid: cfg.columns > 0 && cfg.lines > 0,
            title: opts.title.clone(),
            layout: Layout::new(keeper::number()),
            cfg,
            opts,
            tx,
            fonts: None,
            boot: None,
            arriving: None,
            restricted,
            win: None,
            panes: HashMap::new(),
            grid: (80, 24),
            scale: 1.0,
            preedit: None,
            ime_at: None,
            ime_on: false,
            mods: ModifiersState::empty(),
            keys: Keys::Normal,
            mouse: Mouse::default(),
            grab: None,
            menu: None,
            renaming: None,
            last_tab: None,
            sure: None,
            focused: true,
            told: None,
            hidden: false,
            composes: false,
            blink_on: true,
            blink_at: None,
            keys_at: None,
            notice: None,
            started,
            last_draw: started,
            stats: Stats::default(),
            error: None,
            link: None,
            key: keeper::number(),
            link_at: None,
            patience: Duration::from_secs(1),
            others: vec![],
            over: None,
            over_hint: None,
            groups,
            shared_at: Instant::now(),
            tell_at: None,
            told_what: Value::Null,
        }
    }

    /// What loads while the window opens.
    pub fn prepare(&mut self, fonts: Starting<Fonts>, boot: Starting<Boot>) {
        (self.fonts, self.boot) = (fonts, boot);
        if self.opts.keeper {
            let (cfg, want) = (self.cfg.clone(), self.opts.want);
            self.arriving = Some(std::thread::spawn(move || keeper::arrive(&cfg, want)));
        }
    }

    fn ppem(&self) -> f32 {
        self.points * DPP * self.scale as f32
    }

    pub fn redraw(&self) {
        if let Some(w) = &self.win {
            w.window.request_redraw();
        }
    }

    pub fn active(&mut self) -> Option<&mut Pane> {
        self.panes.get_mut(&self.layout.tab().active)
    }

    /// Call after changing something in a pane.
    pub fn refresh(&self, id: Id) {
        if self.panes.get(&id).is_some_and(|p| p.dirty) {
            self.redraw();
        }
    }

    /// Where panes go.
    pub fn area(&self) -> Rect {
        let (bar, foot) = (self.has_bar() as usize, (self.has_foot() && self.grid.1 >= LOW) as usize);
        Rect { x: 0, y: bar, w: self.grid.0, h: self.grid.1.saturating_sub(bar + foot).max(1) }
    }

    /// There is one pane and there shall not be more. Several can still come from before the setting was made,
    /// or from another window, and then everything for them is there.
    pub fn single(&self) -> bool {
        self.cfg.single && self.panes.len() < 2
    }

    fn has_bar(&self) -> bool {
        self.cfg.tab_bar || self.layout.tabs.len() > 1 || self.renaming.is_some()
    }

    /// Whether the last row is for the keys.
    pub fn has_foot(&self) -> bool {
        self.cfg.hint_bar && !self.groups.1.is_empty() && !self.single()
    }

    pub fn is_visible(&self, id: Id) -> bool {
        self.layout.tab().places(self.area()).iter().any(|p| p.id == id)
    }

    pub fn notify(&mut self, text: impl Into<String>) {
        self.notice = Some((Instant::now() + NOTICE, text.into()));
        self.redraw();
    }

    fn create(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let (link, stored, more) = self.arriving.take().and_then(|a| a.join().ok()).unwrap_or_default();
        if let (Some(Err(_)), _) | (None, crate::keeper::Want::This(_)) = (stored.as_ref().map(|s| Layout::load(&s.what["layout"]).ok_or(())), self.opts.want) {
            return Err("that window is not there any more".into());
        }
        let mut fonts = self.fonts.take().unwrap().join().map_err(|_| "font loading crashed")??;
        // The bars are on top of the lines that were asked for.
        let grid = if self.initial_grid { (self.cfg.columns, self.cfg.lines) } else { (100, 30) };
        let grid = (grid.0, grid.1 + self.has_bar() as usize + self.has_foot() as usize);
        let pad = 2 * self.cfg.padding as usize;
        let mut size = LogicalSize::new((grid.0 * fonts.m.w + pad) as f64, (grid.1 * fonts.m.h + pad) as f64);
        if let Some(s) = &stored {
            let n = |v: &Value| v.as_f64().filter(|n| (1.0..1e5).contains(n));
            if let (Some(w), Some(h)) = (n(&s.what["size"][0]), n(&s.what["size"][1])) {
                (size, self.initial_grid) = (LogicalSize::new(w, h), false);
            }
            self.points = n(&s.what["points"]).map_or(self.points, |p| p as f32);
        }
        let attrs = Window::default_attributes().with_title(&self.opts.title).with_theme(Some(Theme::Dark)).with_inner_size(size);
        #[cfg(not(target_os = "macos"))]
        let attrs = attrs.with_name("rutty", "rutty");
        #[cfg(target_os = "macos")]
        let attrs = winit::platform::macos::WindowAttributesExtMacOS::with_option_as_alt(attrs, self.cfg.option_as_alt);
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        window.set_ime_allowed(true);
        window.set_cursor(CursorIcon::Text);
        self.scale = window.scale_factor();
        fonts.set_size(self.ppem());
        #[cfg(target_os = "macos")]
        {
            // Here the scale is known only now, and cells are whole pixels.
            let px = |n: usize, cell: usize| (n * cell + pad) as u32;
            let _ = window.request_inner_size(PhysicalSize::new(px(grid.0, fonts.m.w), px(grid.1, fonts.m.h)));
            mac::fit_layer(&window);
        }

        let mut boot = self.boot.take().unwrap().join().map_err(|_| "Vulkan start-up crashed")?;
        let display = window.display_handle().map_err(|e| e.to_string())?.as_raw();
        if self.restricted {
            gpu::unrestrict_drivers(); // the shell must not inherit it
            if boot.is_err() {
                boot = Boot::new(display, self.cfg.gpu);
            }
        }

        // Start the shell before finishing GPU setup; both take a while.
        let px = window.inner_size();
        let size = grid_size(px, &fonts, self.cfg.padding);
        self.grid = (size.cols, size.lines);
        let cell = (fonts.m.w, fonts.m.h);
        match stored {
            Some(s) => self.restore(s, cell)?,
            None => {
                let (id, dir, command) = (self.layout.tab().active, self.opts.dir.take(), self.opts.command.take());
                let area = self.area();
                self.start(id, command, dir, None, Size { cols: area.w, lines: area.h }, cell)?;
            }
        }
        for key in more {
            self.open_window(&["--window".into(), key.to_string()]);
        }

        let handle = window.window_handle().map_err(|e| e.to_string())?.as_raw();
        let mut gpu = Gpu::new(boot?, display, handle, (px.width, px.height))?;
        gpu.gpu_ms = self.opts.stats.then(Vec::new);
        #[cfg(target_os = "macos")]
        let clipboard = Arc::new(Mutex::new(Clipboard::default()));
        #[cfg(not(target_os = "macos"))]
        let RawDisplayHandle::Wayland(d) = display else { return Err("rutty needs Wayland".into()) };
        // SAFETY: the display lives until the event loop is dropped, after `Win`.
        #[cfg(not(target_os = "macos"))]
        let clipboard = Arc::new(Mutex::new(unsafe { Clipboard::new(d.display.as_ptr()) }));
        if self.opts.stats {
            eprintln!("rutty: {} on {}, cell {}x{}", px_str(px), gpu.name, fonts.m.w, fonts.m.h);
        }
        self.win = Some(Win {
            gpu,
            clipboard,
            answering: Default::default(),
            window,
            atlas: Atlas::new(cell),
            fonts,
            pictures: Pictures::default(),
            tire: None,
            last: Params::default(),
            resized: false,
            canvas: Canvas::default(),
            direct: true,
            scene: Scene::default(),
            paper: vec![],
            paper_age: 0,
        });
        match link {
            Some(l) => self.linked(l),
            // Not before there is something to see.
            None => self.link_at = self.opts.keeper.then(|| Instant::now() + Duration::from_millis(50)),
        }
        self.arrange();
        Ok(())
    }

    // Panes come and go.

    fn tell(&self) -> Tell {
        let tx = self.tx.clone();
        // The loop is there for as long as anybody listens.
        let tx = Mutex::new(tx);
        Arc::new(move |id, e| drop(tx.lock().unwrap().send_event(Event::Term(id, e))))
    }

    /// A shell, or `command`.
    pub fn start(&mut self, id: Id, command: Option<(String, Vec<String>)>, dir: Option<PathBuf>, text: Option<&[u8]>, size: Size, cell: (usize, usize)) -> Result<(), String> {
        let shell = command.is_none();
        let (program, args) = match command.or(self.cfg.shell.clone()) {
            Some(s) => s,
            #[cfg(target_os = "macos")]
            None => mac::shell(),
            #[cfg(not(target_os = "macos"))]
            None => (std::env::var("SHELL").unwrap_or("/bin/sh".into()), vec![]),
        };
        let mut env = HashMap::new();
        for (k, v) in [("TERM", "xterm-256color"), ("COLORTERM", "truecolor"), ("TERM_PROGRAM", "rutty")] {
            env.insert(k.to_owned(), v.to_owned());
        }
        #[cfg(target_os = "macos")]
        env.extend(mac::lang().map(|l| ("LANG".to_owned(), l)));
        if let Some(f) = &self.cfg.file {
            env.insert("RUTTY_CONFIG".into(), f.clone()); // for rutty-view
        }
        if let Some(dir) = viewer() {
            let path = std::env::var("PATH").unwrap_or_default();
            env.insert("PATH".into(), format!("{path}:{dir}"));
        }
        let command = Command { program, args, dir, env: env.into_iter().collect() };
        let shared = self.opts.keeper && keeper::possible();
        let session = Session::start(id, command, size, cell, &self.cfg, text, shared, self.tell())?;
        let mut pane = Pane::new(id, session, self.cfg.output, cell);
        pane.shell_started = shell.then(Instant::now);
        self.welcome(pane);
        Ok(())
    }

    fn welcome(&mut self, mut pane: Pane) {
        if let Some(l) = &self.link {
            pane.save(false);
            l.add(pane.id, &pane.session);
        }
        self.panes.insert(pane.id, pane);
    }

    /// Go on with one from elsewhere. `what` is from `Self::describe_pane`.
    fn adopt(&mut self, id: Id, handles: crate::session::Handles, what: &Value, cell: (usize, usize)) -> Result<(), String> {
        let session = Session::open(id, handles, &self.cfg, self.tell())?;
        let mode = what["mode"].as_str().and_then(Mode::parse).unwrap_or(self.cfg.output);
        let mut pane = Pane::new(id, session, mode, cell);
        pane.front = what["front"].as_str().unwrap_or_default().into();
        self.panes.insert(id, pane);
        Ok(())
    }

    fn restore(&mut self, mut stored: Stored, cell: (usize, usize)) -> Result<(), String> {
        self.layout = Layout::load(&stored.what["layout"]).ok_or("that window is damaged")?;
        for id in self.layout.ids() {
            let what = stored.what["panes"][id.to_string()].clone();
            let (handles, text) = match stored.panes.remove(&id) {
                Some(Stuff::Running(h)) => (Some(h), None),
                Some(Stuff::Text(t)) => (None, Some(t)),
                None => (None, None),
            };
            let done = match handles {
                Some(h) => self.adopt(id, h, &what, cell),
                None => {
                    let dir = what["dir"].as_str().map(PathBuf::from).filter(|d| d.is_dir());
                    let done = self.start(id, None, dir, text.as_deref(), Size { cols: self.grid.0, lines: self.grid.1 }, cell);
                    if let (Some(mode), Some(p)) = (what["mode"].as_str().and_then(Mode::parse), self.panes.get_mut(&id)) {
                        p.set_mode(mode);
                    }
                    done
                }
            };
            if let Err(e) = done {
                eprintln!("rutty: a pane is lost: {e}");
                if !self.layout.remove(id) {
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    pub fn cell(&self) -> (usize, usize) {
        self.win.as_ref().map_or((10, 20), Win::cell)
    }

    /// Call after any change in which panes there are, where, or which is active.
    pub fn arrange(&mut self) {
        let (area, cell) = (self.area(), self.cell());
        for place in self.layout.tab().places(area) {
            if let Some(p) = self.panes.get_mut(&place.id) {
                p.resize(Size { cols: place.rect.w.max(2), lines: place.rect.h.max(1) }, cell);
                p.rang = false;
            }
        }
        self.tell_focus();
        self.show_title();
        (self.blink_at, self.ime_at) = (None, None);
        self.describe_soon();
        self.redraw();
    }

    fn tell_focus(&mut self) {
        let now = self.focused.then(|| self.layout.tab().active);
        let before = std::mem::replace(&mut self.told, now);
        if before != now {
            for (id, text) in [(before, &b"\x1b[O"[..]), (now, &b"\x1b[I"[..])] {
                if let Some(p) = id.and_then(|id| self.panes.get_mut(&id)) {
                    if p.modes().contains(TermMode::FOCUS_IN_OUT) {
                        p.write(text);
                    }
                    p.dirty |= self.preedit.is_some();
                }
            }
        }
    }

    /// A pane has ended or was closed. The window goes with the last one.
    pub fn lose(&mut self, id: Id) {
        if let Some(l) = &self.link {
            l.gone(id);
        }
        self.part(id);
    }

    /// Without it from now on. Returns its session, for somebody else.
    fn part(&mut self, id: Id) -> Option<Pane> {
        let pane = self.panes.remove(&id);
        if let (Some(p), Some(w)) = (&pane, &mut self.win) {
            let mut g = p.session.graphics.lock().unwrap();
            w.pictures.freed.extend(g.keys());
            w.pictures.freed.append(&mut g.freed);
        }
        if matches!(&self.grab, Some(g) if g.is_about(id)) {
            self.grab = None;
        }
        self.mouse.selecting &= self.grab.is_some();
        if self.layout.remove(id) {
            self.arrange();
        } else {
            self.layout = Layout::new(0); // there is always one, also if it is empty
            self.quit();
        }
        pane
    }

    pub fn quit(&mut self) {
        self.error.get_or_insert_default();
    }

    /// Into another window, or one of its own.
    pub fn send_away(&mut self, id: Id, to: Option<u64>) {
        let Some(link) = self.link.clone() else { return self.notify("There is no keeper, so panes cannot move") };
        if to.is_none() && self.panes.len() == 1 {
            return;
        }
        let Some(p) = self.panes.get(&id) else { return };
        if let Some(w) = &mut self.win {
            w.fetch(p);
        }
        let mut what = p.describe();
        what["title"] = json!(p.title);
        let Some(p) = self.part(id) else { return };
        if !p.session.leave() {
            eprintln!("rutty: a pane is lost");
        }
        let key = to.unwrap_or_else(keeper::number);
        link.pass(id, key, what);
        if to.is_none() {
            self.open_window(&["--window".into(), key.to_string()]);
        }
    }

    pub fn open_window(&self, args: &[String]) {
        keeper::open_window(&[&self.opts.pass[..], args].concat());
    }

    // The keeper.

    fn linked(&mut self, link: Link) {
        self.key = link.key;
        let tx = self.tx.clone();
        link.listen(move |m| drop(tx.send_event(Event::Keeper(m))));
        for (id, p) in &mut self.panes {
            p.save(false); // there is always something to go on with
            link.add(*id, &p.session);
        }
        self.link = Some(link);
        self.told_what = Value::Null;
        (self.link_at, self.patience) = (None, Duration::from_secs(1));
        self.describe();
    }

    fn ask_for_link(&mut self) {
        self.link_at = Some(Instant::now() + self.patience);
        self.patience = (self.patience * 2).min(Duration::from_secs(300));
        let (cfg, key, tx) = (self.cfg.clone(), self.key, self.tx.clone());
        std::thread::spawn(move || {
            if let Some(l) = keeper::connect(&cfg, key) {
                let _ = tx.send_event(Event::Keeper(Message::Up(l)));
            }
        });
    }

    pub fn describe_soon(&mut self) {
        if self.tell_at.is_none() && self.opts.keeper {
            self.tell_at = Some(Instant::now() + TELL);
        }
    }

    /// Tell the keeper what this window looks like.
    fn describe(&mut self) {
        self.tell_at = None;
        for p in self.panes.values_mut() {
            p.look_ahead();
        }
        let Some(link) = &self.link else { return };
        let (w, h) = self.win.as_ref().map_or((0.0, 0.0), |w| {
            let s: LogicalSize<f64> = w.window.inner_size().to_logical(self.scale);
            (s.width, s.height)
        });
        let panes: serde_json::Map<String, Value> = self.panes.iter().map(|(id, p)| (id.to_string(), p.describe())).collect();
        let what = json!({ "layout": self.layout.save(), "panes": panes, "title": self.title, "size": [w, h], "points": self.points });
        if what != self.told_what {
            link.window(&what);
            self.told_what = what;
        }
    }

    /// The panes of this window share what the settings say. The active one comes first, then those with
    /// output, then those that are visible. What was quiet for longest gives up its oldest lines first.
    fn budget(&mut self) {
        self.shared_at = Instant::now();
        let all = self.cfg.memory << 20;
        let active = self.layout.tab().active;
        let shown: Vec<Id> = self.layout.tab().places(self.area()).iter().map(|p| p.id).collect();
        if let Some(p) = self.panes.get_mut(&active) {
            p.used = self.shared_at;
        }
        let mut panes: Vec<_> = self.panes.values_mut().map(|p| (p.session.memory(), p)).collect();
        panes.sort_by_key(|(_, p)| {
            let quiet = p.used.elapsed();
            (p.id != active, quiet > BUSY, !shown.contains(&p.id), quiet)
        });
        let shares = keeper::share(all, &panes.iter().map(|p| p.0).collect::<Vec<_>>());
        for ((keep, most), (used, p)) in shares.into_iter().zip(panes) {
            let mut term = p.session.term.lock();
            let most = if keep < used { keep } else { most };
            term.set_memory(most, rutty_term::lax(all));
            // When the computer is short of memory, there is less for the quiet ones too.
            let less = (keep < used || p.id != active) && term.shrink(most);
            drop(term);
            if less {
                // What is saved still has those lines.
                p.save(!shown.contains(&p.id));
                p.dirty = true;
            }
        }
    }

    fn keeper(&mut self, m: Message) {
        match m {
            Message::Up(l) if self.link.is_none() => self.linked(l),
            Message::Up(_) => {}
            Message::Again => {
                if let Some(l) = self.link.clone() {
                    for (id, p) in &self.panes {
                        l.add(*id, &p.session);
                    }
                    l.only(&self.panes.keys().copied().collect::<Vec<_>>());
                    self.told_what = Value::Null;
                    self.describe();
                }
            }
            Message::Down => {
                // All goes on without it, and maybe there is another one soon.
                (self.link, self.others) = (None, vec![]);
                self.link_at = Some(Instant::now() + self.patience);
            }
            Message::Others(windows) => self.others = windows,
            Message::Pane { id, what, handles } => match self.adopt(id, handles, &what, self.cell()) {
                Ok(()) => {
                    self.layout.add_tab(id);
                    self.arrange();
                    if let (false, Some(w)) = (self.focused, &self.win) {
                        w.window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
                    }
                }
                Err(e) => self.notify(format!("That pane is lost: {e}")),
            },
        }
    }

    /// The window goes, and whoever is left in it goes on with the keeper.
    pub fn leave(&mut self) {
        if let Some(w) = &mut self.win {
            self.panes.values().for_each(|p| w.fetch(p));
        }
        self.panes.retain(|_, p| !p.ended);
        if self.opts.keeper && self.link.is_none() && !self.panes.is_empty() {
            if let Some(l) = keeper::connect(&self.cfg, self.key) {
                self.linked(l);
            }
        }
        self.describe();
        self.win = None;
        if self.link.is_some() {
            for (_, p) in self.panes.drain() {
                p.session.leave();
            }
        }
    }

    // Drawing.

    fn label(&self, id: Id) -> String {
        let Some(p) = self.panes.get(&id) else { return String::new() };
        [&p.title, &p.front].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_else(|| "shell".into())
    }

    pub fn scene(&self) -> Scene {
        let (area, tab) = (self.area(), self.layout.tab());
        let places = tab.places(area);
        let tabs = if self.has_bar() {
            self.layout.tabs.iter().map(|t| (t.name.clone().unwrap_or_else(|| self.label(t.active)), t.ids().iter().any(|id| self.panes.get(id).is_some_and(|p| p.rang)))).collect()
        } else {
            vec![]
        };
        let foot = self.has_foot() && self.grid.1 >= LOW;
        let hint = match (&self.notice, self.keys) {
            // While keys do something, "again to close" still needs them.
            (Some((_, text)), k) => Some((text.clone(), if matches!(k, Keys::Normal | Keys::Locked) { vec![] } else { ui::hints(&self.cfg, k).1 })),
            (None, Keys::Normal) if foot => Some(self.groups.clone()),
            (None, Keys::Normal) => None,
            (None, Keys::Locked) if !foot => None,
            (None, k) => Some(ui::hints(&self.cfg, k)),
        };
        Scene {
            cols: self.grid.0,
            rows: self.grid.1,
            tabs,
            at: self.layout.at,
            shape: self.cfg.tab_shape,
            buttons: self.cfg.tab_buttons,
            over: self.over,
            renaming: self.renaming.clone(),
            titles: places.iter().filter(|p| p.frame.is_some()).map(|p| (p.id, self.label(p.id))).collect(),
            borders: tab.borders(area),
            active: tab.active,
            places,
            hint,
            foot,
            over_hint: self.over_hint,
            menu: self.menu.clone(),
        }
    }

    fn draw(&mut self) {
        if self.bench.is_some() && self.started.elapsed() > Duration::from_secs(1) {
            return self.bench();
        }
        let shot = self.opts.shot.as_ref().filter(|s| self.started.elapsed() >= s.1).map(|s| s.0.clone());
        let scene = self.scene();
        let Some(w) = &mut self.win else { return };
        let t0 = Instant::now();
        let px = w.window.inner_size();
        if px.width == 0 || px.height == 0 || self.hidden && shot.is_none() {
            return;
        }
        if std::mem::take(&mut w.resized) || (w.gpu.extent.width, w.gpu.extent.height) != (px.width, px.height) {
            #[cfg(target_os = "macos")]
            mac::fit_layer(&w.window);
            if let Err(e) = w.gpu.resize((px.width, px.height)) {
                self.error = Some(format!("resize failed: {e}"));
                return;
            }
            w.last = Params::default();
        }
        self.last_draw = t0;

        // Bring the panes up to date. If that fills the atlas it starts over, and then all of them again.
        for place in &scene.places {
            if let Some(p) = self.panes.get_mut(&place.id) {
                p.screen.spans.fill(CLEAN);
                // Only what waits for its turn: a picture must not hide that something was forgotten.
                p.dirty |= shot.is_some() && p.due.is_some();
            }
        }
        for _ in 0..4 {
            let mut done = true;
            for place in &scene.places {
                let Some(p) = self.panes.get_mut(&place.id) else { continue };
                if p.dirty || p.screen.age != w.atlas.age {
                    let preedit = self.preedit.as_ref().filter(|_| place.id == scene.active);
                    p.update(&mut w.atlas, &mut w.fonts, &self.cfg, preedit, &mut w.pictures, &mut w.tire);
                    done = false;
                }
            }
            if done {
                break;
            }
        }

        let plain = scene.plain() && self.panes.contains_key(&scene.active);
        let switched = plain != w.direct;
        if switched {
            (w.direct, w.last) = (plain, Params::default());
        }
        let m = w.fonts.m;
        let at = scene.places.iter().position(|p| p.id == scene.active);
        let caret = self.panes.get(&scene.active).filter(|_| at.is_some()).map(|p| p.caret).unwrap_or_default();
        let mut origin = (0, 0);
        let mut uncovered = true;
        let mut background = self.cfg.palette[257];
        let draws;
        let (cells, stale, spans, grid) = if plain {
            let Some(p) = self.panes.get_mut(&scene.active) else { return };
            if switched {
                p.screen.forget();
            }
            draws = p.draws.clone();
            background = caret.background;
            let s = &mut p.screen;
            (&s.cells, &mut s.stale, &mut s.spans, (s.cols, s.rows))
        } else {
            let repaint = switched || scene != w.scene || w.paper_age != w.atlas.age;
            if repaint {
                w.paper = ui::paint(&scene, &mut w.atlas, &mut w.fonts, &self.cfg.ui, (self.cfg.palette[256], self.cfg.palette[257]));
                w.paper_age = w.atlas.age;
            }
            let c = &mut w.canvas;
            let all = c.begin(scene.cols, scene.rows, w.atlas.age) || repaint;
            if switched {
                c.stale.fill(0xff);
            }
            let parts = canvas::visible(&scene.places, &scene.covers());
            let mut pictures = vec![];
            let mut bare = vec![all; if all { scene.cols * scene.rows } else { 0 }];
            for (place, parts) in scene.places.iter().zip(&parts) {
                let Some(p) = self.panes.get(&place.id) else { continue };
                c.put(&p.screen, place.rect, parts, all);
                pictures.extend(canvas::clip(&p.draws, place.rect, parts, (m.w, m.h)));
                if all {
                    for r in parts {
                        (r.y..(r.y + r.h).min(scene.rows)).for_each(|y| bare[y * scene.cols..][..scene.cols].iter_mut().skip(r.x).take(r.w).for_each(|b| *b = false));
                    }
                }
            }
            if all {
                let blank = Cell([0, self.cfg.palette[256], background, self.cfg.palette[256]]);
                for (i, cell) in w.paper.iter().enumerate() {
                    if let Some(new) = cell.or(bare[i].then_some(blank)) {
                        c.set(i % scene.cols, i / scene.cols, new);
                    }
                }
            }
            draws = pictures;
            if let Some(i) = at {
                let r = scene.places[i].rect;
                origin = (r.x, r.y);
                uncovered = parts[i].iter().any(|p| p.has((r.x + caret.col, r.y + caret.row)));
            }
            (&c.cells, &mut c.stale, &mut c.spans, (c.cols, c.rows))
        };
        w.scene = scene;

        let mut p = Params {
            grid: [grid.0 as i32, grid.1 as i32],
            cell: [m.w as i32, m.h as i32],
            pad: [self.cfg.padding as i32; 2],
            cursor_color: caret.color,
            background,
            line_y: m.line_y,
            line_h: m.line_h,
            strike_y: m.strike_y,
            inv_cell: [1.0 / m.w as f32, 1.0 / m.h as f32],
            ..Default::default()
        };
        let (col, row) = ((origin.0 + caret.col) as i32, (origin.1 + caret.row) as i32);
        if caret.shown && uncovered && (row as usize) < grid.1 {
            p.cursor = [col, row];
            p.cursor_width = caret.width as i32;
            p.cursor_shape = match caret.shape {
                _ if !self.focused => 4,
                Shape::Block => 1,
                Shape::Beam => 2,
                Shape::Underline => 3,
            };
        }
        let composing = caret.composing && (row as usize) < grid.1;
        if composing {
            p.cursor = [origin.0 as i32 + caret.compose_col.unwrap_or(0) as i32, row];
            p.cursor_width = 1;
            p.cursor_shape = if caret.compose_col.is_some() { 2 } else { 0 };
        }
        // The suggestions open next to this, so tell even if the program hides its cursor.
        let place = [if composing && p.cursor_shape != 0 { p.cursor[0] } else { col }, row];
        if self.ime_on && self.ime_at != Some(place) && (row as usize) < grid.1 {
            self.ime_at = Some(place);
            let at = |i: usize, size: usize| place[i] * size as i32 + self.cfg.padding as i32;
            w.window.set_ime_cursor_area(PhysicalPosition::new(at(0, m.w), at(1, m.h)), PhysicalSize::new(m.w as u32, m.h as u32));
        }
        let blinks = caret.blinks && !composing && self.focused && p.cursor_shape != 0;
        if blinks {
            if self.blink_at.is_none() {
                (self.blink_on, self.blink_at) = (true, Some(Instant::now() + BLINK));
            }
            if !self.blink_on {
                p.cursor_shape = 0;
            }
        } else {
            self.blink_at = None;
        }

        // Which cells differ from what is on screen?
        let l = w.last;
        let cursor = |p: &Params| (p.cursor, p.cursor_shape, p.cursor_width, p.cursor_color);
        if cursor(&l) != cursor(&p) {
            for c in [&l, &p] {
                if let Some(s) = spans.get_mut(c.cursor[1] as usize) {
                    screen::widen(s, (c.cursor[0] as u16, (c.cursor[0] + c.cursor_width) as u16));
                }
            }
        }
        let moved = cursor(&l) != cursor(&p) || draws != w.pictures.draws;
        if draws != w.pictures.draws {
            let old = w.pictures.draws.iter().filter(|d| !draws.contains(d));
            for d in old.chain(draws.iter().filter(|d| !w.pictures.draws.contains(d))) {
                let cell = |v: f32, size: usize, max: usize| (v.max(0.0) as usize).div_ceil(size).min(max);
                let [x, y, dw, dh] = d.dst;
                let cols = ((x as usize / m.w) as u16, cell((x + dw).ceil(), m.w, grid.0) as u16);
                let last = cell((y + dh).ceil(), m.h, grid.1);
                for r in (y.max(0.0) as usize / m.h).min(last)..last {
                    screen::widen(&mut spans[r], cols);
                }
            }
            w.pictures.draws = draws;
        }
        let strip = |p: &Params| Params { cursor: [0; 2], cursor_shape: 0, cursor_width: 0, cursor_color: 0, ..*p };
        let everything = strip(&l) != strip(&p);
        if !moved && !everything && shot.is_none() && spans.iter().all(|s| s.0 >= s.1) {
            self.stats.skipped += 1;
            return;
        }
        let t1 = Instant::now();
        let window = &w.window;
        // Without a frame callback nothing ties us to the display. Unfocused may mean hidden,
        // where that would only waste power.
        let outrun = self.focused && self.cfg.fps.interval(refresh_rate(window)).1;
        let damage = (!everything).then_some(&spans[..]);
        let r = w.gpu.draw(&p, cells, stale, &mut w.atlas, &mut w.pictures, damage, shot.as_deref(), || {
            if !outrun {
                window.pre_present_notify()
            }
        });
        match r {
            Ok(true) => w.last = p,
            Ok(false) => {
                w.resized = true;
                w.window.request_redraw();
            }
            Err(e) => self.error = Some(format!("drawing failed: {e}")),
        }
        if self.opts.stats && self.stats.frames == 0 {
            eprintln!("rutty: first frame after {:?}", self.started.elapsed());
        }
        if self.opts.stats {
            let now = Instant::now();
            if let Some(l) = self.stats.last.replace(now) {
                self.stats.gaps.push((now - l).as_secs_f32() * 1e3);
            }
        }
        self.stats.frames += 1;
        self.stats.build += t1 - t0;
        self.stats.draw += t1.elapsed();
        self.stats.worst = self.stats.worst.max(t0.elapsed());
        if shot.is_some() {
            self.opts.shot = None;
            self.quit();
        }
    }

    /// Draw what is on screen as fast as possible: all of it, then a single row. One frame
    /// per event loop turn, since the compositor hands buffers back through that loop.
    fn bench(&mut self) {
        let active = self.layout.tab().active;
        let (Some(w), Some(b), Some(p)) = (&mut self.win, &mut self.bench, self.panes.get_mut(&active)) else { return };
        if b.start.is_none() {
            w.gpu.gpu_ms = Some(vec![]);
            (b.start, b.frames) = (Some(Instant::now()), 0);
        }
        let s = &mut p.screen;
        let mut spans = vec![CLEAN; s.rows];
        spans[s.rows / 2] = (0, s.cols as u16);
        let damage = b.one_row.then_some(&spans[..]);
        match w.gpu.draw(&w.last, &s.cells, &mut s.stale, &mut w.atlas, &mut w.pictures, damage, None, || {}) {
            Ok(true) => b.frames += 1,
            Ok(false) => self.error = Some("window changed during the benchmark".into()),
            Err(e) => self.error = Some(e.to_string()),
        }
        w.window.request_redraw();
        let time = b.start.map_or(Duration::ZERO, |s| s.elapsed());
        if time > Duration::from_secs(2) {
            let px = w.gpu.extent;
            let mut ms = w.gpu.gpu_ms.take().unwrap_or_default();
            ms.drain(..ms.len() / 4); // clocks ramp up first
            let what = if b.one_row { "one row " } else { "all rows" };
            let fps = b.frames as f64 / time.as_secs_f64();
            eprintln!("rutty: {}x{} {what} {fps:>6.0} fps, GPU busy ms {}", px.width, px.height, crate::percentiles(ms));
            if b.one_row {
                self.error.get_or_insert_default(); // done: exit cleanly
            }
            (b.one_row, b.start) = (true, None);
        }
    }

    /// Somebody does something in a pane, and wants to see what comes of it.
    pub fn touch(&mut self, id: Id) {
        if let Some(p) = self.panes.get_mut(&id) {
            p.ease.touch();
            if p.due.is_some() {
                self.output(id);
            }
        }
    }

    /// New output has arrived: draw it now, or when its turn comes.
    fn output(&mut self, id: Id) {
        let visible = self.is_visible(id);
        let (Some(w), Some(p)) = (&self.win, self.panes.get_mut(&id)) else { return };
        if !visible {
            // It says so only once until it is drawn, so remember that for when it is shown again.
            (p.due, p.dirty) = (None, true);
            p.changed(Instant::now());
        } else if p.output(&self.cfg, refresh_rate(&w.window), self.last_draw) {
            w.window.request_redraw();
        }
    }

    pub fn zoom(&mut self, points: f32) {
        self.points = points.clamp(4.0, 100.0);
        self.relayout();
    }

    fn show_title(&mut self) {
        let title = self.active().map(|p| p.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| self.opts.title.clone());
        if title != self.title {
            self.title = title;
            if let Some(w) = &self.win {
                w.window.set_title(&self.title);
            }
        }
    }

    /// Recompute the grid after a window, font or scale change.
    fn relayout(&mut self) {
        let ppem = self.ppem();
        let Some(w) = &mut self.win else { return };
        let old = w.fonts.m;
        w.fonts.set_size(ppem);
        if w.fonts.m != old {
            w.atlas.reset(w.cell());
        }
        let size = grid_size(w.window.inner_size(), &w.fonts, self.cfg.padding);
        self.grid = (size.cols, size.lines);
        self.arrange();
    }

    pub fn restart_blink(&mut self) {
        if self.blink_at.is_some() {
            (self.blink_on, self.blink_at) = (true, Some(Instant::now() + BLINK));
        }
    }

    fn term_event(&mut self, id: Id, ev: TermEvent) {
        let visible = matches!(ev, TermEvent::Bell) && self.is_visible(id);
        let (Some(w), Some(p)) = (&self.win, self.panes.get_mut(&id)) else { return };
        match ev {
            TermEvent::Wakeup => self.output(id),
            TermEvent::CursorStyle => {
                p.dirty = true;
                self.blink_at = None;
                self.redraw();
            }
            TermEvent::Title(t) => {
                p.title = t.unwrap_or_default();
                self.show_title();
                self.describe_soon();
                if self.has_bar() || self.layout.tab().floating {
                    self.redraw();
                }
            }
            TermEvent::Reply(s) => p.write(s.into_bytes()),
            TermEvent::Copy { primary, text } => w.store(primary, text),
            TermEvent::Paste { primary, prefix, end } if self.cfg.clipboard_read => {
                if w.answering.swap(true, Ordering::AcqRel) {
                    return p.write(format!("\x1b]{prefix}{end}").into_bytes()); // one at a time
                }
                let (clipboard, answering, tx) = (w.clipboard.clone(), w.answering.clone(), self.tx.clone());
                std::thread::spawn(move || {
                    let c = clipboard.lock().unwrap();
                    let text = if primary { c.load_primary() } else { c.load() }.unwrap_or_default();
                    drop(c);
                    answering.store(false, Ordering::Release);
                    let text = base64::engine::general_purpose::STANDARD.encode(text);
                    drop(tx.send_event(Event::Term(id, TermEvent::Reply(format!("\x1b]{prefix}{text}{end}")))));
                });
            }
            TermEvent::Color { index, prefix, end } => {
                let set = p.session.term.lock().color(index);
                let [_, r, g, b] = set.unwrap_or(self.cfg.palette[index]).to_be_bytes();
                p.write(format!("\x1b]{prefix};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}{end}").into_bytes());
            }
            TermEvent::PixelSize | TermEvent::ImageSize => {
                let [cols, lines, cw, ch] = window_size(p.size, w.cell()).map(u32::from);
                p.write(match ev {
                    TermEvent::PixelSize => format!("\x1b[4;{};{}t", lines * ch, cols * cw),
                    _ => format!("\x1b[?2;0;{};{}S", cols * cw, lines * ch),
                }.into_bytes());
            }
            TermEvent::Bell => {
                if !self.focused {
                    w.window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
                }
                if !visible && !std::mem::replace(&mut p.rang, true) {
                    self.redraw();
                }
            }
            // The rest of the output is still being read; Exit follows.
            TermEvent::ChildExit(_) if p.shell_started.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) => p.ended = true,
            TermEvent::Exit if p.ended => {
                let note = b"\r\n\x1b[0;7m The shell ended right away. Press any key to close. \x1b[0m\x1b[?25l";
                Parser::new().advance(&mut *p.session.term.lock(), note);
                p.dirty = true;
                self.redraw();
            }
            TermEvent::Exit | TermEvent::ChildExit(_) => self.lose(id),
            _ => {}
        }
    }
}

impl ApplicationHandler<Event> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_none() {
            if let Err(e) = self.create(el) {
                self.error = Some(e);
                el.exit();
            }
        }
    }

    fn new_events(&mut self, _: &ActiveEventLoop, cause: StartCause) {
        if let StartCause::ResumeTimeReached { .. } = cause {
            let now = Instant::now();
            let over = |t: Option<Instant>| t.is_some_and(|t| t <= now);
            // The screenshot and the benchmark start from a redraw.
            let mut redraw = self.opts.shot.as_ref().is_some_and(|s| self.started.elapsed() >= s.1) || self.bench.is_some();
            if over(self.blink_at) {
                (self.blink_on, self.blink_at) = (!self.blink_on, Some(now + BLINK));
                redraw |= self.active().is_none_or(|p| p.due.is_none()); // or there is a frame soon anyway
            }
            if over(self.notice.as_ref().map(|n| n.0)) {
                self.notice = None;
                redraw = true;
            }
            let arrows = self.cfg.error_arrows;
            let (mut due, mut saved) = (vec![], false);
            let shown: Vec<Id> = self.layout.tab().places(self.area()).iter().map(|p| p.id).collect();
            for (id, p) in &mut self.panes {
                if over(p.due) {
                    due.push(*id);
                }
                if over(p.look_at) {
                    p.look_on(arrows);
                    redraw |= p.dirty && shown.contains(id);
                }
                if over(p.save_at) {
                    p.save(!shown.contains(id));
                    saved = true;
                }
            }
            due.into_iter().for_each(|id| self.output(id));
            // Or as soon as it gets tight, since several panes can fill up what is left at the same time.
            let all = self.cfg.memory << 20;
            if saved || rutty_term::in_use() > all - all / 16 && self.shared_at.elapsed() > SHARE {
                self.budget();
            }
            if saved {
                self.describe_soon();
            }
            if over(self.tell_at) {
                self.describe();
            }
            if over(self.keys_at) {
                self.leave_keys();
            }
            if over(self.link_at) {
                self.ask_for_link();
            }
            if redraw {
                self.redraw();
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.error.is_some() {
            self.error = self.error.take().filter(|e| !e.is_empty());
            return el.exit();
        }
        let shot = self.opts.shot.as_ref().map(|s| (self.started + s.1).max(Instant::now() + Duration::from_millis(1)));
        let bench = self.bench.is_some().then(|| self.started + Duration::from_secs(1)).filter(|t| *t > Instant::now());
        let notice = self.notice.as_ref().map(|n| n.0);
        let panes = self.panes.values().flat_map(|p| [p.due, p.look_at, p.save_at]);
        el.set_control_flow(match [self.blink_at, self.keys_at, shot, bench, notice, self.tell_at, self.link_at].into_iter().chain(panes).flatten().min() {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }

    fn user_event(&mut self, _: &ActiveEventLoop, ev: Event) {
        match ev {
            Event::Term(id, ev) => self.term_event(id, ev),
            Event::Keeper(m) => self.keeper(m),
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        match &ev {
            WindowEvent::KeyboardInput { .. } | WindowEvent::Ime(Ime::Commit(_) | Ime::Preedit(..)) => self.touch(self.layout.tab().active),
            WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. } => self.mouse_pane().into_iter().for_each(|id| self.touch(id)),
            WindowEvent::CursorMoved { .. } if self.mouse.held.is_some() || self.mouse.selecting => self.mouse_pane().into_iter().for_each(|id| self.touch(id)),
            _ => {}
        }
        match ev {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::Resized(_) => self.relayout(),
            WindowEvent::CursorLeft { .. } if self.over.take().is_some() | self.over_hint.take().is_some() => self.redraw(),
            WindowEvent::ScaleFactorChanged { scale_factor, mut inner_size_writer } => {
                self.scale = scale_factor;
                self.relayout();
                let bar = self.has_bar() as usize + self.has_foot() as usize;
                if let (true, Some(w)) = (self.initial_grid, &self.win) {
                    // Keep the configured columns and lines at the display's real scale.
                    let m = w.fonts.m;
                    let pad = 2 * self.cfg.padding;
                    let _ = inner_size_writer.request_inner_size(PhysicalSize::new(
                        (self.cfg.columns * m.w) as u32 + pad,
                        ((self.cfg.lines + bar) * m.h) as u32 + pad,
                    ));
                }
                self.initial_grid = false;
            }
            WindowEvent::Focused(f) => {
                (self.focused, self.blink_at) = (f, None);
                if !f {
                    self.leave_keys();
                }
                self.tell_focus();
                self.redraw();
            }
            WindowEvent::Occluded(hidden) => {
                self.hidden = hidden;
                if !hidden {
                    self.redraw();
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
                #[cfg(target_os = "macos")]
                {
                    use winit::{keyboard::ModifiersKeyState::Pressed, platform::macos::OptionAsAlt::*};
                    let (left, right) = (m.lalt_state() == Pressed, m.ralt_state() == Pressed);
                    self.composes = match self.cfg.option_as_alt {
                        OnlyLeft => !left,
                        OnlyRight => !right,
                        Both => false,
                        None => true,
                    };
                }
            }
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => {
                if let Some(p) = self.active() && p.ended && event.state == ElementState::Pressed && event.text.is_some() {
                    let id = p.id;
                    return self.lose(id);
                }
                self.key(event)
            }
            WindowEvent::Ime(ime) => {
                let old = self.preedit.take();
                match ime {
                    Ime::Enabled => (self.ime_on, self.ime_at) = (true, None),
                    Ime::Disabled => self.ime_on = false,
                    Ime::Commit(s) => self.typed(s),
                    Ime::Preedit(text, at) if !text.is_empty() => {
                        self.preedit = Some((text, at));
                        self.input(&b""[..]); // back to the bottom, as when typing
                    }
                    Ime::Preedit(..) => {}
                }
                if self.preedit != old {
                    self.active().into_iter().for_each(|p| p.dirty = true);
                    self.redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => self.mouse_moved(position),
            WindowEvent::MouseInput { state, button, .. } => self.mouse_button(button, state == ElementState::Pressed),
            WindowEvent::MouseWheel { delta, .. } => self.wheel(delta),
            _ => {}
        }
    }
}

/// The folder a pane's program is in, for the next one.
pub fn folder(p: &Pane) -> Option<PathBuf> {
    front(&p.session.file).1
}
