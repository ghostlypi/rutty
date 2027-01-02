//! Configuration: Alacritty's keys (the subset below) as JSON or TOML. Falls back to
//! Alacritty's own config file so an existing setup carries over unchanged.
use crate::ui::{Colors, Shape};
use crate::layout::Side;
use crate::tire::Corner;
use crate::flow::{Mode, Rate};
use crate::gpu::Choice;
use crate::settings::{self, get};
use std::path::PathBuf;
use toml::{Table, Value};

/// The keys for panes and tabs come in groups, as in Zellij: one key starts a group, and then each key
/// does something until Escape.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Keys {
    /// All go to the program, except those with no group.
    Normal,
    /// Really all go there, but the one that ends this.
    Locked,
    Pane,
    Tab,
    Resize,
    Move,
    Scroll,
    Session,
}

pub const GROUPS: [(&str, Keys); 8] = [("Normal", Keys::Normal), ("Locked", Keys::Locked), ("Pane", Keys::Pane), ("Tab", Keys::Tab), ("Resize", Keys::Resize), ("Move", Keys::Move), ("Scroll", Keys::Scroll), ("Session", Keys::Session)];

impl Keys {
    pub fn name(self) -> &'static str {
        GROUPS.iter().find(|g| g.1 == self).map_or("", |g| g.0)
    }
}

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
    OutputAuto,
    OutputLive,
    OutputJump,
    OutputLog,
    PreviousError,
    NextError,
    PreviousCommand,
    NextCommand,
    ScrollLineUp,
    ScrollLineDown,
    ScrollHalfPageUp,
    ScrollHalfPageDown,
    /// Start a group of keys, or go back to normal.
    Group(Keys),
    /// Next to the active one, where there is more room or on that side.
    NewPane(Option<Side>),
    NewFloatingPane,
    ClosePane,
    Focus(Side),
    /// At the edge, the tab on that side.
    FocusOrTab(Side),
    FocusNext,
    Zoom,
    /// Out of the others into the air, or back.
    Float,
    ShowFloating,
    Pin,
    MovePane(Side),
    Grow(Side),
    Shrink(Side),
    NewTab,
    CloseTab,
    NextTab,
    PreviousTab,
    LastTab,
    GoToTab(usize),
    RenameTab,
    MoveTabLeft,
    MoveTabRight,
    PaneToNewTab,
    PaneToNewWindow,
    NewWindow,
    CloseWindow,
}

const ACTIONS: [(&str, Action); 84] = [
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
    ("OutputAuto", Action::OutputAuto),
    ("OutputLive", Action::OutputLive),
    ("OutputJump", Action::OutputJump),
    ("OutputLog", Action::OutputLog),
    ("PreviousError", Action::PreviousError),
    ("NextError", Action::NextError),
    ("PreviousCommand", Action::PreviousCommand),
    ("NextCommand", Action::NextCommand),
    ("ScrollLineUp", Action::ScrollLineUp),
    ("ScrollLineDown", Action::ScrollLineDown),
    ("ScrollHalfPageUp", Action::ScrollHalfPageUp),
    ("ScrollHalfPageDown", Action::ScrollHalfPageDown),
    ("NormalKeys", Action::Group(Keys::Normal)),
    ("LockKeys", Action::Group(Keys::Locked)),
    ("PaneKeys", Action::Group(Keys::Pane)),
    ("TabKeys", Action::Group(Keys::Tab)),
    ("ResizeKeys", Action::Group(Keys::Resize)),
    ("MoveKeys", Action::Group(Keys::Move)),
    ("ScrollKeys", Action::Group(Keys::Scroll)),
    ("SessionKeys", Action::Group(Keys::Session)),
    ("NewPane", Action::NewPane(Option::None)),
    ("NewPaneLeft", Action::NewPane(Some(Side::Left))),
    ("NewPaneRight", Action::NewPane(Some(Side::Right))),
    ("NewPaneUp", Action::NewPane(Some(Side::Up))),
    ("NewPaneDown", Action::NewPane(Some(Side::Down))),
    ("NewFloatingPane", Action::NewFloatingPane),
    ("ClosePane", Action::ClosePane),
    ("FocusLeft", Action::Focus(Side::Left)),
    ("FocusRight", Action::Focus(Side::Right)),
    ("FocusUp", Action::Focus(Side::Up)),
    ("FocusDown", Action::Focus(Side::Down)),
    ("FocusLeftOrTab", Action::FocusOrTab(Side::Left)),
    ("FocusRightOrTab", Action::FocusOrTab(Side::Right)),
    ("FocusNext", Action::FocusNext),
    ("ZoomPane", Action::Zoom),
    ("FloatPane", Action::Float),
    ("ShowFloatingPanes", Action::ShowFloating),
    ("PinPane", Action::Pin),
    ("MovePaneLeft", Action::MovePane(Side::Left)),
    ("MovePaneRight", Action::MovePane(Side::Right)),
    ("MovePaneUp", Action::MovePane(Side::Up)),
    ("MovePaneDown", Action::MovePane(Side::Down)),
    ("GrowLeft", Action::Grow(Side::Left)),
    ("GrowRight", Action::Grow(Side::Right)),
    ("GrowUp", Action::Grow(Side::Up)),
    ("GrowDown", Action::Grow(Side::Down)),
    ("ShrinkLeft", Action::Shrink(Side::Left)),
    ("ShrinkRight", Action::Shrink(Side::Right)),
    ("ShrinkUp", Action::Shrink(Side::Up)),
    ("ShrinkDown", Action::Shrink(Side::Down)),
    ("NewTab", Action::NewTab),
    ("CloseTab", Action::CloseTab),
    ("NextTab", Action::NextTab),
    ("PreviousTab", Action::PreviousTab),
    ("LastTab", Action::LastTab),
    ("Tab1", Action::GoToTab(0)),
    ("Tab2", Action::GoToTab(1)),
    ("Tab3", Action::GoToTab(2)),
    ("Tab4", Action::GoToTab(3)),
    ("Tab5", Action::GoToTab(4)),
    ("Tab6", Action::GoToTab(5)),
    ("Tab7", Action::GoToTab(6)),
    ("Tab8", Action::GoToTab(7)),
    ("Tab9", Action::GoToTab(8)),
    ("RenameTab", Action::RenameTab),
    ("MoveTabLeft", Action::MoveTabLeft),
    ("MoveTabRight", Action::MoveTabRight),
    ("PaneToNewTab", Action::PaneToNewTab),
    ("PaneToNewWindow", Action::PaneToNewWindow),
    ("NewWindow", Action::NewWindow),
    ("CloseWindow", Action::CloseWindow),
];

/// The keys for panes and tabs, by group: keys that do the same, and what. They are Zellij's. Those of
/// `Keys::Normal` work in every group but `Locked`.
#[rustfmt::skip]
const ZELLIJ: &[(Keys, &[(&str, &str)], Action)] = {
    use {Action::*, Keys::*, Side::*};
    &[
        (Locked, &[("g", "Control")], Group(Normal)),
        (Normal, &[("g", "Control")], Group(Locked)),
        (Normal, &[("p", "Control")], Group(Keys::Pane)),
        (Normal, &[("t", "Control")], Group(Tab)),
        (Normal, &[("n", "Control")], Group(Resize)),
        (Normal, &[("h", "Control")], Group(Move)),
        (Normal, &[("s", "Control")], Group(Scroll)),
        (Normal, &[("o", "Control")], Group(Session)),
        (Normal, &[("q", "Control")], CloseWindow),
        (Normal, &[("n", "Alt")], NewPane(Option::None)),
        (Normal, &[("f", "Alt")], ShowFloating),
        (Normal, &[("h", "Alt"), ("ArrowLeft", "Alt")], FocusOrTab(Left)),
        (Normal, &[("l", "Alt"), ("ArrowRight", "Alt")], FocusOrTab(Right)),
        (Normal, &[("k", "Alt"), ("ArrowUp", "Alt")], Focus(Up)),
        (Normal, &[("j", "Alt"), ("ArrowDown", "Alt")], Focus(Down)),
        (Normal, &[("=", "Alt"), ("+", "Alt")], Grow(Right)),
        (Normal, &[("-", "Alt")], Shrink(Right)),
        (Normal, &[("i", "Alt")], MoveTabLeft),
        (Normal, &[("o", "Alt")], MoveTabRight),

        (Keys::Pane, &[("n", "")], NewPane(Option::None)),
        (Keys::Pane, &[("r", "")], NewPane(Some(Right))),
        (Keys::Pane, &[("d", "")], NewPane(Some(Down))),
        (Keys::Pane, &[("x", "")], ClosePane),
        (Keys::Pane, &[("f", "")], Zoom),
        (Keys::Pane, &[("w", "")], ShowFloating),
        (Keys::Pane, &[("e", "")], Float),
        (Keys::Pane, &[("i", "")], Pin),
        (Keys::Pane, &[("p", "")], FocusNext),
        (Keys::Pane, &[("ArrowLeft", ""), ("h", "")], Focus(Left)),
        (Keys::Pane, &[("ArrowDown", ""), ("j", "")], Focus(Down)),
        (Keys::Pane, &[("ArrowUp", ""), ("k", "")], Focus(Up)),
        (Keys::Pane, &[("ArrowRight", ""), ("l", "")], Focus(Right)),

        (Tab, &[("n", "")], NewTab),
        (Tab, &[("r", "")], RenameTab),
        (Tab, &[("x", "")], CloseTab),
        (Tab, &[("b", "")], PaneToNewTab),
        (Tab, &[("ArrowLeft", ""), ("h", ""), ("ArrowUp", ""), ("k", "")], PreviousTab),
        (Tab, &[("ArrowRight", ""), ("l", ""), ("ArrowDown", ""), ("j", "")], NextTab),
        (Tab, &[("Tab", "")], LastTab),
        (Tab, &[("1", "")], GoToTab(0)),
        (Tab, &[("2", "")], GoToTab(1)),
        (Tab, &[("3", "")], GoToTab(2)),
        (Tab, &[("4", "")], GoToTab(3)),
        (Tab, &[("5", "")], GoToTab(4)),
        (Tab, &[("6", "")], GoToTab(5)),
        (Tab, &[("7", "")], GoToTab(6)),
        (Tab, &[("8", "")], GoToTab(7)),
        (Tab, &[("9", "")], GoToTab(8)),

        (Resize, &[("ArrowLeft", ""), ("h", "")], Grow(Left)),
        (Resize, &[("ArrowDown", ""), ("j", "")], Grow(Down)),
        (Resize, &[("ArrowUp", ""), ("k", "")], Grow(Up)),
        (Resize, &[("ArrowRight", ""), ("l", "")], Grow(Right)),
        (Resize, &[("h", "Shift")], Shrink(Left)),
        (Resize, &[("j", "Shift")], Shrink(Down)),
        (Resize, &[("k", "Shift")], Shrink(Up)),
        (Resize, &[("l", "Shift")], Shrink(Right)),
        (Resize, &[("=", ""), ("+", "")], Grow(Right)),
        (Resize, &[("-", "")], Shrink(Right)),

        (Move, &[("ArrowLeft", ""), ("h", "")], MovePane(Left)),
        (Move, &[("ArrowDown", ""), ("j", "")], MovePane(Down)),
        (Move, &[("ArrowUp", ""), ("k", "")], MovePane(Up)),
        (Move, &[("ArrowRight", ""), ("l", "")], MovePane(Right)),

        (Scroll, &[("ArrowDown", ""), ("j", "")], ScrollLineDown),
        (Scroll, &[("ArrowUp", ""), ("k", "")], ScrollLineUp),
        (Scroll, &[("PageDown", ""), ("f", "Control"), ("ArrowRight", ""), ("l", "")], ScrollPageDown),
        (Scroll, &[("PageUp", ""), ("b", "Control"), ("ArrowLeft", ""), ("h", "")], ScrollPageUp),
        (Scroll, &[("d", "")], ScrollHalfPageDown),
        (Scroll, &[("u", "")], ScrollHalfPageUp),
        (Scroll, &[("e", "")], PreviousError),
        (Scroll, &[("e", "Shift")], NextError),
        (Scroll, &[("c", "")], PreviousCommand),
        (Scroll, &[("c", "Shift")], NextCommand),
        (Scroll, &[("c", "Control")], ScrollToBottom),

        (Session, &[("d", "")], CloseWindow),
        (Session, &[("n", "")], NewWindow),
        (Session, &[("m", "")], PaneToNewWindow),
    ]
};

/// Kept clear of Zellij's keys, for those who run it; a test holds this list against them.
const DEFAULTS: [(&str, &str, Action); 18] = [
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
    ("ArrowUp", "Control|Shift", Action::PreviousError),
    ("ArrowDown", "Control|Shift", Action::NextError),
    ("PageUp", "Control|Shift", Action::PreviousCommand),
    ("PageDown", "Control|Shift", Action::NextCommand),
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
    /// None for those that always work.
    pub group: Option<Keys>,
}

impl Binding {
    fn new(key: &str, mods: Mods, action: Action) -> Binding {
        let key = if key.eq_ignore_ascii_case("Return") { "Enter" } else { key };
        Binding { key: key.into(), mods, action, group: None }
    }

    fn label(&self) -> String {
        let mods = [(self.mods.ctrl, "Ctrl+"), (self.mods.alt, "Alt+"), (self.mods.sup, "Super+"), (self.mods.shift, "Shift+")];
        let key = match self.key.as_str() {
            "ArrowLeft" => "←",
            "ArrowRight" => "→",
            "ArrowUp" => "↑",
            "ArrowDown" => "↓",
            k => k,
        };
        mods.iter().filter(|m| m.0).map(|m| m.1).chain([key]).collect()
    }

    /// `base` is the key without modifiers, `typed` what it produces with them. Symbols match
    /// either way, since layouts differ in which ones need Shift.
    fn matches(&self, base: &str, typed: &str, mods: Mods) -> bool {
        let symbol = self.key.chars().count() == 1 && !self.key.chars().all(char::is_alphanumeric);
        self.key.eq_ignore_ascii_case(base) && self.mods == mods
            || symbol && self.key == typed && Mods { shift: false, ..self.mods } == Mods { shift: false, ..mods }
    }
}

/// What to bring back once the programs are gone, because the computer was off.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Restore {
    Off,
    /// Windows, tabs and panes, with new shells in the same folders.
    Layout,
    /// And what was written in them, which is kept on disk for that.
    Text,
}

impl Restore {
    pub const NAMES: [(&str, Restore); 3] = [("off", Restore::Off), ("layout", Restore::Layout), ("text", Restore::Text)];
    pub fn parse(s: &str) -> Option<Restore> {
        Self::NAMES.iter().find(|n| n.0 == s).map(|n| n.1)
    }
    pub fn name(self) -> &'static str {
        Self::NAMES.iter().find(|n| n.1 == self).map_or("", |n| n.0)
    }
}

#[derive(Clone)]
pub struct Config {
    /// Named with --config.
    pub file: Option<String>,
    pub gpu: Choice,
    pub output: Mode,
    pub fps: Rate,
    /// Where the tire rolls while output is drawn less often.
    pub tire: Option<Corner>,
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
    /// The bar is there with a single tab too.
    pub tab_bar: bool,
    /// The last row always says what keys there are.
    pub hint_bar: bool,
    /// Only ever one pane: no bar, no keys for panes and tabs, and by default a fixed history. The fastest there is.
    pub single: bool,
    pub tab_shape: Shape,
    pub tab_buttons: bool,
    /// Of what we draw ourselves.
    pub ui: Colors,
    /// Text, background, and the background of the one that was jumped to. None leaves errors as they are.
    pub errors: Option<[u32; 3]>,
    /// Show how many there are, with arrows to click on.
    pub error_arrows: bool,
    /// 0-255 indexed, then foreground, background, cursor, 8 faint, bright and faint foreground.
    pub palette: [u32; 269],
    /// The user's first, so that they win over the defaults.
    pub bindings: Vec<Binding>,
    /// How many of them are the user's.
    own: usize,
    /// What comes back after the computer was off.
    pub restore: Restore,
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

/// `a` with so many percent of `b`.
pub fn mix(a: u32, b: u32, percent: u32) -> u32 {
    let f = |s: u32| ((a >> s & 255) * (100 - percent) + (b >> s & 255) * percent) / 100 << s;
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
            // Alacritty has a `mode` too, for other things.
            let group = s("keys");
            let known = GROUPS.iter().find(|g| g.0.eq_ignore_ascii_case(&group)).map(|g| g.1);
            match (Mods::parse(&mods), action.filter(|_| group.is_empty() || known.is_some())) {
                (Some(m), Some(a)) if !key.is_empty() => bindings.push(Binding { group: known, ..Binding::new(&key, m, a) }),
                _ => eprintln!("rutty: ignoring a key binding it does not support: {b}"),
            }
        }
        let own = bindings.len();
        let mac = if cfg!(target_os = "macos") { &MAC[..] } else { &[] };
        bindings.extend(DEFAULTS.iter().chain(mac).map(|(k, m, a)| Binding::new(k, Mods::parse(m).unwrap_or_default(), a.clone())));
        // All or none of them: some have a Zellij of their own, or want none.
        if get(t, "keyboard.pane_keys").and_then(Value::as_bool).unwrap_or(true) {
            let all = ZELLIJ.iter().flat_map(|(g, keys, a)| keys.iter().map(move |(k, m)| (*g, k, m, a)));
            bindings.extend(all.map(|(g, k, m, a)| Binding { group: Some(g), ..Binding::new(k, Mods::parse(m).unwrap_or_default(), a.clone()) }));
        }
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
            eprintln!("rutty: output.mode must be \"auto\", \"live\", \"jump\" or \"log\"");
        }
        let tire = get(t, "output.tire").map(|v| v.as_str().and_then(Corner::parse));
        if tire == Some(None) {
            eprintln!("rutty: output.tire must be \"top-right\", \"bottom-right\", \"top-left\", \"bottom-left\" or \"off\"");
        }
        let restore = get(t, "restore").map(|v| v.as_str().and_then(Restore::parse));
        if restore == Some(None) {
            eprintln!("rutty: restore must be \"layout\", \"text\" or \"off\"");
        }
        let fps = get(t, "output.fps").map(|v| match v {
            Value::String(s) => Rate::parse(s),
            v => Rate::parse(&v.to_string()),
        });
        if fps == Some(None) {
            eprintln!("rutty: output.fps must be a number, \"vsync\", \"2x\" (any multiple) or \"uncapped\"");
        }
        let single = get(t, "single_pane").and_then(Value::as_bool).unwrap_or(false);
        let shape = get(t, "tabs.shape").map(|v| v.as_str().and_then(Shape::parse));
        if shape == Some(None) {
            eprintln!("rutty: tabs.shape must be \"round\", \"chevron\" or \"square\"");
        }
        let tab_bar = get(t, "tabs.bar").map(|v| ["always", "auto"].iter().position(|n| v.as_str() == Some(n)));
        if tab_bar == Some(None) {
            eprintln!("rutty: tabs.bar must be \"always\" or \"auto\"");
        }
        let hint_bar = get(t, "tabs.hints").map(|v| ["always", "auto"].iter().position(|n| v.as_str() == Some(n)));
        if hint_bar == Some(None) {
            eprintln!("rutty: tabs.hints must be \"always\" or \"auto\"");
        }
        let ui = {
            let (fore, back) = (pal[256], pal[257]);
            let c = |name: &str, d: u32| col(format!("colors.ui.{name}"), d);
            let bar = (c("foreground", fore), c("background", mix(back, fore, 10)));
            let soft = mix(bar.1, bar.0, 65);
            let accent = c("accent", pal[10]);
            Colors {
                bar,
                soft,
                accent,
                tab: (c("tab_foreground", soft), c("tab_background", mix(bar.1, bar.0, 12))),
                active_tab: (c("active_tab_foreground", back), c("active_tab_background", accent)),
                bell: c("bell", pal[11]),
                line: c("line", mix(back, fore, 35)),
                active_line: c("active_line", accent),
            }
        };
        Config {
            file: None,
            tab_bar: tab_bar.flatten() != Some(1) && !single,
            hint_bar: hint_bar.flatten() != Some(1) && !single,
            single,
            tab_shape: shape.flatten().unwrap_or_default(),
            tab_buttons: get(t, "tabs.buttons").and_then(Value::as_bool).unwrap_or(true),
            ui,
            output: output.flatten().unwrap_or(Mode::Auto),
            tire: tire.flatten().unwrap_or(Some(Corner::TopRight)),
            fps: fps.flatten().unwrap_or(Rate::Refresh(1.0)),
            gpu: gpu.flatten().unwrap_or(Choice::Auto),
            family: get(t, "font.normal.family").and_then(Value::as_str).unwrap_or("monospace").into(),
            size: size.unwrap_or(if cfg!(target_os = "macos") { 12.0 } else { 11.25 }).clamp(4.0, 100.0) as f32,
            shell,
            history: int("scrolling.history", 10_000).min(100_000) as usize,
            commands: int("scrolling.commands", if single { 0 } else { 5 }).min(1000) as usize,
            memory: int("scrolling.memory", 256).clamp(1, 64 << 10) as usize,
            clipboard_read,
            ligatures: get(t, "font.ligatures").and_then(Value::as_bool).unwrap_or(true),
            graphemes: get(t, "terminal.grapheme_clusters").and_then(Value::as_bool).unwrap_or(true),
            columns: int("window.dimensions.columns", 0).min(1000) as usize,
            lines: int("window.dimensions.lines", 0).min(1000) as usize,
            padding: int("window.padding.x", 0).min(200) as u32,
            errors: get(t, "errors.highlight").and_then(Value::as_bool).unwrap_or(true).then(|| {
                let back = col("errors.background".into(), mix(pal[257], pal[1], 20));
                [col("errors.foreground".into(), pal[9]), back, mix(back, pal[1], 35)]
            }),
            error_arrows: get(t, "errors.arrows").and_then(Value::as_bool).unwrap_or(true),
            palette: pal,
            bindings,
            own,
            restore: restore.flatten().unwrap_or(Restore::Layout),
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
    pub fn action(&self, keys: Keys, base: &str, typed: &str, mods: Mods) -> Option<(Action, bool)> {
        let works = |b: &&Binding| b.group.is_none_or(|g| g == keys || g == Keys::Normal && keys != Keys::Locked);
        // A key that the current group has means that, also if it is one that always works.
        let mut found = self.bindings.iter().filter(works).filter(|b| b.matches(base, typed, mods));
        let b = found.clone().find(|b| b.group == Some(keys)).or_else(|| found.next())?;
        // The user's own always come first.
        let first = self.bindings.iter().filter(works).find(|b| b.matches(base, typed, mods))?;
        let b = if self.bindings[..self.own].iter().any(|o| std::ptr::eq(o, first)) { first } else { b };
        Some((b.action.clone(), b.group.is_some())).filter(|a| a.0 != Action::ReceiveChar)
    }

    /// Keys of a group and what they do, for showing them. Each action once.
    pub fn hints(&self, keys: Keys) -> Vec<(String, Action)> {
        let mut out: Vec<(String, Action)> = vec![];
        for b in self.bindings.iter().filter(|b| b.group == Some(keys)) {
            if !out.iter().any(|o| o.1 == b.action) && self.action(keys, &b.key, &b.key, b.mods).is_some_and(|a| a.0 == b.action) {
                out.push((b.label(), b.action.clone()));
            }
        }
        out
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
        assert_eq!(c.action(Keys::Normal, "l", "L", m("Alt|Shift")).map(|a| a.0), Some(Action::NextOutputMode));
        assert_eq!(c.action(Keys::Normal, "m", "M", m("Control|Shift")).map(|a| a.0), None);
        assert_eq!(c.action(Keys::Normal, "Insert", "", m("Shift")).map(|a| a.0), Some(Action::None));
        assert_eq!(c.action(Keys::Normal, "c", "C", m("Control|Shift")).map(|a| a.0), Some(Action::Paste));
        assert_eq!(c.action(Keys::Normal, "x", "x", m("")).map(|a| a.0), None);
        // Untouched defaults stay, on layouts where + needs Shift or does not.
        assert_eq!(c.action(Keys::Normal, "=", "+", m("Control|Shift")).map(|a| a.0), Some(Action::IncreaseFontSize));
        assert_eq!(c.action(Keys::Normal, "+", "+", m("Control")).map(|a| a.0), Some(Action::IncreaseFontSize));
        assert_eq!(c.action(Keys::Normal, "0", "0", m("Control")).map(|a| a.0), Some(Action::ResetFontSize));
        assert_eq!(c.open_link, Some(m("Alt|Shift")));
    }

    #[test]
    fn groups_of_keys() {
        let json = r#"{ "keyboard": { "bindings": [
            { "key": "n", "keys": "Pane", "action": "NewPaneDown" },
            { "key": "p", "mods": "Control", "action": "ReceiveChar" },
            { "key": "b", "mods": "Alt", "action": "PaneKeys" },
            { "key": "b", "keys": "Nonsense", "action": "PaneKeys" }
        ] } }"#;
        let c = Config::from_table(&parse(Path::new("a.json"), json).unwrap());
        let m = |s| Mods::parse(s).unwrap();
        let act = |k, key, mods| c.action(k, key, key, m(mods)).map(|a| a.0);
        assert_eq!(act(Keys::Pane, "n", ""), Some(Action::NewPane(Some(Side::Down))));
        assert_eq!(act(Keys::Normal, "n", ""), None);
        assert_eq!((act(Keys::Normal, "p", "Control"), act(Keys::Normal, "b", "Alt")), (None, Some(Action::Group(Keys::Pane))));
        assert_eq!((act(Keys::Locked, "t", "Control"), act(Keys::Locked, "g", "Control")), (None, Some(Action::Group(Keys::Normal))));
        assert_eq!(act(Keys::Locked, "c", "Control|Shift"), Some(Action::Copy));
        // In its own group a key means what it does there.
        assert_eq!(act(Keys::Scroll, "c", "Control"), Some(Action::ScrollToBottom));
        let hints = c.hints(Keys::Pane);
        assert_eq!(hints[0], ("n".into(), Action::NewPane(Some(Side::Down))));
        assert!(hints.contains(&("←".into(), Action::Focus(Side::Left))) && !hints.iter().any(|h| h.1 == Action::NewPane(None)));
        let none = Config::from_table(&"[keyboard]\npane_keys = false".parse().unwrap());
        assert_eq!(none.action(Keys::Normal, "t", "t", m("Control")), None);
        for (name, a) in &ACTIONS {
            assert_eq!(ACTIONS.iter().filter(|b| b.0 == *name || b.1 == *a).count(), 1, "{name}");
        }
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
            // Apart from those that are the same on purpose, and left to Zellij where it runs.
            assert!(c.action(Keys::Normal, key, key, mods).is_none_or(|a| a.1), "{key} {mods:?}");
        }
    }

    #[test]
    fn colors_of_errors() {
        let c = |s: &str| Config::from_table(&s.parse().unwrap()).errors;
        assert_eq!(mix(0x000000, 0xff6432, 50), 0x7f3219);
        assert_eq!(c("").map(|e| e[0]), Some(0xc55555));
        assert_eq!(c("[errors]\nforeground = \"#010203\"\nbackground = \"#040506\"").map(|e| (e[0], e[1])), Some((0x010203, 0x040506)));
        assert_eq!(c("[errors]\nhighlight = false"), None);
    }

    #[test]
    fn looks_of_the_bar() {
        let c = |s: &str| Config::from_table(&s.parse().unwrap());
        let d = c("[colors.primary]\nforeground = \"#ffffff\"\nbackground = \"#000000\"");
        assert!(d.tab_bar && d.tab_buttons && d.tab_shape == Shape::Round);
        assert!(!d.single && d.commands == 5 && d.hint_bar);
        assert!(!c("[tabs]\nhints = \"auto\"").hint_bar);
        assert_eq!((d.ui.bar, d.ui.active_line, d.ui.active_tab), ((0xffffff, 0x191919), d.palette[10], (0, d.palette[10])));
        let one = c("single_pane = true\n[tabs]\nbar = \"always\"");
        assert!(one.single && !one.tab_bar && !one.hint_bar && one.commands == 0);
        assert_eq!(c("single_pane = true\n[scrolling]\ncommands = 3").commands, 3);
        let c = c("[tabs]\nbar = \"auto\"\nshape = \"chevron\"\nbuttons = false\n[colors.ui]\naccent = \"#ff7f50\"\nactive_line = \"#20c997\"\ntab_background = \"#f5e6d3\"");
        assert!(!c.tab_bar && !c.tab_buttons && c.tab_shape == Shape::Chevron);
        assert_eq!((c.ui.active_tab.1, c.ui.active_line, c.ui.tab.1), (0xff7f50, 0x20c997, 0xf5e6d3));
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
