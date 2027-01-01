//! rutty: a small, fast Vulkan terminal for Wayland.
mod boxdraw;
mod config;
mod flow;
mod font;
#[cfg(not(target_os = "macos"))]
mod fontconfig;
#[cfg(target_os = "macos")]
#[path = "coretext.rs"]
mod fontconfig;
mod goodbye;
mod gpu;
mod graphics;
mod keys;
#[cfg(target_os = "macos")]
mod mac;
mod screen;
mod sixel;
#[path = "../view/src/settings.rs"]
mod settings;

use rutty_term::{Child, Command, Config as TermConfig, Event as TermEvent, FairMutex, Input, Kind, Listener, Modes as TermMode, Parser, Point};
use rutty_term::{Scroll, Selection, Sender, Shape, Size, Tap, Term};
use config::{Action, Config, Mods};
use flow::{Flow, Mode, Rate};
use font::Fonts;
use polling::{Event as PollEvent, Poller};
use gpu::{Boot, Choice, Gpu, Params, Pictures};
use screen::{Compose, Screen};
use base64::Engine;
use std::borrow::Cow;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
#[cfg(not(target_os = "macos"))]
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle};
use winit::window::{CursorIcon, Theme, Window, WindowId};
#[cfg(target_os = "macos")]
use mac::Clipboard;
#[cfg(not(target_os = "macos"))]
use smithay_clipboard::Clipboard;

/// Pixels per point at a scale of 1. The Mac counts a point as a pixel.
const DPP: f32 = if cfg!(target_os = "macos") { 1.0 } else { 96.0 / 72.0 };

const USAGE: &str = "Usage: rutty [options] [-e command [args...]]

  -e, --command <cmd...>          run a command instead of the shell
      --config <file>             config file (default ~/.config/rutty/rutty.json,
                                  rutty.toml, then Alacritty's alacritty.toml)
      --print-config              print the config file in use as JSON, then exit
      --working-directory <dir>   start in this directory
  -T, --title <title>             window title
      --output <mode>             a lot of output at once: live, jump (to the end) or log
      --fps <rate>                vsync, a multiple such as 2x, a number, or uncapped
      --stats                     print frame timings on exit
      --bench                     draw uncapped for 4 s, report GPU busy time and FPS
      --screenshot <file> <ms>    save a PPM of the window after <ms>, then exit
      --gpu <which>               auto (the display's GPU), integrated or discrete
  -h, --help / -V, --version";

const BLINK: Duration = Duration::from_millis(530);

enum Event {
    Term(TermEvent),
    /// The machine is about to power off or reboot.
    Leaving,
}

/// Forwards terminal events to the window thread; wakeups collapse into one until drawn.
#[derive(Clone)]
struct Proxy {
    tx: EventLoopProxy<Event>,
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
            let _ = self.tx.send_event(Event::Term(event));
        }
    }
}

/// Takes image commands out of a program's output, and holds it back for a reader.
struct Tapped {
    filter: graphics::Filter<std::fs::File>,
    flow: Arc<Flow>,
}

impl Tap for Tapped {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        std::io::Read::read(&mut self.filter, buf)
    }
    fn waiting(&mut self, p: &Arc<Poller>, file: Option<std::fs::File>, e: PollEvent) -> PollEvent {
        self.flow.registered(p, file, e)
    }
}

struct Options {
    command: Option<(String, Vec<String>)>,
    dir: Option<std::path::PathBuf>,
    title: String,
    stats: bool,
    bench: bool,
    shot: Option<(String, Duration)>,
}

#[derive(Default)]
struct Mouse {
    pos: PhysicalPosition<f64>,
    cell: (usize, usize),
    left_half: bool,
    held: Option<u8>,
    selecting: bool,
    clicks: usize,
    last_click: Option<(Instant, (usize, usize))>,
    scroll: f64,
}

#[derive(Default)]
struct Bench {
    start: Option<Instant>,
    frames: u32,
    one_row: bool,
}

#[derive(Default)]
struct Stats {
    frames: u32,
    skipped: u32,
    build: Duration,
    draw: Duration,
    worst: Duration,
    last: Option<Instant>,
    gaps: Vec<f32>,
}

/// Everything that exists once the window does. Field order is drop order.
struct Win {
    gpu: Gpu,
    /// Shared with the thread that answers a program: whoever holds the clipboard may be slow.
    clipboard: Arc<Mutex<Clipboard>>,
    /// Such a thread is at work.
    answering: Arc<AtomicBool>,
    window: Arc<Window>,
    term: Arc<FairMutex<Term<Proxy>>>,
    pty: Sender,
    pty_file: std::fs::File,
    fonts: Fonts,
    screen: Screen,
    pictures: Pictures,
    size: Size,
    last: Params,
    resized: bool,
}

impl Win {
    fn store(&self, primary: bool, text: String) {
        let put = move |c: &Clipboard| if primary { c.store_primary(text) } else { c.store(text) };
        if let Ok(c) = self.clipboard.try_lock() {
            return put(&c);
        }
        let c = self.clipboard.clone();
        std::thread::spawn(move || put(&c.lock().unwrap()));
    }
}

struct App {
    /// Something was typed since the last Enter.
    typed: bool,
    /// What an input method is composing, and its cursor in it.
    preedit: Option<(String, Option<(usize, usize)>)>,
    /// Where the desktop thinks the cursor is, for the list of suggestions.
    ime_at: Option<[i32; 2]>,
    ime_on: bool,
    published: Option<flow::Published>,
    cfg: Config,
    opts: Options,
    proxy: Proxy,
    fonts: Option<JoinHandle<Result<Fonts, String>>>,
    boot: Option<JoinHandle<Result<Boot, String>>>,
    restricted: bool,
    win: Option<Win>,
    scale: f64,
    points: f32,
    initial_grid: bool,
    mods: ModifiersState,
    mouse: Mouse,
    focused: bool,
    /// Entirely behind other windows, which only macOS tells. It would make us wait for a frame.
    hidden: bool,
    /// The Option key that is held types characters, so it is no Alt.
    composes: bool,
    blink_on: bool,
    blink_at: Option<Instant>,
    started: Instant,
    stats: Stats,
    bench: Option<Bench>,
    error: Option<String>,
    /// Set at shutdown: keep the window up past the shell's exit, but not beyond this.
    leaving: Option<Instant>,
    /// When the shell started, unless the command came from -e. If it ends at once the window
    /// stays, or nobody could read why.
    shell_started: Option<Instant>,
    /// The shell is gone and any key closes the window.
    ended: bool,
    flow: Arc<Flow>,
    /// Output is waiting to be drawn at this time.
    due: Option<Instant>,
    last_draw: Instant,
    /// Value of `flow.bytes` at the last draw, and when last looked at.
    drawn_bytes: u64,
    row: Vec<rutty_term::Cell>,
    seen_bytes: u64,
    title: String,
    /// The title shows a notice until then.
    notice: Option<Instant>,
}

fn main() {
    let started = Instant::now();
    let mut opts = Options { command: None, dir: None, title: "rutty".into(), stats: false, bench: false, shot: None };
    let mut config = None;
    let mut gpu = None;
    let mut print = false;
    let (mut output, mut fps) = (None, None);
    let mut args = std::env::args().skip(1);
    let fail = |m: &str| -> ! {
        eprintln!("rutty: {m}");
        std::process::exit(2)
    };
    while let Some(a) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| fail(&format!("{a} needs a value")));
        match a.as_str() {
            "-e" | "--command" => {
                let cmd = value();
                opts.command = Some((cmd, args.by_ref().collect()));
            }
            "--config" => config = Some(value().into()),
            "--working-directory" => opts.dir = Some(value().into()),
            "-T" | "--title" => opts.title = value(),
            "--gpu" => {
                let v = value();
                gpu = Some(Choice::parse(&v).unwrap_or_else(|| fail("--gpu must be auto, integrated or discrete")));
            }
            "--output" => output = Some(Mode::parse(&value()).unwrap_or_else(|| fail("--output must be live, jump or log"))),
            "--fps" => fps = Some(Rate::parse(&value()).unwrap_or_else(|| fail("--fps must be vsync, 2x, a number or uncapped"))),
            "--print-config" => print = true,
            "--stats" => opts.stats = true,
            "--bench" => (opts.stats, opts.bench) = (true, true),
            "--screenshot" => {
                let path = value();
                let ms = value().parse().unwrap_or_else(|_| fail("--screenshot needs <file> <ms>"));
                opts.shot = Some((path, Duration::from_millis(ms)));
            }
            "-h" | "--help" => return println!("{USAGE}"),
            "-V" | "--version" => return println!("rutty {}", env!("CARGO_PKG_VERSION")),
            _ => fail(&format!("unknown option {a}\n\n{USAGE}")),
        }
    }
    if print {
        return println!("{}", Config::as_json(config));
    }
    let settings_file = config.as_ref().and_then(|p| std::path::absolute(p).ok()).and_then(|p| p.into_os_string().into_string().ok());
    let mut cfg = Config::load(config);
    cfg.file = settings_file;
    cfg.gpu = gpu.unwrap_or(cfg.gpu);
    (cfg.output, cfg.fps) = (output.unwrap_or(cfg.output), fps.unwrap_or(cfg.fps));
    let choice = cfg.gpu;
    let restricted = gpu::restrict_drivers(choice); // before any thread exists
    // Started from a Zellij pane or not, a new window is not inside it.
    for v in ["ZELLIJ", "ZELLIJ_SESSION_NAME", "ZELLIJ_SESSION_ID", "ZELLIJ_PANE_ID"] {
        // SAFETY: still the only thread.
        unsafe { std::env::remove_var(v) };
    }
    #[cfg(target_os = "macos")]
    mac::prepare();
    let event_loop = match EventLoop::<Event>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => fail(&format!("cannot connect to the desktop: {e}")),
    };

    // Fonts and the Vulkan driver load in parallel with window creation.
    let (family, size, ligatures) = (cfg.family.clone(), cfg.size, cfg.ligatures);
    let fonts = std::thread::spawn(move || {
        let mut fonts = Fonts::new(&family, size * DPP)?;
        if !ligatures {
            fonts.no_ligatures();
        }
        Ok::<_, String>(fonts)
    });
    let display = SendDisplay(event_loop.display_handle().unwrap().as_raw());
    let boot = std::thread::spawn(move || {
        let display = display;
        Boot::new(display.0, choice)
    });

    let proxy = Proxy { tx: event_loop.create_proxy(), pending: Arc::default(), graphics: graphics::Graphics::new() };
    let mut app = App {
        published: flow::Published::new(),
        bench: opts.bench.then(Bench::default),
        points: cfg.size,
        initial_grid: cfg.columns > 0 && cfg.lines > 0,
        cfg,
        opts,
        proxy,
        fonts: Some(fonts),
        boot: Some(boot),
        restricted,
        win: None,
        scale: 1.0,
        mods: ModifiersState::empty(),
        mouse: Mouse::default(),
        focused: true,
        hidden: false,
        composes: false,
        blink_on: true,
        blink_at: None,
        started,
        stats: Stats::default(),
        error: None,
        leaving: None,
        shell_started: None,
        ended: false,
        flow: Flow::new(),
        due: None,
        last_draw: started,
        drawn_bytes: 0,
        row: vec![],
        seen_bytes: 0,
        title: String::new(),
        notice: None,
        typed: false,
        preedit: None,
        ime_at: None,
        ime_on: false,
    };
    app.title = app.opts.title.clone();
    app.flow.log.store(app.cfg.output == Mode::Log, Ordering::Release);
    if let Err(e) = event_loop.run_app(&mut app) {
        app.error.get_or_insert(e.to_string());
    }
    if app.opts.stats {
        let s = &app.stats;
        let n = s.frames.max(1);
        eprintln!(
            "rutty: {} frames, {} skipped, build {:?} avg, draw {:?} avg, worst {:?}",
            s.frames, s.skipped, s.build / n, s.draw / n, s.worst
        );
    }
    if let (true, Some(w)) = (app.opts.stats, &mut app.win) {
        let gpu = w.gpu.gpu_ms.take().unwrap_or_default();
        eprintln!("rutty: GPU ms/frame {}", percentiles(gpu));
        // Gaps over 100 ms are pauses in output, not slow frames.
        let gaps = std::mem::take(&mut app.stats.gaps).into_iter().filter(|g| *g < 100.0).collect();
        eprintln!("rutty: ms between frames {}", percentiles(gaps));
    }
    drop(app.win.take());
    if let Some(e) = app.error {
        eprintln!("rutty: {e}");
        #[cfg(target_os = "macos")]
        mac::alert(&e);
        std::process::exit(1);
    }
}

fn percentiles(mut v: Vec<f32>) -> String {
    if v.is_empty() {
        return "n/a".into();
    }
    v.sort_by(f32::total_cmp);
    let at = |p: f32| v[((v.len() - 1) as f32 * p) as usize];
    format!("p50 {:.2}, p95 {:.2}, p99 {:.2}, max {:.2} ({} samples)", at(0.5), at(0.95), at(0.99), at(1.0), v.len())
}

struct SendDisplay(RawDisplayHandle);
// SAFETY: only used to pick instance extensions; the display outlives the thread.
unsafe impl Send for SendDisplay {}

impl App {
    fn ppem(&self) -> f32 {
        self.points * DPP * self.scale as f32
    }

    fn create(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let mut fonts = self.fonts.take().unwrap().join().map_err(|_| "font loading crashed")??;
        let grid = if self.initial_grid { (self.cfg.columns, self.cfg.lines) } else { (100, 30) };
        let pad = 2 * self.cfg.padding as usize;
        let attrs = Window::default_attributes()
            .with_title(&self.opts.title)
            .with_theme(Some(Theme::Dark))
            .with_inner_size(LogicalSize::new((grid.0 * fonts.m.w + pad) as f64, (grid.1 * fonts.m.h + pad) as f64));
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
        let term_cfg = TermConfig {
            history: self.cfg.history,
            commands: self.cfg.commands,
            memory: self.cfg.memory << 20,
            graphemes: self.cfg.graphemes,
            sixel: true,
        };
        let term = Arc::new(FairMutex::new(Term::new(term_cfg, size, self.proxy.clone())));
        self.shell_started = self.opts.command.is_none().then(Instant::now);
        let (prog, args) = match self.opts.command.take().or(self.cfg.shell.take()) {
            Some(s) => s,
            #[cfg(target_os = "macos")]
            None => mac::shell(),
            #[cfg(not(target_os = "macos"))]
            None => (std::env::var("SHELL").unwrap_or("/bin/sh".into()), vec![]),
        };
        let mut env = std::collections::HashMap::new();
        for (k, v) in [("TERM", "xterm-256color"), ("COLORTERM", "truecolor"), ("TERM_PROGRAM", "rutty")] {
            env.insert(k.to_owned(), v.to_owned());
        }
        #[cfg(target_os = "macos")]
        env.extend(mac::lang().map(|l| ("LANG".to_owned(), l)));
        if let Some(f) = self.cfg.file.take() {
            env.insert("RUTTY_CONFIG".into(), f); // for rutty-view
        }
        env.insert("RUTTY_OUTPUT".into(), self.cfg.output.name().into()); // for the bundled Zellij
        env.insert("RUTTY_SCROLLBACK".into(), format!("{} {} {}", self.cfg.history, self.cfg.commands, self.cfg.memory)); // too
        if let Some(p) = &mut self.published {
            p.set(self.cfg.fps, refresh_rate(&window));
            env.extend(p.path().map(|p| ("RUTTY_FPS_FILE".to_owned(), p.to_owned())));
        }
        if let Some(dir) = bundled_zellij() {
            env.extend(prefer_zellij(&dir, &std::env::var("PATH").unwrap_or_default()));
        }
        if let Some(dir) = viewer() {
            let path = env.remove("PATH").or_else(|| std::env::var("PATH").ok()).unwrap_or_default();
            env.insert("PATH".into(), format!("{path}:{dir}"));
        }
        let command = Command { program: prog, args, dir: self.opts.dir.take(), env: env.into_iter().collect() };
        let child: Child = rutty_term::spawn(command, window_size(size, &fonts)).map_err(|e| e.to_string())?;
        let copy = || child.file.try_clone().map_err(|e| e.to_string());
        let (pty_file, file) = (copy()?, copy()?);
        {
            let mut g = self.proxy.graphics.lock().unwrap();
            g.cell = (fonts.m.w as u32, fonts.m.h as u32);
            let [_, red, green, blue] = self.cfg.palette[257].to_be_bytes();
            g.background = [red, green, blue];
        }
        let tx = self.proxy.tx.clone();
        let reply = Box::new(move |s| drop(tx.send_event(Event::Term(TermEvent::Reply(s)))));
        let flow = self.flow.clone();
        let tap = Tapped { flow: flow.clone(), filter: graphics::Filter::new(file, flow, self.proxy.graphics.clone(), reply) };
        let pty = rutty_term::run(child, tap, term.clone(), self.proxy.clone()).map_err(|e| e.to_string())?;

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
        let screen = Screen::new((fonts.m.w, fonts.m.h));
        let last = Params::default();
        let tx = self.proxy.tx.clone();
        goodbye::watch(move || drop(tx.send_event(Event::Leaving)));
        self.win = Some(Win { gpu, clipboard, answering: Default::default(), window, term, pty, pty_file, fonts, screen, pictures: Pictures::default(), size, last, resized: false });
        Ok(())
    }

    fn draw(&mut self) {
        if self.bench.is_some() && self.started.elapsed() > Duration::from_secs(1) {
            return self.bench();
        }
        let shot = self.opts.shot.as_ref().filter(|s| self.started.elapsed() >= s.1).map(|s| s.0.clone());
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

        self.proxy.pending.store(false, Ordering::Release);
        (self.due, self.last_draw) = (None, t0);
        self.drawn_bytes = self.flow.bytes.load(Ordering::Relaxed);
        let mut term = w.term.lock();
        w.screen.compose = self.preedit.as_ref().map(|(text, at)| {
            let c = term.cursor();
            Compose { text: text.clone(), at: *at, row: c.line + term.offset(), col: c.col }
        });
        w.screen.cursor = term.modes().contains(TermMode::SHOW_CURSOR).then(|| (term.cursor().line + term.offset(), term.cursor().col));
        let range = w.screen.update(&mut term, &self.cfg.palette, &mut w.fonts);
        let m = w.fonts.m;
        let color = |i: usize| term.color(i).unwrap_or(self.cfg.palette[i]);
        let mut p = Params {
            grid: [w.screen.cols as i32, w.screen.rows as i32],
            cell: [m.w as i32, m.h as i32],
            pad: [self.cfg.padding as i32; 2],
            cursor_color: color(258),
            background: color(257),
            line_y: m.line_y,
            line_h: m.line_h,
            strike_y: m.strike_y,
            inv_cell: [1.0 / m.w as f32, 1.0 / m.h as f32],
            ..Default::default()
        };
        let mut g = self.proxy.graphics.lock().unwrap();
        let alternate = term.modes().contains(TermMode::ALT_SCREEN);
        if g.crowded() {
            g.drop_unused(term.links());
        }
        let draws = g.visible(&w.screen.tags, &w.screen.text, alternate);
        w.pictures.uploads.extend(g.uploads(&draws));
        w.pictures.freed.append(&mut g.freed);
        drop(g);
        let (shape, blinking) = term.cursor_style();
        let cursor = term.cursor();
        let (line, mut col) = (cursor.line, cursor.col);
        let row = line + term.offset();
        if term.modes().contains(TermMode::SHOW_CURSOR) && row < w.screen.rows {
            let cells = &mut self.row;
            term.read(line as i32, cells);
            col -= (cells[col].is_spacer() && col > 0) as usize;
            p.cursor = [col as i32, row as i32];
            p.cursor_width = 1 + cells[col].is_wide() as i32;
            p.cursor_shape = match shape {
                _ if !self.focused => 4,
                Shape::Block => 1,
                Shape::Beam => 2,
                Shape::Underline => 3,
            };
        }
        drop(term);
        let mut composing = false;
        if w.screen.compose.as_ref().is_some_and(|c| c.row < w.screen.rows) {
            composing = true;
            p.cursor = [w.screen.compose_col.unwrap_or(0) as i32, row as i32];
            p.cursor_width = 1;
            p.cursor_shape = if w.screen.compose_col.is_some() { 2 } else { 0 };
        }
        // The suggestions open next to this, so tell even if the program hides its cursor.
        let place = [if composing && p.cursor_shape != 0 { p.cursor[0] } else { col as i32 }, row as i32];
        if self.ime_on && self.ime_at != Some(place) && row < w.screen.rows {
            self.ime_at = Some(place);
            let at = |i: usize, size: usize| place[i] * size as i32 + self.cfg.padding as i32;
            w.window.set_ime_cursor_area(PhysicalPosition::new(at(0, m.w), at(1, m.h)), PhysicalSize::new(m.w as u32, m.h as u32));
        }
        let blinks = blinking && !composing && self.focused && p.cursor_shape != 0;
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
        let mut dirty = range.is_some();
        let l = w.last;
        let cursor = |p: &Params| (p.cursor, p.cursor_shape, p.cursor_width, p.cursor_color);
        if cursor(&l) != cursor(&p) {
            dirty = true;
            for c in [&l, &p] {
                if let Some(s) = w.screen.spans.get_mut(c.cursor[1] as usize) {
                    screen::widen(s, (c.cursor[0] as u16, (c.cursor[0] + c.cursor_width) as u16));
                }
            }
        }
        if draws != w.pictures.draws {
            dirty = true;
            let old = w.pictures.draws.iter().filter(|d| !draws.contains(d));
            for d in old.chain(draws.iter().filter(|d| !w.pictures.draws.contains(d))) {
                let cell = |v: f32, size: usize, max: usize| (v.max(0.0) as usize).div_ceil(size).min(max);
                let [x, y, dw, dh] = d.dst;
                let cols = ((x as usize / m.w) as u16, cell((x + dw).ceil(), m.w, w.screen.cols) as u16);
                let last = cell((y + dh).ceil(), m.h, w.screen.rows);
                for r in (y.max(0.0) as usize / m.h).min(last)..last {
                    screen::widen(&mut w.screen.spans[r], cols);
                }
            }
            w.pictures.draws = draws;
        }
        let strip = |p: &Params| Params { cursor: [0; 2], cursor_shape: 0, cursor_width: 0, cursor_color: 0, ..*p };
        let everything = strip(&l) != strip(&p);
        if !dirty && !everything && shot.is_none() {
            self.stats.skipped += 1;
            return;
        }
        let t1 = Instant::now();
        let s = &mut w.screen;
        let window = &w.window;
        // Without a frame callback nothing ties us to the display. Unfocused may mean hidden,
        // where that would only waste power.
        let outrun = self.focused && self.cfg.fps.interval(refresh_rate(window)).1;
        let damage = (!everything).then_some(&s.spans[..]);
        let r = w.gpu.draw(&p, &s.cells, &mut s.stale, &mut s.atlas, &mut w.pictures, damage, shot.as_deref(), || {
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
            self.error.get_or_insert_default(); // empty: exit cleanly
        }
    }

    /// New output has arrived: draw it now, or when its turn comes.
    fn output(&mut self) {
        let Some(w) = &self.win else { return };
        let now = Instant::now();
        let bytes = self.flow.bytes.load(Ordering::Relaxed);
        let hz = refresh_rate(&w.window);
        if let Some(p) = &mut self.published {
            p.set(self.cfg.fps, hz);
        }
        let (interval, _) = self.cfg.fps.interval(hz);
        let mut at = self.last_draw + Duration::from_secs_f32(interval);
        let screenful = (w.size.cols * w.size.lines) as u64;
        if self.cfg.output == Mode::Jump && bytes - self.drawn_bytes > screenful && !self.mode().contains(TermMode::ALT_SCREEN) {
            // Wait for a pause, but show a sign of life when there is none.
            let quiet = bytes == self.seen_bytes;
            let settled = if quiet { now } else { now + Duration::from_millis(20) };
            at = at.max(settled.min((self.last_draw + Duration::from_millis(500)).max(now)));
        }
        self.seen_bytes = bytes;
        if at <= now {
            self.due = None;
            w.window.request_redraw();
        } else {
            self.due = Some(at);
        }
    }

    /// Tell the reading side how far back the user is, so that text stays put in log mode.
    fn update_flow(&self) {
        let Some(w) = &self.win else { return };
        let term = w.term.lock();
        let reading = self.cfg.output == Mode::Log && term.offset() > 0;
        self.flow.set_room(reading.then(|| term.room()), term.cols());
    }

    fn zoom(&mut self, points: f32) {
        self.points = points.clamp(4.0, 100.0);
        self.relayout();
    }

    /// None for the next mode.
    fn set_mode(&mut self, mode: Option<Mode>) {
        // In Zellij the scrollback is Zellij's, so the mode is too, one for each pane. Ours
        // understands these keys, which no keyboard sends: all four modifiers and a letter.
        let ours = bundled_zellij().and_then(|d| std::fs::canonicalize(d + "/zellij").ok());
        let front = self.win.as_ref().and_then(|w| goodbye::zellij(&w.pty_file));
        if let (Some(ours), Some(pid)) = (ours, front)
            && goodbye::exe(pid).is_some_and(|exe| exe == ours)
        {
            let key = match mode {
                None => 'm',
                Some(Mode::Live) => 'v',
                Some(Mode::Jump) => 'j',
                Some(Mode::Log) => 'l',
            };
            return self.write(format!("\x1b[{};16u", key as u32).into_bytes());
        }
        self.cfg.output = mode.unwrap_or(self.cfg.output.next());
        self.flow.log.store(self.cfg.output == Mode::Log, Ordering::Release);
        self.update_flow();
        if let Some(w) = &self.win {
            w.window.set_title(&format!("output: {}", self.cfg.output.name()));
            self.notice = Some(Instant::now() + Duration::from_millis(1500));
        }
    }

    fn set_title(&mut self, title: String) {
        self.title = title;
        if let (None, Some(w)) = (self.notice, &self.win) {
            w.window.set_title(&self.title);
        }
    }

    /// Draw what is on screen as fast as possible: all of it, then a single row. One frame
    /// per event loop turn, since the compositor hands buffers back through that loop.
    fn bench(&mut self) {
        let (Some(w), Some(b)) = (&mut self.win, &mut self.bench) else { return };
        if b.start.is_none() {
            w.gpu.gpu_ms = Some(vec![]);
            (b.start, b.frames) = (Some(Instant::now()), 0);
        }
        let mut spans = vec![screen::CLEAN; w.screen.rows];
        spans[w.screen.rows / 2] = (0, w.screen.cols as u16);
        let s = &mut w.screen;
        let damage = b.one_row.then_some(&spans[..]);
        match w.gpu.draw(&w.last, &s.cells, &mut s.stale, &mut s.atlas, &mut w.pictures, damage, None, || {}) {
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
            eprintln!("rutty: {}x{} {what} {fps:>6.0} fps, GPU busy ms {}", px.width, px.height, percentiles(ms));
            if b.one_row {
                self.error.get_or_insert_default(); // done: exit cleanly
            }
            (b.one_row, b.start) = (true, None);
        }
    }

    /// Recompute the grid after a window, font or scale change.
    fn relayout(&mut self) {
        let ppem = self.ppem();
        let Some(w) = &mut self.win else { return };
        let old = w.fonts.m;
        w.fonts.set_size(ppem);
        if w.fonts.m != old {
            w.screen.reset_glyphs((w.fonts.m.w, w.fonts.m.h));
            self.proxy.graphics.lock().unwrap().cell = (w.fonts.m.w as u32, w.fonts.m.h as u32);
        }
        let size = grid_size(w.window.inner_size(), &w.fonts, self.cfg.padding);
        if size != w.size || w.fonts.m != old {
            w.size = size;
            w.term.lock().resize(size);
            w.pty.send(Input::Resize(window_size(size, &w.fonts)));
        }
        w.window.request_redraw();
    }

    fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        if let Some(w) = &self.win {
            w.pty.send(Input::Bytes(bytes.into()));
        }
    }

    /// Send user input: also jumps to the bottom, clears the selection, restarts the blink.
    fn input(&mut self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        // Something and then Enter, at the shell, is a command. Its output is kept together.
        let entered = bytes.contains(&b'\r') && (self.typed || bytes.len() > 1);
        self.typed = !bytes.is_empty() && !bytes.ends_with(b"\r") || self.typed && !bytes.contains(&b'\r');
        if let Some(w) = &self.win {
            let mut t = w.term.lock();
            if entered && rutty_term::at_shell(&w.pty_file) {
                t.entered();
            }
            if t.offset() != 0 {
                t.scroll(Scroll::Bottom);
                w.window.request_redraw();
            }
            if t.selection.take().is_some() {
                w.window.request_redraw();
            }
            drop(t);
            self.update_flow();
        }
        if self.blink_at.is_some() {
            (self.blink_on, self.blink_at) = (true, Some(Instant::now() + BLINK));
        }
        self.write(bytes);
    }

    fn mode(&self) -> TermMode {
        self.win.as_ref().map_or(TermMode::empty(), |w| w.term.lock().modes())
    }

    fn scroll(&self, s: Scroll) {
        if let Some(w) = &self.win {
            w.term.lock().scroll(s);
            w.window.request_redraw();
            self.update_flow();
        }
    }

    fn paste(&mut self, primary: bool) {
        let Some(w) = &self.win else { return };
        let c = w.clipboard.lock().unwrap();
        let text = if primary { c.load_primary() } else { c.load() };
        drop(c);
        let Ok(text) = text else { return };
        if text.is_empty() {
            return;
        }
        let bytes = if self.mode().contains(TermMode::BRACKETED_PASTE) {
            // Escapes in the text could end the bracket early and run commands.
            format!("\x1b[200~{}\x1b[201~", text.replace(['\x1b', '\x03'], ""))
        } else {
            text.replace("\r\n", "\r").replace('\n', "\r")
        };
        self.input(bytes.into_bytes());
    }

    fn copy(&self, primary: bool) {
        let Some(w) = &self.win else { return };
        let text = w.term.lock().selected_text();
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            w.store(primary, text);
        }
    }

    fn key(&mut self, ev: KeyEvent) {
        let base = ev.key_without_modifiers();
        let pressed = ev.state == ElementState::Pressed;
        let (ctrl, shift, alt) = (self.mods.control_key(), self.mods.shift_key(), self.mods.alt_key());
        let mode = self.mode();
        if pressed {
            let name = match &base {
                Key::Named(n) => format!("{n:?}"),
                Key::Character(c) => c.to_lowercase(),
                _ => String::new(),
            };
            let typed = if let Key::Character(c) = &ev.logical_key { c.as_str() } else { "" };
            let mods = Mods { ctrl, shift, alt, sup: self.mods.super_key() };
            // An application on the alternate screen does its own scrolling.
            let history = !mode.contains(TermMode::ALT_SCREEN);
            let action = self.cfg.action(&name, typed, mods);
            #[cfg(target_os = "macos")]
            if action.is_none() && mods == (Mods { sup: true, ..Mods::default() }) {
                match name.as_str() {
                    "n" => return mac::new_window(),
                    "w" => {
                        self.error.get_or_insert_default(); // empty: exit cleanly
                        return;
                    }
                    _ => {}
                }
            }
            match action {
                Some(Action::Chars(c)) => return self.input(c.into_bytes()),
                Some(Action::None) => return,
                Some(Action::Copy) => return self.copy(false),
                Some(Action::Paste) => return self.paste(false),
                Some(Action::PasteSelection) => return self.paste(true),
                Some(Action::IncreaseFontSize) => return self.zoom(self.points + 1.0),
                Some(Action::DecreaseFontSize) => return self.zoom(self.points - 1.0),
                Some(Action::ResetFontSize) => return self.zoom(self.cfg.size),
                Some(Action::NextOutputMode) => return self.set_mode(None),
                Some(Action::OutputLive) => return self.set_mode(Some(Mode::Live)),
                Some(Action::OutputJump) => return self.set_mode(Some(Mode::Jump)),
                Some(Action::OutputLog) => return self.set_mode(Some(Mode::Log)),
                Some(Action::ScrollPageUp) if history => return self.scroll(Scroll::PageUp),
                Some(Action::ScrollPageDown) if history => return self.scroll(Scroll::PageDown),
                Some(Action::ScrollToTop) if history => return self.scroll(Scroll::Top),
                Some(Action::ScrollToBottom) if history => return self.scroll(Scroll::Bottom),
                _ => {}
            }
        }
        // Cmd is for the Mac, unless a program asked for every key.
        if cfg!(target_os = "macos") && self.mods.super_key() && !mode.intersects(TermMode::KITTY_KEYBOARD) {
            return;
        }
        let mut mods = self.mods;
        if self.composes && matches!(ev.logical_key, Key::Character(_)) {
            mods.remove(ModifiersState::ALT);
        }
        let input = keys::KeyInput {
            key: &ev.logical_key,
            base: &base,
            text: ev.text_with_all_modifiers().unwrap_or(""),
            location: ev.location,
            pressed,
            repeat: ev.repeat,
            mods,
        };
        if let Some(bytes) = keys::encode(&input, mode) {
            if pressed { self.input(bytes) } else { self.write(bytes) }
        }
    }

    fn mouse_point(&self, w: &Win, term: &Term<Proxy>) -> Point {
        let (col, row) = (self.mouse.cell.0.min(term.cols() - 1), self.mouse.cell.1.min(w.size.lines - 1));
        Point { line: row as i32 - term.offset() as i32, col }
    }

    fn report(&self, mode: TermMode, button: u8, pressed: bool) {
        let (c, r) = self.mouse.cell;
        if let Some(b) = keys::mouse(mode, button, self.mods, c, r, pressed) {
            self.write(b);
        }
    }

    fn mouse_moved(&mut self, pos: PhysicalPosition<f64>) {
        let Some(w) = &self.win else { return };
        let pad = self.cfg.padding as f64;
        let (cw, ch) = (w.fonts.m.w as f64, w.fonts.m.h as f64);
        let x = (pos.x - pad).max(0.0) / cw;
        let y = (pos.y - pad).max(0.0) / ch;
        let cell = ((x as usize).min(w.size.cols - 1), (y as usize).min(w.size.lines - 1));
        let left_half = x.fract() < 0.5 && (x as usize) < w.size.cols;
        let moved = cell != self.mouse.cell;
        if !moved && left_half == self.mouse.left_half && pos.y >= 0.0 {
            self.mouse.pos = pos;
            return;
        }
        (self.mouse.pos, self.mouse.cell, self.mouse.left_half) = (pos, cell, left_half);

        if self.mouse.selecting {
            let mut term = w.term.lock();
            let over = if pos.y < 0.0 { 1 } else if pos.y > pad + ch * w.size.lines as f64 { -1 } else { 0 };
            if over != 0 {
                term.scroll(Scroll::Lines(over));
            }
            let p = self.mouse_point(w, &term);
            if let Some(s) = &mut term.selection {
                s.update(p, !left_half);
            }
            drop(term);
            w.window.request_redraw();
            self.update_flow();
        } else if moved && !self.mods.shift_key() {
            let mode = self.mode();
            match self.mouse.held {
                Some(b) if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) => {
                    self.report(mode, b + 32, true)
                }
                None if mode.contains(TermMode::MOUSE_MOTION) => self.report(mode, 35, true),
                _ => {}
            }
        }
    }

    fn mouse_button(&mut self, button: MouseButton, pressed: bool) {
        let code = match button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            _ => return,
        };
        let mode = self.mode();
        let reporting = mode.intersects(TermMode::MOUSE) && !self.mods.shift_key();
        if !pressed && self.mouse.selecting && code == 0 {
            self.mouse.selecting = false;
            return self.copy(true);
        }
        // Where the application uses the mouse, plain Ctrl+click is its own (Zellij draws a pane
        // with it), and Shift is how one talks to the terminal instead.
        let link = self.cfg.open_link.is_some_and(|l| {
            let shift = if mode.intersects(TermMode::MOUSE) { true } else { l.shift };
            let m = self.mods;
            (m.control_key(), m.alt_key(), m.super_key()) == (l.ctrl, l.alt, l.sup) && m.shift_key() >= shift
        });
        if pressed && code == 0 && link {
            if let Some(url) = self.url_under_mouse() {
                return open_url(&url);
            }
        }
        let was_held = self.mouse.held;
        self.mouse.held = pressed.then_some(code);
        if reporting {
            if pressed || was_held.is_some() {
                self.report(mode, code, pressed);
            }
            return;
        }
        if !pressed {
            return;
        }
        match code {
            0 => {
                let now = Instant::now();
                let cell = self.mouse.cell;
                let again = self.mouse.last_click.is_some_and(|(t, c)| now - t < Duration::from_millis(400) && c == cell);
                self.mouse.clicks = if again { self.mouse.clicks % 3 + 1 } else { 1 };
                self.mouse.last_click = Some((now, cell));
                let ty = match self.mouse.clicks {
                    2 => Kind::Word,
                    3 => Kind::Lines,
                    _ if self.mods.control_key() => Kind::Block,
                    _ => Kind::Simple,
                };
                let Some(w) = &self.win else { return };
                let mut term = w.term.lock();
                let p = self.mouse_point(w, &term);
                term.selection = Some(Selection::new(ty, p, !self.mouse.left_half));
                drop(term);
                w.window.request_redraw();
                self.mouse.selecting = true;
            }
            1 => self.paste(true),
            _ => {}
        }
    }

    fn wheel(&mut self, delta: MouseScrollDelta) {
        let Some(w) = &self.win else { return };
        self.mouse.scroll += match delta {
            MouseScrollDelta::LineDelta(_, y) => y as f64 * 3.0,
            MouseScrollDelta::PixelDelta(p) => p.y / w.fonts.m.h as f64,
        };
        let lines = self.mouse.scroll.trunc() as i32;
        self.mouse.scroll -= lines as f64;
        if lines == 0 {
            return;
        }
        let mode = self.mode();
        let n = lines.unsigned_abs() as usize;
        if mode.intersects(TermMode::MOUSE) && !self.mods.shift_key() {
            // Applications expect one report per wheel notch, not per line.
            let notches = if matches!(delta, MouseScrollDelta::LineDelta(..)) { n.div_ceil(3) } else { n };
            for _ in 0..notches {
                self.report(mode, if lines > 0 { 64 } else { 65 }, true);
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) && !self.mods.shift_key() {
            let c = if lines > 0 { 'A' } else { 'B' };
            let lead = if mode.contains(TermMode::APP_CURSOR) { 'O' } else { '[' };
            self.write(format!("\x1b{lead}{c}").repeat(n).into_bytes());
        } else {
            self.scroll(Scroll::Lines(lines));
        }
    }

    fn url_under_mouse(&self) -> Option<String> {
        let w = self.win.as_ref()?;
        let term = w.term.lock();
        let p = self.mouse_point(w, &term);
        let mut row = vec![];
        term.read(p.line, &mut row);
        if let Some(uri) = term.link(row[p.col]).filter(|uri| !uri.starts_with(graphics::TAG)) {
            return Some(uri.to_owned());
        }
        let text: Vec<char> = row.iter().map(|c| term.char(*c)).collect();
        find_url(&text, p.col)
    }
}

/// The URL covering column `at`, if any.
fn find_url(text: &[char], at: usize) -> Option<String> {
    let ok = |c: char| !c.is_whitespace() && !c.is_control() && !"<>\"'`{}|│┃".contains(c);
    if !ok(*text.get(at)?) {
        return None;
    }
    let start = (0..=at).rev().take_while(|&i| ok(text[i])).last()?;
    let word: String = text[start..].iter().take_while(|c| ok(**c)).collect();
    let from = ["https://", "http://", "file://"].iter().filter_map(|s| word.find(s)).min()?;
    let mut url = &word[from..];
    while let Some(c) = url.chars().last() {
        let unmatched = c == ')' && url.matches('(').count() < url.matches(')').count();
        if !unmatched && !".,;:!?]".contains(c) {
            break;
        }
        url = &url[..url.len() - c.len_utf8()];
    }
    let first = start + word[..from].chars().count();
    (first..first + url.chars().count()).contains(&at).then(|| url.to_owned())
}

fn open_url(url: &str) {
    // OSC 8 links are chosen by whatever printed them, so only open known schemes.
    if !["https://", "http://", "file://", "mailto:"].iter().any(|s| url.starts_with(s)) {
        return;
    }
    let null = std::process::Stdio::null;
    let open = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
    match std::process::Command::new(open).arg(url).stdin(null()).stdout(null()).stderr(null()).spawn() {
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("rutty: cannot run {open}: {e}"),
    }
}

/// Directory of the Zellij that ships with rutty: `lib/rutty` when installed (`Helpers` in the Mac app), else the
/// source tree's `bundle`, filled by bundle-zellij.sh.
fn bundled_zellij() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let installed = exe.parent()?.parent()?.join(if cfg!(target_os = "macos") { "Helpers" } else { "lib/rutty" });
    let dirs = [installed, concat!(env!("CARGO_MANIFEST_DIR"), "/bundle").into()];
    dirs.into_iter().find(|d| d.join("zellij").is_file())?.into_os_string().into_string().ok()
}

/// Directory of rutty-view, which is installed next to rutty.
fn viewer() -> Option<String> {
    let dir = std::env::current_exe().ok()?.parent()?.to_owned();
    dir.join("rutty-view").is_file().then(|| dir.into_os_string().into_string().ok())?
}

/// Environment that makes `zellij` mean the one in `dir`. Shell start-up files often put
/// their own directories first in PATH, so bash also gets a function, which beats PATH.
fn prefer_zellij(dir: &str, path: &str) -> [(String, String); 2] {
    let quoted = format!("'{}'", format!("{dir}/zellij").replace('\'', "'\\''"));
    [
        ("PATH".into(), format!("{dir}:{path}")),
        ("BASH_FUNC_zellij%%".into(), format!("() {{ {quoted} \"$@\"; }}")),
    ]
}

fn refresh_rate(w: &Window) -> f32 {
    w.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map_or(60.0, |r| r as f32 / 1e3)
}

fn px_str(p: PhysicalSize<u32>) -> String {
    format!("{}x{}", p.width, p.height)
}

fn grid_size(px: PhysicalSize<u32>, f: &Fonts, pad: u32) -> Size {
    let fit = |total: u32, cell: usize, min: usize| ((total.saturating_sub(2 * pad)) as usize / cell).clamp(min, 1000);
    Size { cols: fit(px.width, f.m.w, 2), lines: fit(px.height, f.m.h, 1) }
}

fn window_size(s: Size, f: &Fonts) -> [u16; 4] {
    [s.cols as u16, s.lines as u16, f.m.w as u16, f.m.h as u16]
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
            // The screenshot and the benchmark start from a redraw.
            let mut redraw = self.opts.shot.is_some() || self.bench.is_some();
            if self.leaving.is_some_and(|t| t <= now) {
                self.error.get_or_insert_default(); // still here: exit cleanly
            }
            if self.blink_at.is_some_and(|t| t <= now) {
                (self.blink_on, self.blink_at) = (!self.blink_on, Some(now + BLINK));
                redraw = true;
            }
            if self.notice.is_some_and(|t| t <= now) {
                self.notice = None;
                self.set_title(self.title.clone());
            }
            if self.due.is_some_and(|t| t <= now) {
                self.output();
            }
            if let (true, Some(w)) = (redraw, &self.win) {
                w.window.request_redraw();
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
        el.set_control_flow(match [self.blink_at, shot, self.leaving, bench, self.due, self.notice].into_iter().flatten().min() {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ev: Event) {
        let Some(w) = &self.win else { return };
        let ev = match ev {
            Event::Term(ev) => ev,
            Event::Leaving => {
                self.leaving = Some(Instant::now() + Duration::from_secs(5));
                return goodbye::dismiss_zellij(&w.pty_file);
            }
        };
        match ev {
            TermEvent::Wakeup => self.output(),
            TermEvent::CursorStyle => {
                self.blink_at = None;
                w.window.request_redraw();
            }
            TermEvent::Title(t) => self.set_title(t.unwrap_or_else(|| self.opts.title.clone())),
            TermEvent::Reply(s) => self.write(s.into_bytes()),
            TermEvent::Copy { primary, text } => w.store(primary, text),
            TermEvent::Paste { primary, prefix, end } if self.cfg.clipboard_read => {
                if w.answering.swap(true, Ordering::AcqRel) {
                    return self.write(format!("\x1b]{prefix}{end}").into_bytes()); // one at a time
                }
                let (clipboard, answering, tx) = (w.clipboard.clone(), w.answering.clone(), self.proxy.tx.clone());
                std::thread::spawn(move || {
                    let c = clipboard.lock().unwrap();
                    let text = if primary { c.load_primary() } else { c.load() }.unwrap_or_default();
                    drop(c);
                    answering.store(false, Ordering::Release);
                    let text = base64::engine::general_purpose::STANDARD.encode(text);
                    drop(tx.send_event(Event::Term(TermEvent::Reply(format!("\x1b]{prefix}{text}{end}")))));
                });
            }
            TermEvent::Color { index, prefix, end } => {
                let set = w.term.lock().color(index);
                let [_, r, g, b] = set.unwrap_or(self.cfg.palette[index]).to_be_bytes();
                self.write(format!("\x1b]{prefix};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}{end}").into_bytes());
            }
            TermEvent::PixelSize => {
                let [cols, lines, cw, ch] = window_size(w.size, &w.fonts).map(u32::from);
                self.write(format!("\x1b[4;{};{}t", lines * ch, cols * cw).into_bytes());
            }
            TermEvent::ImageSize => {
                let [cols, lines, cw, ch] = window_size(w.size, &w.fonts).map(u32::from);
                self.write(format!("\x1b[?2;0;{};{}S", cols * cw, lines * ch).into_bytes());
            }
            TermEvent::Bell if !self.focused => w.window.request_user_attention(Some(winit::window::UserAttentionType::Informational)),
            // The rest of the output is still being read; Exit follows.
            TermEvent::ChildExit(_) if self.shell_started.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) => {
                self.ended = self.leaving.is_none();
            }
            TermEvent::Exit if self.ended => {
                let note = b"\r\n\x1b[0;7m The shell ended right away. Press any key to close. \x1b[0m\x1b[?25l";
                Parser::new().advance(&mut *w.term.lock(), note);
                w.window.request_redraw();
            }
            TermEvent::Exit | TermEvent::ChildExit(_) if self.leaving.is_none() => el.exit(),
            _ => {}
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::Resized(_) => self.relayout(),
            WindowEvent::ScaleFactorChanged { scale_factor, mut inner_size_writer } => {
                self.scale = scale_factor;
                self.relayout();
                if let (true, Some(w)) = (self.initial_grid, &self.win) {
                    // Keep the configured columns and lines at the display's real scale.
                    let m = w.fonts.m;
                    let pad = 2 * self.cfg.padding;
                    let _ = inner_size_writer.request_inner_size(PhysicalSize::new(
                        (self.cfg.columns * m.w) as u32 + pad,
                        (self.cfg.lines * m.h) as u32 + pad,
                    ));
                }
                self.initial_grid = false;
            }
            WindowEvent::Focused(f) => {
                self.focused = f;
                self.blink_at = None;
                if self.mode().contains(TermMode::FOCUS_IN_OUT) {
                    self.write(if f { &b"\x1b[I"[..] } else { &b"\x1b[O"[..] });
                }
                if let Some(w) = &self.win {
                    w.window.request_redraw();
                }
            }
            WindowEvent::Occluded(hidden) => {
                self.hidden = hidden;
                if let (false, Some(w)) = (hidden, &self.win) {
                    w.window.request_redraw();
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
                if self.ended && event.state == ElementState::Pressed && event.text.is_some() {
                    return el.exit();
                }
                self.key(event)
            }
            WindowEvent::Ime(ime) => {
                let old = self.preedit.take();
                match ime {
                    Ime::Enabled => (self.ime_on, self.ime_at) = (true, None),
                    Ime::Disabled => self.ime_on = false,
                    Ime::Commit(s) => self.input(s.into_bytes()),
                    Ime::Preedit(text, at) if !text.is_empty() => {
                        self.preedit = Some((text, at));
                        self.input(&b""[..]); // back to the bottom, as when typing
                    }
                    Ime::Preedit(..) => {}
                }
                if let (true, Some(w)) = (self.preedit != old, &self.win) {
                    w.window.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => self.mouse_moved(position),
            WindowEvent::MouseInput { state, button, .. } => self.mouse_button(button, state == ElementState::Pressed),
            WindowEvent::MouseWheel { delta, .. } => self.wheel(delta),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bash_prefers_the_bundled_zellij() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("rutty-test-{}", std::process::id()));
        let make = |name: &str| {
            let d = root.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("zellij"), format!("#!/bin/sh\necho {name}: \"$@\"\n").replace("it's", "bundled")).unwrap();
            std::fs::set_permissions(d.join("zellij"), PermissionsExt::from_mode(0o755)).unwrap();
            d.into_os_string().into_string().unwrap()
        };
        let (ours, other) = (make("it's ours"), make("other"));
        let run = |script: &str| {
            let mut c = std::process::Command::new("/bin/bash");
            c.args(["--norc", "-c", script]).envs(prefer_zellij(&ours, "/usr/bin:/bin"));
            String::from_utf8(c.output().unwrap().stdout).unwrap()
        };
        assert_eq!(run("zellij a 'b c'"), "bundled ours: a b c\n");
        assert_eq!(run(&format!("PATH={other}:$PATH; zellij x")), "bundled ours: x\n");
        assert_eq!(run("env zellij x"), "bundled ours: x\n"); // PATH alone, for other shells
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finds_urls() {
        let t: Vec<char> = "see (https://a.b/c_(d)), or │http://x.y. ok".chars().collect();
        assert_eq!(find_url(&t, 10).as_deref(), Some("https://a.b/c_(d)"));
        assert_eq!(find_url(&t, 30).as_deref(), Some("http://x.y"));
        assert_eq!(find_url(&t, 1), None);
        assert_eq!(find_url(&t, 4), None);
    }
}
