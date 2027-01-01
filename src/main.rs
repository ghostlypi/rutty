//! rutty: a small, fast Vulkan terminal for Wayland.
mod boxdraw;
mod canvas;
mod config;
mod ease;
mod flow;
mod font;
#[cfg(not(target_os = "macos"))]
mod fontconfig;
#[cfg(target_os = "macos")]
#[path = "coretext.rs"]
mod fontconfig;
mod gpu;
mod graphics;
mod input;
mod keeper;
mod keys;
mod layout;
#[cfg(target_os = "macos")]
mod mac;
mod pane;
mod screen;
mod session;
#[path = "../view/src/settings.rs"]
mod settings;
mod sixel;
mod tire;
mod ui;
mod window;

use config::Config;
use flow::{Mode, Rate};
use font::Fonts;
use gpu::{Boot, Choice};
use keeper::Want;
use rutty_term::Size;
use std::time::{Duration, Instant};
use window::{App, Event};
use winit::dpi::PhysicalSize;
use winit::event_loop::EventLoop;
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use winit::window::Window;

/// Pixels per point at a scale of 1. The Mac counts a point as a pixel.
const DPP: f32 = if cfg!(target_os = "macos") { 1.0 } else { 96.0 / 72.0 };

const USAGE: &str = "Usage: rutty [options] [-e command [args...]]

  -e, --command <cmd...>          run a command instead of the shell
      --config <file>             config file (default ~/.config/rutty/rutty.json,
                                  rutty.toml, then Alacritty's alacritty.toml)
      --print-config              print the config file in use as JSON, then exit
      --working-directory <dir>   start in this directory
      --new-window                do not bring back a window that was closed
  -T, --title <title>             window title
      --output <mode>             a lot of output at once: auto, live, jump (to the end) or log
      --fps <rate>                vsync, a multiple such as 2x, a number, or uncapped
      --stats                     print frame timings on exit
      --bench                     draw uncapped for 4 s, report GPU busy time and FPS
      --screenshot <file> <ms>    save a PPM of the window after <ms>, then exit
      --gpu <which>               auto (the display's GPU), integrated or discrete
  -h, --help / -V, --version";

pub struct Options {
    command: Option<(String, Vec<String>)>,
    dir: Option<std::path::PathBuf>,
    title: String,
    stats: bool,
    bench: bool,
    shot: Option<(String, Duration)>,
    want: Want,
    /// Let the keeper have what is in this window.
    keeper: bool,
    /// For further windows.
    pass: Vec<String>,
}

fn main() {
    let started = Instant::now();
    if std::env::args().nth(1).as_deref() == Some("--keeper") {
        if let Err(e) = keeper::run(std::env::args().nth(2).and_then(|n| n.parse().ok())) {
            eprintln!("rutty: {e}");
            std::process::exit(1);
        }
        return;
    }
    let mut opts = Options { command: None, dir: None, title: "rutty".into(), stats: false, bench: false, shot: None, want: Want::Any, keeper: true, pass: vec![] };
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
                (opts.command, opts.want) = (Some((cmd, args.by_ref().collect())), Want::New);
            }
            "--new-window" => opts.want = Want::New,
            // One that the keeper has, for our own use.
            "--window" => opts.want = Want::This(value().parse().unwrap_or_else(|_| fail("--window needs a number"))),
            "--config" => config = Some(value().into()),
            "--working-directory" => (opts.dir, opts.want) = (Some(value().into()), Want::New),
            "-T" | "--title" => opts.title = value(),
            "--gpu" => {
                let v = value();
                opts.pass.extend(["--gpu".into(), v.clone()]);
                gpu = Some(Choice::parse(&v).unwrap_or_else(|| fail("--gpu must be auto, integrated or discrete")));
            }
            "--output" => output = Some(Mode::parse(&value()).unwrap_or_else(|| fail("--output must be auto, live, jump or log"))),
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
    opts.pass.extend(cfg.file.iter().flat_map(|f| ["--config".into(), f.clone()]));
    // Pictures of a window and measurements are of a window alone, unless a test says otherwise.
    opts.keeper = !opts.bench && (opts.shot.is_none() || std::env::var_os("RUTTY_KEEPER").is_some());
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

    let mut app = App::new(cfg, opts, event_loop.create_proxy(), started, restricted);
    app.prepare(Some(fonts), Some(boot));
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
    app.leave();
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

/// Directory of rutty-view, which is installed next to rutty.
fn viewer() -> Option<String> {
    let dir = std::env::current_exe().ok()?.parent()?.to_owned();
    dir.join("rutty-view").is_file().then(|| dir.into_os_string().into_string().ok())?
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_urls() {
        let t: Vec<char> = "see (https://a.b/c_(d)), or │http://x.y. ok".chars().collect();
        assert_eq!(find_url(&t, 10).as_deref(), Some("https://a.b/c_(d)"));
        assert_eq!(find_url(&t, 30).as_deref(), Some("http://x.y"));
        assert_eq!(find_url(&t, 1), None);
        assert_eq!(find_url(&t, 4), None);
    }
}
