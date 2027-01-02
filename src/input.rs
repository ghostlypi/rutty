//! What somebody does in a window with the keyboard and the mouse.
use crate::config::{Action, Keys, Mods};
use crate::flow::Mode;
use crate::graphics;
use crate::keys;
use crate::layout::{Border, Id, Rect, Side};
use crate::session::front;
use crate::ui::{Button, Hit, Item, Menu};
use crate::window::{App, folder};
use crate::{find_url, open_url};
#[cfg(target_os = "macos")]
use crate::mac;
use rutty_term::{Input, Kind, Modes as TermMode, Point, Scroll, Selection, Size};
use std::borrow::Cow;
use std::time::{Duration, Instant};
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::CursorIcon;

/// How much one key press moves or resizes, in columns and in rows.
const STEP: (isize, isize) = (5, 2);
/// How long a group of keys, as after Ctrl+T, waits for the next one.
const GROUP: Duration = Duration::from_secs(5);
const DOUBLE: Duration = Duration::from_millis(400);

#[derive(Default)]
pub struct Mouse {
    pos: PhysicalPosition<f64>,
    /// In the window.
    cell: (usize, usize),
    left_half: bool,
    pub held: Option<u8>,
    pub selecting: bool,
    clicks: usize,
    last_click: Option<(Instant, (usize, usize))>,
    scroll: f64,
    icon: Option<CursorIcon>,
}

/// What the mouse holds while its button is down.
pub enum Grab {
    /// Something in a pane.
    Pane(Id),
    Border(Border),
    /// A floating pane, and where the mouse was last.
    Move(Id, (usize, usize)),
    /// Its right edge, its lower one, or both.
    Stretch(Id, (bool, bool), (usize, usize)),
    Tab(usize),
}

impl Grab {
    pub fn is_about(&self, pane: Id) -> bool {
        match self {
            Grab::Pane(id) | Grab::Move(id, _) | Grab::Stretch(id, ..) => *id == pane,
            Grab::Border(_) | Grab::Tab(_) => true,
        }
    }
}

impl App {
    // The keyboard.

    /// Text that was typed, for whoever wants it.
    pub fn typed(&mut self, text: String) {
        match &mut self.renaming {
            Some(name) => {
                name.extend(text.chars().filter(|c| !c.is_control()));
                self.redraw();
            }
            None => self.input(text.into_bytes()),
        }
    }

    pub fn input(&mut self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        let Some(p) = self.active() else { return };
        if !bytes.is_empty() {
            p.shell_started = None; // whatever ends it now was asked for
        }
        p.input(bytes);
        let id = p.id;
        self.refresh(id);
        self.restart_blink();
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
        if self.renaming.is_some() {
            return self.typed(text);
        }
        let bytes = if self.active().is_some_and(|p| p.modes().contains(TermMode::BRACKETED_PASTE)) {
            // Escapes in the text could end the bracket early and run commands.
            format!("\x1b[200~{}\x1b[201~", text.replace(['\x1b', '\x03'], ""))
        } else {
            text.replace("\r\n", "\r").replace('\n', "\r")
        };
        self.input(bytes.into_bytes());
    }

    fn copy(&mut self, primary: bool) {
        let text = self.active().and_then(|p| p.session.term.lock().selected_text());
        if let (Some(w), Some(text)) = (&self.win, text.filter(|t| !t.is_empty())) {
            w.store(primary, text);
        }
    }

    pub fn key(&mut self, ev: KeyEvent) {
        let base = ev.key_without_modifiers();
        let pressed = ev.state == ElementState::Pressed;
        if pressed && self.menu.is_some() && !matches!(base, Key::Named(NamedKey::Shift | NamedKey::Control | NamedKey::Alt | NamedKey::Super)) {
            return self.menu_key(&base);
        }
        if self.renaming.is_some() {
            return if pressed { self.rename_key(&ev, &base) };
        }
        let (ctrl, shift, alt) = (self.mods.control_key(), self.mods.shift_key(), self.mods.alt_key());
        let mode = self.active().map_or(TermMode::empty(), |p| p.modes());
        let grouped = !matches!(self.keys, Keys::Normal | Keys::Locked);
        if pressed {
            let name = match &base {
                Key::Named(n) => format!("{n:?}"),
                Key::Character(c) => c.to_lowercase(),
                _ => String::new(),
            };
            let typed = if let Key::Character(c) = &ev.logical_key { c.as_str() } else { "" };
            let mods = Mods { ctrl, shift, alt, sup: self.mods.super_key() };
            let action = self.cfg.action(self.keys, &name, typed, mods);
            #[cfg(target_os = "macos")]
            if action.is_none() && mods == (Mods { sup: true, ..Mods::default() }) {
                match name.as_str() {
                    "n" => return mac::new_window(),
                    "w" => return self.quit(),
                    _ => {}
                }
            }
            // A Zellij in here has the same keys, and is what somebody means who started it.
            let theirs = |a: &(Action, bool)| a.1 && !grouped && self.panes.get(&self.layout.tab().active).is_some_and(|p| front(&p.session.file).0.as_deref() == Some("zellij"));
            let known = action.is_some();
            let single = self.single();
            if let Some((a, _)) = action.filter(|a| !theirs(a) && !(a.1 && single)) && self.act(a) {
                self.stay();
                return;
            }
            if grouped {
                use NamedKey::*;
                match base {
                    Key::Named(Escape | Enter) => return self.leave_keys(),
                    // On the way to another key.
                    Key::Named(Shift | Control | Alt | AltGraph | Super | Meta | Hyper | CapsLock | NumLock | ScrollLock | Fn) | Key::Dead(_) | Key::Unidentified(_) => return,
                    _ if known => return self.stay(),
                    // Somebody just types, and must never do that into nothing.
                    _ => self.leave_keys(),
                }
            }
        } else if grouped {
            return;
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
            match self.active() {
                Some(p) if !pressed => p.write(bytes),
                _ => self.input(bytes),
            }
        }
    }

    fn switch_keys(&mut self, to: Keys) {
        // The same key again ends it.
        let to = if to == self.keys { Keys::Normal } else { to };
        if to == Keys::Locked && !self.has_foot() {
            let key = self.cfg.hints(Keys::Locked).first().map_or(String::new(), |h| format!(", {} unlocks them", h.0));
            self.notify(format!("All keys go to the program{key}"));
        }
        self.keys = to;
        self.stay();
        self.redraw();
    }

    /// A group of keys ends by itself a while after the last one.
    fn stay(&mut self) {
        self.keys_at = (!matches!(self.keys, Keys::Normal | Keys::Locked)).then(|| Instant::now() + GROUP);
    }

    pub fn leave_keys(&mut self) {
        if !matches!(self.keys, Keys::Normal | Keys::Locked) {
            self.switch_keys(Keys::Normal);
        }
    }

    fn rename_key(&mut self, ev: &KeyEvent, base: &Key) {
        let Some(name) = &mut self.renaming else { return };
        match base {
            Key::Named(NamedKey::Enter) => return self.end_renaming(true),
            Key::Named(NamedKey::Escape) => return self.end_renaming(false),
            Key::Named(NamedKey::Backspace) if self.mods.control_key() => name.clear(),
            Key::Named(NamedKey::Backspace) => drop(name.pop()),
            _ if self.mods.control_key() || self.mods.alt_key() => {}
            _ => return self.typed(ev.text.as_deref().unwrap_or("").to_owned()),
        }
        self.redraw();
    }

    fn end_renaming(&mut self, keep: bool) {
        if let Some(name) = self.renaming.take() {
            if keep {
                self.layout.tab_mut().name = Some(name.trim().to_owned()).filter(|n| !n.is_empty());
            }
            self.arrange();
        }
    }

    fn start_renaming(&mut self) {
        self.renaming = Some(self.layout.tab().name.clone().unwrap_or_default());
        self.arrange();
    }

    // What can be done with keys, and mostly from the menu too.

    /// False if the key should go to the program after all.
    pub fn act(&mut self, a: Action) -> bool {
        let area = self.area();
        let id = self.layout.tab().active;
        let arrows = self.cfg.error_arrows;
        // An application on the alternate screen does its own scrolling.
        let history = self.active().is_some_and(|p| !p.modes().contains(TermMode::ALT_SCREEN));
        let lines = self.active().map_or(1, |p| p.size.lines) as i32;
        let scroll = match a {
            Action::ScrollPageUp => Some(Scroll::PageUp),
            Action::ScrollPageDown => Some(Scroll::PageDown),
            Action::ScrollToTop => Some(Scroll::Top),
            Action::ScrollToBottom => Some(Scroll::Bottom),
            Action::ScrollLineUp => Some(Scroll::Lines(1)),
            Action::ScrollLineDown => Some(Scroll::Lines(-1)),
            Action::ScrollHalfPageUp => Some(Scroll::Lines((lines / 2).max(1))),
            Action::ScrollHalfPageDown => Some(Scroll::Lines(-(lines / 2).max(1))),
            _ => None,
        };
        let jump = matches!(a, Action::PreviousError | Action::NextError | Action::PreviousCommand | Action::NextCommand);
        if scroll.is_some() || jump {
            let Some(p) = self.panes.get_mut(&id).filter(|_| history) else { return false };
            match (scroll, &a) {
                (Some(s), _) => p.scroll(s),
                (_, Action::PreviousError | Action::NextError) => p.go_to_error(a == Action::NextError, arrows),
                _ => p.go_to_command(a == Action::NextCommand),
            }
            self.refresh(id);
            return true;
        }
        if self.single() && matches!(a, Action::NewPane(_) | Action::NewFloatingPane | Action::ShowFloating | Action::NewTab | Action::RenameTab | Action::Float | Action::Group(_)) {
            return false;
        }
        // After these a group of keys has done its job.
        let last = matches!(
            a,
            Action::NewPane(_) | Action::NewFloatingPane | Action::Zoom | Action::Float | Action::ShowFloating | Action::Pin | Action::NewTab | Action::LastTab
                | Action::GoToTab(_) | Action::RenameTab | Action::PaneToNewTab | Action::PaneToNewWindow | Action::NewWindow
        );
        let many = self.layout.tab().ids().len() > 1;
        match a {
            Action::Chars(c) => self.input(c.into_bytes()),
            Action::None => {}
            Action::ReceiveChar => return false,
            Action::Copy => self.copy(false),
            Action::Paste => self.paste(false),
            Action::PasteSelection => self.paste(true),
            Action::IncreaseFontSize => self.zoom(self.points + 1.0),
            Action::DecreaseFontSize => self.zoom(self.points - 1.0),
            Action::ResetFontSize => self.zoom(self.cfg.size),
            Action::NextOutputMode => self.set_mode(None),
            Action::OutputAuto => self.set_mode(Some(Mode::Auto)),
            Action::OutputLive => self.set_mode(Some(Mode::Live)),
            Action::OutputJump => self.set_mode(Some(Mode::Jump)),
            Action::OutputLog => self.set_mode(Some(Mode::Log)),
            Action::Group(k) => self.switch_keys(k),
            Action::NewPane(None) if self.layout.tab().is_floating(id) => self.new_pane(None, true),
            Action::NewPane(side) => self.new_pane(side, false),
            Action::NewFloatingPane => self.new_pane(None, true),
            Action::ClosePane => self.close(vec![id]),
            Action::CloseTab => self.close(self.layout.tab().ids()),
            Action::Focus(side) | Action::FocusOrTab(side) => match self.layout.tab().neighbor(side, area) {
                Some(to) => {
                    self.layout.tab_mut().activate(to);
                    self.arrange();
                }
                None if matches!(a, Action::FocusOrTab(_)) => self.step_tab(side == Side::Right),
                None => {}
            },
            Action::FocusNext => {
                let t = self.layout.tab();
                let all: Vec<Id> = t.ids().into_iter().filter(|i| t.is_floating(*i) == t.is_floating(id)).collect();
                let at = all.iter().position(|i| *i == id).unwrap_or(0);
                self.layout.tab_mut().activate(all[(at + 1) % all.len()]);
                self.arrange();
            }
            Action::Zoom => {
                let t = self.layout.tab_mut();
                t.zoomed = !t.zoomed && many;
                self.arrange();
            }
            Action::Float => {
                self.layout.tab_mut().toggle_float(id, area);
                self.arrange();
            }
            Action::ShowFloating => {
                if self.layout.tab_mut().toggle_floating() { self.arrange() } else { self.new_pane(None, true) }
            }
            Action::Pin => {
                self.layout.tab_mut().toggle_pin(id);
                self.arrange();
            }
            Action::MovePane(side) => {
                let t = self.layout.tab_mut();
                if t.is_floating(id) {
                    t.move_float(id, toward(side), area);
                } else if let Some(other) = t.neighbor(side, area) {
                    t.swap(id, other);
                }
                self.arrange();
            }
            Action::Grow(side) | Action::Shrink(side) => {
                let by = if matches!(side, Side::Left | Side::Right) { STEP.0 } else { STEP.1 };
                self.layout.tab_mut().resize(side, if matches!(a, Action::Grow(_)) { by } else { -by }, area);
                self.arrange();
            }
            Action::NewTab => self.new_tab(),
            Action::NextTab => self.step_tab(true),
            Action::PreviousTab => self.step_tab(false),
            Action::LastTab => {
                let to = self.last_tab.and_then(|id| self.layout.tabs.iter().position(|t| t.ids().contains(&id)));
                to.into_iter().for_each(|i| self.go_to_tab(i));
            }
            Action::GoToTab(i) => self.go_to_tab(i),
            Action::RenameTab => self.start_renaming(),
            Action::MoveTabLeft | Action::MoveTabRight => {
                let (at, n) = (self.layout.at, self.layout.tabs.len());
                self.layout.move_tab(at, if matches!(a, Action::MoveTabRight) { (at + 1) % n } else { (at + n - 1) % n });
                self.arrange();
            }
            Action::PaneToNewTab if many => {
                self.layout.tab_mut().remove(id);
                self.last_tab = Some(self.layout.tab().active);
                self.layout.add_tab(id);
                self.arrange();
            }
            Action::PaneToNewTab => {}
            Action::PaneToNewWindow => self.send_away(id, None),
            Action::NewWindow => {
                let dir = self.panes.get(&id).and_then(folder).map(|d| d.to_string_lossy().into_owned());
                let dir = dir.into_iter().flat_map(|d| ["--working-directory".into(), d]);
                self.open_window(&["--new-window".into()].into_iter().chain(dir).collect::<Vec<_>>());
            }
            Action::CloseWindow => self.quit(),
            // All others are above.
            _ => return false,
        }
        if last {
            self.leave_keys();
        }
        true
    }

    /// None for the next mode.
    fn set_mode(&mut self, mode: Option<Mode>) {
        let Some(p) = self.active() else { return };
        let mode = mode.unwrap_or(p.mode.next());
        p.set_mode(mode);
        self.describe_soon();
        self.notify(format!("Output: {}", mode.name()));
    }

    fn new_pane(&mut self, side: Option<Side>, floating: bool) {
        let (area, id) = (self.area(), crate::keeper::number());
        let dir = self.active().and_then(|p| folder(p));
        let before = self.layout.clone();
        if floating {
            self.layout.tab_mut().add_float(id);
        } else if !self.layout.tab_mut().split(id, side, area) {
            return self.notify("There is no room for another pane");
        }
        self.start_in(id, dir, before);
    }

    pub fn new_tab(&mut self) {
        self.end_renaming(true);
        let (id, before) = (crate::keeper::number(), self.layout.clone());
        let dir = self.active().and_then(|p| folder(p));
        self.last_tab = Some(self.layout.tab().active);
        self.layout.add_tab(id);
        self.start_in(id, dir, before);
    }

    fn start_in(&mut self, id: Id, dir: Option<std::path::PathBuf>, before: crate::layout::Layout) {
        let r = self.layout.tab().places(self.area()).iter().find(|p| p.id == id).map_or(Rect { x: 0, y: 0, w: 80, h: 24 }, |p| p.rect);
        let size = Size { cols: r.w.max(2), lines: r.h.max(1) };
        if let Err(e) = self.start(id, None, dir, None, size, self.cell()) {
            self.layout = before;
            self.notify(format!("Cannot start a shell: {e}"));
        }
        self.arrange();
    }

    pub fn go_to_tab(&mut self, i: usize) {
        self.end_renaming(true);
        if i < self.layout.tabs.len() && i != self.layout.at {
            self.last_tab = Some(self.layout.tab().active);
            self.layout.at = i;
            self.arrange();
        }
    }

    fn step_tab(&mut self, forward: bool) {
        let n = self.layout.tabs.len();
        self.go_to_tab((self.layout.at + if forward { 1 } else { n - 1 }) % n);
    }

    /// What runs in these panes, apart from shells that wait.
    fn busy(&self, ids: &[Id]) -> Vec<String> {
        let busy = ids.iter().filter_map(|id| self.panes.get(id)).filter(|p| !p.ended && !rutty_term::at_shell(&p.session.file));
        busy.map(|p| front(&p.session.file).0.unwrap_or_else(|| "a program".into())).collect()
    }

    /// By key: one that still does something takes a second time.
    fn close(&mut self, ids: Vec<Id>) {
        let busy = self.busy(&ids);
        let sure = self.sure.take().is_some_and(|s| s.0 == ids && s.1 > Instant::now());
        if !busy.is_empty() && !sure {
            self.notify(format!("Again to end {}", busy.join(", ")));
            self.sure = Some((ids, Instant::now() + Duration::from_secs(3)));
            return;
        }
        self.end(ids);
        self.leave_keys();
    }

    fn end(&mut self, ids: Vec<Id>) {
        for id in ids {
            if let Some(p) = self.panes.get(&id) {
                p.session.pty.send(Input::End);
            }
            self.lose(id);
        }
    }

    // The menu.

    fn open_menu(&mut self, tab: bool) {
        use Action::*;
        let t = self.layout.tab();
        let (id, many) = (t.active, t.ids().len() > 1);
        let selected = self.panes.get(&id).is_some_and(|p| p.session.term.lock().selection.is_some());
        let does = |name: &str, a: Action| (name.to_owned(), Item::Do(a));
        let line = || (String::new(), Item::Line);
        let ends = |what: &str, ids: &[Id]| {
            let busy = self.busy(ids);
            if busy.is_empty() { what.to_owned() } else { format!("{what} (ends {})", busy.join(", ")) }
        };
        let mut items = vec![];
        if tab {
            items.extend([does("Rename tab", RenameTab), does("New tab", NewTab), line(), does(&ends("Close tab", &t.ids()), CloseTab)]);
        } else {
            if selected {
                items.push(does("Copy", Copy));
            }
            items.extend([does("Paste", Paste), line()]);
            if self.single() {
                items.push(does("New window", NewWindow));
            } else {
                items.extend([does("Split right", NewPane(Some(Side::Right))), does("Split down", NewPane(Some(Side::Down))), does("New floating pane", NewFloatingPane), does("New tab", NewTab), line()]);
            }
            if many {
                items.push(does(if t.zoomed { "Unzoom" } else { "Zoom" }, Zoom));
            }
            if t.is_floating(id) {
                items.extend([does("Put back among the others", Float), does(if t.is_pinned(id) { "Unpin" } else { "Pin on top" }, Pin)]);
            } else if !self.single() {
                items.push(does("Float", Float));
            }
            if many {
                items.push(does("Move to a new tab", PaneToNewTab));
            }
            if self.link.is_some() {
                if self.panes.len() > 1 {
                    items.push(does("Move to a new window", PaneToNewWindow));
                }
                let short = |s: &str| s.chars().take(30).collect::<String>();
                items.extend(self.others.iter().take(6).map(|(key, title)| (format!("Move to the window “{}”", short(title)), Item::Send(*key))));
            }
            let mode = self.panes.get(&id).map(|p| p.mode);
            let output = [("auto", Mode::Auto, OutputAuto), ("live", Mode::Live, OutputLive), ("jump", Mode::Jump, OutputJump), ("log", Mode::Log, OutputLog)];
            if self.grid.1 > items.len() + 9 {
                items.push(line());
                items.extend(output.into_iter().map(|(name, m, a)| does(&format!("Output: {name}{}", if mode == Some(m) { " •" } else { "" }), a)));
            }
            items.extend([line(), does(&ends("Close pane", &[id]), ClosePane)]);
        }
        self.menu = Some(Menu { at: self.mouse.cell, items, over: Option::None });
        self.redraw();
    }

    fn choose(&mut self, i: Option<usize>) {
        let item = self.menu.take().and_then(|m| m.items.into_iter().nth(i?)).map(|i| i.1);
        self.redraw();
        match item {
            // It said what that ends.
            Some(Item::Do(Action::ClosePane)) => self.end(vec![self.layout.tab().active]),
            Some(Item::Do(Action::CloseTab)) => self.end(self.layout.tab().ids()),
            Some(Item::Do(a)) => drop(self.act(a)),
            Some(Item::Send(key)) => self.send_away(self.layout.tab().active, Some(key)),
            Some(Item::Line) | None => {}
        }
    }

    fn menu_key(&mut self, key: &Key) {
        let Some(m) = &mut self.menu else { return };
        let n = m.items.len();
        let step = |from: Option<usize>, by: usize| {
            let first = from.unwrap_or(if by == 1 { n - 1 } else { 0 });
            (1..=n).map(|i| (first + i * by) % n).find(|i| m.items[*i].1 != Item::Line)
        };
        match key {
            Key::Named(NamedKey::ArrowDown) => m.over = step(m.over, 1),
            Key::Named(NamedKey::ArrowUp) => m.over = step(m.over, n - 1),
            Key::Named(NamedKey::Enter) => {
                let over = m.over;
                return self.choose(over);
            }
            _ => self.menu = None,
        }
        self.redraw();
    }

    // The mouse.

    /// Which pane the mouse is busy with, or over.
    pub fn mouse_pane(&self) -> Option<Id> {
        match &self.grab {
            Some(Grab::Pane(id)) => Some(*id),
            Some(_) => None,
            None => self.layout.tab().places(self.area()).iter().rev().find(|p| p.frame.unwrap_or(p.rect).has(self.mouse.cell)).map(|p| p.id),
        }
    }

    fn rect(&self, id: Id) -> Option<Rect> {
        self.layout.tab().places(self.area()).iter().find(|p| p.id == id).map(|p| p.rect)
    }

    /// The mouse's cell in a pane, the nearest one if it is elsewhere.
    fn cell_in(&self, id: Id) -> (usize, usize) {
        let Some(r) = self.rect(id) else { return (0, 0) };
        let (x, y) = self.mouse.cell;
        (x.saturating_sub(r.x).min(r.w.max(1) - 1), y.saturating_sub(r.y).min(r.h.max(1) - 1))
    }

    fn mouse_point(&self, id: Id, cols: usize, offset: usize) -> Point {
        let (col, row) = self.cell_in(id);
        Point { line: row as i32 - offset as i32, col: col.min(cols - 1) }
    }

    fn report(&self, id: Id, mode: TermMode, button: u8, pressed: bool) {
        let (c, r) = self.cell_in(id);
        if let (Some(p), Some(b)) = (self.panes.get(&id), keys::mouse(mode, button, self.mods, c, r, pressed)) {
            p.write(b);
        }
    }

    fn modes_of(&self, id: Id) -> TermMode {
        self.panes.get(&id).map_or(TermMode::empty(), |p| p.modes())
    }

    pub fn mouse_moved(&mut self, pos: PhysicalPosition<f64>) {
        let pad = self.cfg.padding as f64;
        let (cw, ch) = self.cell();
        let x = (pos.x - pad).max(0.0) / cw as f64;
        let y = (pos.y - pad).max(0.0) / ch as f64;
        let cell = ((x as usize).min(self.grid.0 - 1), (y as usize).min(self.grid.1 - 1));
        let left_half = x.fract() < 0.5 && (x as usize) < self.grid.0;
        let moved = cell != self.mouse.cell;
        if !moved && left_half == self.mouse.left_half && pos.y >= 0.0 {
            self.mouse.pos = pos;
            return;
        }
        (self.mouse.pos, self.mouse.cell, self.mouse.left_half) = (pos, cell, left_half);
        let area = self.area();
        if self.menu.is_some() || self.grab.is_none() && moved {
            self.hover();
            if self.menu.is_some() {
                return;
            }
        }
        match &mut self.grab {
            Some(Grab::Border(b)) => {
                let b = b.clone();
                let t = self.layout.tab_mut();
                t.drag(&b, if b.upright { cell.0 } else { cell.1 }, area);
                return self.arrange();
            }
            Some(Grab::Move(id, last)) | Some(Grab::Stretch(id, _, last)) => {
                let (id, by) = (*id, (cell.0 as isize - last.0 as isize, cell.1 as isize - last.1 as isize));
                *last = cell;
                let t = self.layout.tab_mut();
                match &self.grab {
                    Some(Grab::Stretch(_, (right, bottom), _)) => t.stretch_float(id, (by.0 * *right as isize, by.1 * *bottom as isize), area),
                    _ => t.move_float(id, by, area),
                }
                return self.arrange();
            }
            Some(Grab::Tab(from)) => {
                let from = *from;
                if let Hit::Tab(to) = self.scene().hit((cell.0, 0)) && to != from {
                    self.grab = Some(Grab::Tab(to));
                    self.layout.move_tab(from, to);
                    self.arrange();
                }
                return;
            }
            Some(Grab::Pane(_)) | None => {}
        }
        let Some(id) = self.mouse_pane() else { return };
        if self.mouse.selecting {
            let Some((r, p)) = self.rect(id).zip(self.panes.get(&id)) else { return };
            let mut term = p.session.term.lock();
            let (top, bottom) = (pad + (r.y * ch) as f64, pad + ((r.y + r.h) * ch) as f64);
            // The first row of the window is at its edge, where there is nothing above to point at.
            let over = if pos.y < if r.y == 0 { 0.0 } else { top } { 1 } else if pos.y > bottom { -1 } else { 0 };
            if over != 0 {
                term.scroll(Scroll::Lines(over));
            }
            let at = self.mouse_point(id, term.cols(), term.offset());
            let right = if cell.0 >= r.x + r.w { true } else { cell.0 >= r.x && !left_half };
            if let Some(s) = &mut term.selection {
                s.update(at, right);
            }
            drop(term);
            if let Some(p) = self.panes.get_mut(&id) {
                p.dirty = true;
                p.update_flow();
            }
            self.redraw();
        } else if moved && !self.mods.shift_key() {
            let mode = self.modes_of(id);
            match self.mouse.held {
                Some(b) if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) => self.report(id, mode, b + 32, true),
                None if mode.contains(TermMode::MOUSE_MOTION) && id == self.layout.tab().active => self.report(id, mode, 35, true),
                _ => {}
            }
        }
    }

    /// Show what the mouse is over.
    fn hover(&mut self) {
        let hit = self.scene().hit(self.mouse.cell);
        if let (Some(m), Hit::Menu(i)) = (&mut self.menu, &hit) && m.over != *i {
            m.over = *i;
            self.redraw();
        }
        let over = if let Hit::Button(b) = hit { Some(b) } else { None };
        let hint = if let Hit::Hint(i) = hit { Some(i) } else { None };
        if (std::mem::replace(&mut self.over, over), std::mem::replace(&mut self.over_hint, hint)) != (over, hint) {
            self.redraw();
        }
        let icon = match hit {
            Hit::Pane(_) => CursorIcon::Text,
            Hit::Border(b) if b.upright => CursorIcon::ColResize,
            Hit::Border(_) => CursorIcon::RowResize,
            Hit::Title(_) => CursorIcon::Move,
            Hit::Edge(_, true, true) => CursorIcon::SeResize,
            Hit::Edge(_, true, _) => CursorIcon::EResize,
            Hit::Edge(..) => CursorIcon::SResize,
            _ => CursorIcon::Default,
        };
        if let Some(w) = &self.win && self.mouse.icon.replace(icon).unwrap_or(CursorIcon::Text) != icon {
            w.window.set_cursor(icon);
        }
    }

    /// The second or third time at the same place.
    fn count_click(&mut self) -> usize {
        let (now, cell) = (Instant::now(), self.mouse.cell);
        let again = self.mouse.last_click.is_some_and(|(t, c)| now - t < DOUBLE && c == cell);
        self.mouse.clicks = if again { self.mouse.clicks % 3 + 1 } else { 1 };
        self.mouse.last_click = Some((now, cell));
        self.mouse.clicks
    }

    pub fn mouse_button(&mut self, button: MouseButton, pressed: bool) {
        let code = match button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            _ => return,
        };
        if pressed && self.grab.is_none() {
            let scene = self.scene();
            let hit = scene.hit(self.mouse.cell);
            if let (Hit::Hint(i), Some((_, mut keys))) = (&hit, scene.hint) {
                self.end_renaming(true);
                if let Some(a) = keys.swap_remove(*i).2.filter(|_| code == 0) {
                    self.act(a);
                    self.stay();
                    // The row may say something else now.
                    self.hover();
                }
                return;
            }
        }
        if pressed {
            self.leave_keys();
        }
        if pressed && self.grab.is_none() {
            let hit = self.scene().hit(self.mouse.cell);
            if self.renaming.is_some() {
                self.end_renaming(true);
            }
            match hit {
                // A click next to the menu only closes it.
                Hit::Menu(i) => return self.choose(i),
                Hit::NewTab if code == 0 => return self.new_tab(),
                Hit::Button(b) if code == 0 => {
                    match b {
                        Button::Right => drop(self.act(Action::NewPane(Some(Side::Right)))),
                        Button::Down => drop(self.act(Action::NewPane(Some(Side::Down)))),
                        Button::Menu => {
                            self.open_menu(false);
                            // Below the bar.
                            self.menu.iter_mut().for_each(|m| m.at.1 = 1);
                        }
                    }
                    return;
                }
                Hit::Tab(i) => {
                    self.go_to_tab(i);
                    match code {
                        0 if self.count_click() == 2 => self.start_renaming(),
                        0 => self.grab = Some(Grab::Tab(i)),
                        2 => self.open_menu(true),
                        _ => {}
                    }
                    return;
                }
                Hit::Border(b) => {
                    if code == 0 {
                        self.grab = Some(Grab::Border(b));
                    }
                    return;
                }
                Hit::Title(id) | Hit::Edge(id, ..) => {
                    self.activate(id);
                    match (code, hit) {
                        (0, Hit::Edge(_, right, bottom)) => self.grab = Some(Grab::Stretch(id, (right, bottom), self.mouse.cell)),
                        (0, _) => self.grab = Some(Grab::Move(id, self.mouse.cell)),
                        (2, _) => self.open_menu(false),
                        _ => {}
                    }
                    return;
                }
                Hit::Pane(id) => {
                    self.activate(id);
                    self.grab = Some(Grab::Pane(id));
                }
                Hit::NewTab | Hit::Button(_) | Hit::Hint(_) | Hit::Nothing => return,
            }
        }
        let Some(Grab::Pane(id)) = self.grab else {
            self.grab = None;
            return self.hover();
        };
        self.button_in(id, code, pressed);
        if !pressed {
            self.grab = None;
            self.hover();
        }
    }

    fn activate(&mut self, id: Id) {
        if self.layout.tab().active != id {
            self.layout.tab_mut().activate(id);
            self.arrange();
        }
    }

    fn button_in(&mut self, id: Id, code: u8, pressed: bool) {
        let arrows = self.cfg.error_arrows;
        let at = self.cell_in(id);
        let mode = self.modes_of(id);
        let Some(p) = self.panes.get_mut(&id) else { return };
        if let (0, true, Some((row, text))) = (code, pressed, &p.screen.note)
            && let Some(x) = (at.0 + text.chars().count()).checked_sub(p.size.cols)
            && at.1 == *row
        {
            // Left of the middle is the one before.
            p.go_to_error(x * 2 >= text.chars().count(), arrows);
            return self.refresh(id);
        }
        let reporting = mode.intersects(TermMode::MOUSE) && !self.mods.shift_key();
        if !pressed && self.mouse.selecting && code == 0 {
            self.mouse.selecting = false;
            self.mouse.held = None;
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
            if let Some(url) = self.url_under_mouse(id) {
                return open_url(&url);
            }
        }
        let was_held = self.mouse.held;
        self.mouse.held = pressed.then_some(code);
        if reporting {
            if pressed || was_held.is_some() {
                self.report(id, mode, code, pressed);
            }
            return;
        }
        if !pressed {
            return;
        }
        match code {
            0 => {
                let ty = match self.count_click() {
                    2 => Kind::Word,
                    3 => Kind::Lines,
                    _ if self.mods.control_key() => Kind::Block,
                    _ => Kind::Simple,
                };
                let Some(p) = self.panes.get(&id) else { return };
                let mut term = p.session.term.lock();
                let at = self.mouse_point(id, term.cols(), term.offset());
                term.selection = Some(Selection::new(ty, at, !self.mouse.left_half));
                drop(term);
                self.panes.get_mut(&id).into_iter().for_each(|p| p.dirty = true);
                self.redraw();
                self.mouse.selecting = true;
            }
            1 => self.paste(true),
            _ => {
                self.mouse.held = None;
                self.open_menu(false);
            }
        }
    }

    pub fn wheel(&mut self, delta: MouseScrollDelta) {
        self.mouse.scroll += match delta {
            MouseScrollDelta::LineDelta(_, y) => y as f64 * 3.0,
            MouseScrollDelta::PixelDelta(p) => p.y / self.cell().1 as f64,
        };
        let lines = self.mouse.scroll.trunc() as i32;
        self.mouse.scroll -= lines as f64;
        if lines == 0 || self.menu.is_some() {
            return;
        }
        let Some(id) = self.mouse_pane() else {
            // Over the tabs it goes through them.
            if self.mouse.cell.1 == 0 && self.layout.tabs.len() > 1 {
                let (at, last) = (self.layout.at, self.layout.tabs.len() - 1);
                self.go_to_tab(if lines < 0 { (at + 1).min(last) } else { at.saturating_sub(1) });
            }
            return;
        };
        let mode = self.modes_of(id);
        let n = lines.unsigned_abs() as usize;
        if mode.intersects(TermMode::MOUSE) && !self.mods.shift_key() {
            // Applications expect one report per wheel notch, not per line.
            let notches = if matches!(delta, MouseScrollDelta::LineDelta(..)) { n.div_ceil(3) } else { n };
            for _ in 0..notches {
                self.report(id, mode, if lines > 0 { 64 } else { 65 }, true);
            }
        } else if let Some(p) = self.panes.get_mut(&id) {
            if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) && !self.mods.shift_key() {
                let c = if lines > 0 { 'A' } else { 'B' };
                let lead = if mode.contains(TermMode::APP_CURSOR) { 'O' } else { '[' };
                p.write(format!("\x1b{lead}{c}").repeat(n).into_bytes());
            } else {
                p.scroll(Scroll::Lines(lines));
                self.refresh(id);
            }
        }
    }

    fn url_under_mouse(&self, id: Id) -> Option<String> {
        let term = self.panes.get(&id)?.session.term.lock();
        let p = self.mouse_point(id, term.cols(), term.offset());
        let mut row = vec![];
        term.read(p.line, &mut row);
        if let Some(uri) = term.link(row[p.col]).filter(|uri| !uri.starts_with(graphics::TAG)) {
            return Some(uri.to_owned());
        }
        let text: Vec<char> = row.iter().map(|c| term.char(*c)).collect();
        find_url(&text, p.col)
    }
}

fn toward(side: Side) -> (isize, isize) {
    match side {
        Side::Left => (-STEP.0, 0),
        Side::Right => (STEP.0, 0),
        Side::Up => (0, -STEP.1),
        Side::Down => (0, STEP.1),
    }
}
