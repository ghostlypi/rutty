//! Configuration: Alacritty's keys (the subset below) as JSON or TOML. Falls back to
//! Alacritty's own config file so an existing setup carries over unchanged.
use crate::flow::{Mode, Rate};
use crate::gpu::Choice;
use crate::settings::{self, get};
use std::path::PathBuf;
use toml::{Table, Value};

/// What a shortcut does. Named as in Alacritty where it has the same.
#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    /// Send these characters.
    Chars(String),
    /// Leave the key to the program in the terminal.
    ReceiveChar,
    /// Swallow the key.
    None,
    Copy,
    Paste,
    PasteSelection,
    IncreaseFontSize,
    DecreaseFontSize,
    ResetFontSize,
    ScrollPageUp,
    ScrollPageDown,
    ScrollToTop,
    ScrollToBottom,
    NextOutputMode,
    OutputLive,
    OutputJump,
    OutputLog,
}

const ACTIONS: [(&str, Action); 16] = [
    ("ReceiveChar", Action::ReceiveChar),
    ("None", Action::None),
    ("Copy", Action::Copy),
    ("Paste", Action::Paste),
    ("PasteSelection", Action::PasteSelection),
    ("IncreaseFontSize", Action::IncreaseFontSize),
    ("DecreaseFontSize", Action::DecreaseFontSize),
    ("ResetFontSize", Action::ResetFontSize),
    ("ScrollPageUp", Action::ScrollPageUp),
    ("ScrollPageDown", Action::ScrollPageDown),
    ("ScrollToTop", Action::ScrollToTop),
    ("ScrollToBottom", Action::ScrollToBottom),
    ("NextOutputMode", Action::NextOutputMode),
    ("OutputLive", Action::OutputLive),
    ("OutputJump", Action::OutputJump),
    ("OutputLog", Action::OutputLog),
];

/// Kept clear of Zellij's keys, for those who run it; a test holds this list against them.
const DEFAULTS: [(&str, &str, Action); 14] = [
    ("c", "Control|Shift", Action::Copy),
    ("v", "Control|Shift", Action::Paste),
    ("m", "Control|Shift", Action::NextOutputMode),
    ("Copy", "", Action::Copy),
    ("Paste", "", Action::Paste),
    ("Insert", "Shift", Action::PasteSelection),
    ("=", "Control", Action::IncreaseFontSize),
    ("+", "Control", Action::IncreaseFontSize),
    ("-", "Control", Action::DecreaseFontSize),
    ("0", "Control", Action::ResetFontSize),
    ("PageUp", "Shift", Action::ScrollPageUp),
    ("PageDown", "Shift", Action::ScrollPageDown),
    ("Home", "Shift", Action::ScrollToTop),
    ("End", "Shift", Action::ScrollToBottom),
];

/// Besides those, what everything on a Mac has.
const MAC: [(&str, &str, Action); 6] = [
    ("c", "Command", Action::Copy),
    ("v", "Command", Action::Paste),
    ("=", "Command", Action::IncreaseFontSize),
    ("+", "Command", Action::IncreaseFontSize),
    ("-", "Command", Action::DecreaseFontSize),
    ("0", "Command", Action::ResetFontSize),
];

/// Ctrl+click is the right button's stand-in on a Mac.
const OPEN_LINK: &str = if cfg!(target_os = "macos") { "Command" } else { "Control" };

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub sup: bool,
}

impl Mods {
    fn parse(s: &str) -> Option<Mods> {
        let mut m = Mods::default();
        for name in s.split('|').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()) {
            match name.as_str() {
                "control" | "ctrl" => m.ctrl = true,
                "shift" => m.shift = true,
                "alt" | "option" => m.alt = true,
                "super" | "command" => m.sup = true,
                _ => return None,
            }
        }
        Some(m)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Binding {
    pub key: String,
    pub mods: Mods,
    pub action: Action,
}

impl Binding {
    fn new(key: &str, mods: Mods, action: Action) -> Binding {
        let key = if key.eq_ignore_ascii_case("Return") { "Enter" } else { key };
        Binding { key: key.into(), mods, action }
    }

    /// `base` is the key without modifiers, `typed` what it produces with them. Symbols match
    /// either way, since layouts differ in which ones need Shift.
    fn matches(&self, base: &str, typed: &str, mods: Mods) -> bool {
        let symbol = self.key.chars().count() == 1 && !self.key.chars().all(char::is_alphanumeric);
        self.key.eq_ignore_ascii_case(base) && self.mods == mods
            || symbol && self.key == typed && Mods { shift: false, ..self.mods } == Mods { shift: false, ..mods }
    }
}

#[derive(Clone)]
pub struct Config {
    /// Named with --config.
    pub file: Option<String>,
    pub gpu: Choice,
    pub output: Mode,
    pub fps: Rate,
    pub family: String,
    pub size: f32,
    pub shell: Option<(String, Vec<String>)>,
    pub history: usize,
    /// Commands whose output is kept whole beyond that, and the memory it may take, in MB.
    pub commands: usize,
    pub memory: usize,
    pub graphemes: bool,
    /// Programs may read the clipboard.
    pub clipboard_read: bool,
    pub ligatures: bool,
    pub columns: usize,
    pub lines: usize,
    pub padding: u32,
    /// 0-255 indexed, then foreground, background, cursor, 8 faint, bright and faint foreground.
    pub palette: [u32; 269],
    /// The user's first, so that they win over the defaults.
    pub bindings: Vec<Binding>,
    /// Held while clicking to open a link; None if switched off.
    pub open_link: Option<Mods>,
    /// Which Option keys are Alt, rather than for typing characters such as @ or €.
    #[cfg(target_os = "macos")]
    pub option_as_alt: winit::platform::macos::OptionAsAlt,
}

fn color(v: &Value) -> Option<u32> {
    let s = v.as_str()?;
    let s = s.strip_prefix('#').or_else(|| s.strip_prefix("0x"))?;
    (s.len() == 6).then(|| u32::from_str_radix(s, 16).ok())?
}

pub fn dim(c: u32) -> u32 {
    let f = |s: u32| ((c >> s & 255) * 2 / 3) << s;
    f(16) | f(8) | f(0)
}

const NAMES: [&str; 8] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];

impl Config {
    /// The settings file in use, as JSON.
    pub fn as_json(path: Option<PathBuf>) -> String {
        serde_json::to_string_pretty(&settings::read(path)).unwrap_or_default()
    }

    pub fn load(path: Option<PathBuf>) -> Config {
        Config::from_table(&settings::read(path))
    }

    pub fn from_table(t: &Table) -> Config {
        let int = |p: &str, d: i64| get(t, p).and_then(Value::as_integer).unwrap_or(d).max(0);
        let col = |p: String, d: u32| get(t, &p).and_then(color).unwrap_or(d);

        let mut pal = [0u32; 269];
        let normal = [0x181818, 0xac4242, 0x90a959, 0xf4bf75, 0x6a9fb5, 0xaa759f, 0x75b5aa, 0xd8d8d8];
        let bright = [0x6b6b6b, 0xc55555, 0xaac474, 0xfeca88, 0x82b8c8, 0xc28cb8, 0x93d3c3, 0xf8f8f8];
        for i in 0..8 {
            pal[i] = col(format!("colors.normal.{}", NAMES[i]), normal[i]);
            pal[i + 8] = col(format!("colors.bright.{}", NAMES[i]), bright[i]);
            pal[259 + i] = col(format!("colors.dim.{}", NAMES[i]), dim(pal[i]));
        }
        let level = |v: usize| if v == 0 { 0 } else { (v * 40 + 55) as u32 };
        for i in 0..216 {
            pal[16 + i] = level(i / 36) << 16 | level(i / 6 % 6) << 8 | level(i % 6);
        }
        for i in 0..24 {
            pal[232 + i] = (i as u32 * 10 + 8) * 0x010101;
        }
        pal[256] = col("colors.primary.foreground".into(), 0xd8d8d8);
        pal[257] = col("colors.primary.background".into(), 0x181818);
        pal[258] = col("colors.cursor.cursor".into(), pal[256]);
        pal[267] = col("colors.primary.bright_foreground".into(), pal[256]);
        pal[268] = col("colors.primary.dim_foreground".into(), dim(pal[256]));

        // Alacritty's name for it counts too, so that a "no" there stays one.
        let osc52 = get(t, "terminal.osc52").and_then(Value::as_str);
        let clipboard_read = get(t, "terminal.clipboard_read").and_then(Value::as_bool);
        let clipboard_read = clipboard_read.unwrap_or(!osc52.is_some_and(|s| ["disabled", "onlycopy"].contains(&&*s.to_lowercase())));
        let shell = match get(t, "terminal.shell") {
            Some(Value::String(s)) => Some((s.clone(), vec![])),
            Some(Value::Table(s)) => s.get("program").and_then(Value::as_str).map(|p| {
                let args = s.get("args").and_then(Value::as_array);
                let args = args.into_iter().flatten().filter_map(|a| Some(a.as_str()?.to_owned()));
                (p.to_owned(), args.collect())
            }),
            _ => None,
        };
        let mut bindings = vec![];
        for b in get(t, "keyboard.bindings").and_then(Value::as_array).into_iter().flatten() {
            let s = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
            let (key, mods, chars, action) = (s("key"), s("mods"), s("chars"), s("action"));
            let known = ACTIONS.iter().find(|a| a.0.eq_ignore_ascii_case(&action)).map(|a| a.1.clone());
            let action = if chars.is_empty() { known } else { Some(Action::Chars(chars)) };
            match (Mods::parse(&mods), action) {
                (Some(m), Some(a)) if !key.is_empty() => bindings.push(Binding::new(&key, m, a)),
                _ => eprintln!("rutty: ignoring a key binding it does not support: {b}"),
            }
        }
        let mac = if cfg!(target_os = "macos") { &MAC[..] } else { &[] };
        bindings.extend(DEFAULTS.iter().chain(mac).map(|(k, m, a)| Binding::new(k, Mods::parse(m).unwrap_or_default(), a.clone())));
        let open_link = match get(t, "mouse.open_link").map(|v| v.as_str().unwrap_or("?")) {
            None => Mods::parse(OPEN_LINK),
            Some("None") => None,
            Some(s) => Mods::parse(s).or_else(|| {
                eprintln!("rutty: mouse.open_link must be modifiers such as \"Control|Shift\", or \"None\"");
                Mods::parse(OPEN_LINK)
            }),
        };
        let size = get(t, "font.size");
        let size = size.and_then(|v| v.as_float().or(v.as_integer().map(|i| i as f64)));
        let gpu = get(t, "gpu").map(|v| v.as_str().and_then(Choice::parse));
        if gpu == Some(None) {
            eprintln!("rutty: gpu must be \"auto\", \"integrated\" or \"discrete\"");
        }
        let output = get(t, "output.mode").map(|v| v.as_str().and_then(Mode::parse));
        if output == Some(None) {
            eprintln!("rutty: output.mode must be \"live\", \"jump\" or \"log\"");
        }
        let fps = get(t, "output.fps").map(|v| match v {
            Value::String(s) => Rate::parse(s),
            v => Rate::parse(&v.to_string()),
        });
        if fps == Some(None) {
            eprintln!("rutty: output.fps must be a number, \"vsync\", \"2x\" (any multiple) or \"uncapped\"");
        }
        Config {
            file: None,
            output: output.flatten().unwrap_or(Mode::Live),
            fps: fps.flatten().unwrap_or(Rate::Refresh(1.0)),
            gpu: gpu.flatten().unwrap_or(Choice::Auto),
            family: get(t, "font.normal.family").and_then(Value::as_str).unwrap_or("monospace").into(),
            size: size.unwrap_or(if cfg!(target_os = "macos") { 12.0 } else { 11.25 }).clamp(4.0, 100.0) as f32,
            shell,
            history: int("scrolling.history", 10_000).min(100_000) as usize,
            commands: int("scrolling.commands", 5).min(1000) as usize,
            memory: int("scrolling.memory", 256).clamp(1, 64 << 10) as usize,
            clipboard_read,
            ligatures: get(t, "font.ligatures").and_then(Value::as_bool).unwrap_or(true),
            graphemes: get(t, "terminal.grapheme_clusters").and_then(Value::as_bool).unwrap_or(true),
            columns: int("window.dimensions.columns", 0).min(1000) as usize,
            lines: int("window.dimensions.lines", 0).min(1000) as usize,
            padding: int("window.padding.x", 0).min(200) as u32,
            palette: pal,
            bindings,
            open_link,
            #[cfg(target_os = "macos")]
            option_as_alt: {
                use winit::platform::macos::OptionAsAlt::*;
                match get(t, "window.option_as_alt").and_then(Value::as_str).unwrap_or("None").to_lowercase().as_str() {
                    "both" => Both,
                    "onlyleft" => OnlyLeft,
                    "onlyright" => OnlyRight,
                    "none" => None,
                    _ => {
                        eprintln!("rutty: window.option_as_alt must be \"Both\", \"OnlyLeft\", \"OnlyRight\" or \"None\"");
                        None
                    }
                }
            },
        }
    }

    /// What the user or the defaults bound this key to.
    pub fn action(&self, base: &str, typed: &str, mods: Mods) -> Option<Action> {
        let b = self.bindings.iter().find(|b| b.matches(base, typed, mods))?;
        Some(b.action.clone()).filter(|a| *a != Action::ReceiveChar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::parse;
    use std::path::Path;

    #[test]
    fn json_with_comments_equals_toml() {
        let json = r##"{
            // a comment, with "quotes" and a , comma
            "gpu": "discrete",
            "output": { "mode": "log", "fps": 240 },
            "terminal": { "shell": { "program": "/bin/bash", "args": ["-c", "echo // not /* a comment */ ,]"], } },
            "font": { "size": 12.5, /* block
              comment */ "normal": { "family": "A \"B\" // C" } },
            "keyboard": { "bindings": [ { "key": "Return", "mods": "Shift", "chars": "\u001b\r" }, ] },
        }"##;
        let t = parse(Path::new("rutty.json"), json).unwrap();
        let c = Config::from_table(&t);
        assert_eq!(c.shell, Some(("/bin/bash".into(), vec!["-c".into(), "echo // not /* a comment */ ,]".into()])));
        assert_eq!((c.output, c.fps), (Mode::Log, Rate::Fps(240.0)));
        assert_eq!((c.gpu, c.size, c.family.as_str()), (Choice::Discrete, 12.5, "A \"B\" // C"));
        assert_eq!((c.bindings[0].key.as_str(), &c.bindings[0].action), ("Enter", &Action::Chars("\x1b\r".into())));
        // Through JSON and back changes nothing, and errors point at the right line.
        let again = serde_json::to_string_pretty(&t).unwrap();
        assert_eq!(parse(Path::new("x.json"), &again).unwrap(), t);
        assert!(parse(Path::new("x.json"), "{\n// hi\n\"a\": oops\n}").unwrap_err().contains("line 3"));
        assert_eq!(parse(Path::new("x.json"), "{} /* open"), Ok(Table::new()));
    }

    #[test]
    fn parses_alacritty_subset() {
        let t: Table = r##"
            gpu = "discrete"
            [scrolling]
            history = 5000
            commands = 7
            [terminal.shell]
            program = "/bin/bash"
            args = ["-c", "zellij"]
            [font]
            size = 12
            [colors.primary]
            background = '0x1E1E1E'
            [colors.normal]
            red = "#C01C28"
            [[keyboard.bindings]]
            key = "Return"
            mods = "Shift"
            chars = "\u001B\r"
        "##
        .parse()
        .unwrap();
        let c = Config::from_table(&t);
        assert_eq!(c.shell, Some(("/bin/bash".into(), vec!["-c".into(), "zellij".into()])));
        assert_eq!((c.size, c.palette[257], c.palette[1]), (12.0, 0x1e1e1e, 0xc01c28));
        assert_eq!((c.palette[16], c.palette[231], c.palette[255]), (0, 0xffffff, 0xeeeeee));
        assert_eq!(c.gpu, Choice::Discrete);
        assert_eq!((c.history, c.commands, c.memory), (5000, 7, 256));
        let b = &c.bindings[0];
        assert_eq!((b.key.as_str(), b.mods.shift, b.mods.ctrl), ("Enter", true, false));
        assert_eq!(b.action, Action::Chars("\x1b\r".into()));
    }

    #[test]
    fn rebinding() {
        let json = r#"{ "mouse": { "open_link": "Alt|Shift" }, "keyboard": { "bindings": [
            { "key": "L", "mods": "Alt|Shift", "action": "NextOutputMode" },
            { "key": "M", "mods": "Control|Shift", "action": "ReceiveChar" },
            { "key": "Insert", "mods": "Shift", "action": "None" },
            { "key": "C", "mods": "Control|Shift", "action": "Paste" },
            { "key": "X", "mods": "Hyper", "action": "Copy" },
            { "key": "X", "action": "LaunchRocket" }
        ] } }"#;
        let c = Config::from_table(&parse(Path::new("a.json"), json).unwrap());
        let m = |s| Mods::parse(s).unwrap();
        assert_eq!(c.action("l", "L", m("Alt|Shift")), Some(Action::NextOutputMode));
        assert_eq!(c.action("m", "M", m("Control|Shift")), None);
        assert_eq!(c.action("Insert", "", m("Shift")), Some(Action::None));
        assert_eq!(c.action("c", "C", m("Control|Shift")), Some(Action::Paste));
        assert_eq!(c.action("x", "x", m("")), None);
        // Untouched defaults stay, on layouts where + needs Shift or does not.
        assert_eq!(c.action("=", "+", m("Control|Shift")), Some(Action::IncreaseFontSize));
        assert_eq!(c.action("+", "+", m("Control")), Some(Action::IncreaseFontSize));
        assert_eq!(c.action("0", "0", m("Control")), Some(Action::ResetFontSize));
        assert_eq!(c.open_link, Some(m("Alt|Shift")));
    }

    #[test]
    fn defaults_stay_clear_of_zellij() {
        // Every key with a modifier, and every paging key, in Zellij 0.46.2's `default` and
        // `unlock-first` presets, with Ctrl as primary and Alt as secondary modifier.
        let ctrl = "b c f g h n o p q s t";
        let alt = "+ - = [ ] c down f h i j k l left n o p right up y";
        let mut zellij: Vec<(&str, Mods)> = vec![];
        let m = |s| Mods::parse(s).unwrap();
        zellij.extend(ctrl.split(' ').map(|k| (k, m("Control"))));
        zellij.extend(alt.split(' ').map(|k| (k, m("Alt"))));
        zellij.extend(["f", "s", "z", "Space"].map(|k| (k, m("Shift"))));
        zellij.extend([("p", m("Alt|Shift")), ("PageUp", m("")), ("PageDown", m(""))]);
        let c = Config::from_table(&Table::new());
        for (key, mods) in zellij {
            assert_eq!(c.action(key, key, mods), None, "{key} {mods:?}");
        }
    }

    #[test]
    fn who_may_read_the_clipboard() {
        let read = |s: &str| Config::from_table(&s.parse().unwrap()).clipboard_read;
        assert!(read(""));
        assert!(!read("[terminal]\nclipboard_read = false"));
        assert!(!read("[terminal]\nosc52 = \"OnlyCopy\""));
        assert!(read("[terminal]\nosc52 = \"CopyPaste\""));
        assert!(read("[terminal]\nosc52 = \"Disabled\"\nclipboard_read = true"));
    }
}
