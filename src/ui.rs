//! What the window draws itself: the tab bar, lines between panes, frames, the menu and the hints.
//! All of it is cells, like the text.
use crate::boxdraw;
use crate::config::{Action, Config, Keys};
use crate::font::Fonts;
use crate::layout::{Border, Id, Place, Rect, Side};
use crate::screen::{Atlas, Cell};
use unicode_width::UnicodeWidthChar;

/// Widest tab.
const TAB: usize = 28;
const PLUS: usize = 3;
/// Width of a button at the right end, and the narrowest window that has them.
const BUTTON: usize = 4;
const ROOM: usize = 40;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Button {
    Right,
    Down,
    Menu,
}

const BUTTONS: [(Button, u32, &str); 3] = [
    (Button::Right, boxdraw::SPLIT_RIGHT, "Split right"),
    (Button::Down, boxdraw::SPLIT_DOWN, "Split down"),
    (Button::Menu, boxdraw::MENU, "Menu"),
];

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Shape {
    #[default]
    Round,
    Chevron,
    Square,
}

impl Shape {
    pub fn parse(s: &str) -> Option<Shape> {
        Some(match s {
            "round" => Shape::Round,
            "chevron" => Shape::Chevron,
            "square" => Shape::Square,
            _ => return None,
        })
    }
    /// Where the first tab starts: a round end right at the edge of the window looks cut off.
    fn start(self) -> usize {
        (self == Shape::Round) as usize
    }
    /// What a tab needs beside its number and its name.
    fn extra(self) -> usize {
        match self {
            Shape::Round => 4,
            Shape::Chevron => 5,
            Shape::Square => 3,
        }
    }
}

/// The colors of what we draw: text and background where there are two.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Colors {
    /// The bar, the menu and the hints.
    pub bar: (u32, u32),
    /// What is less important there.
    pub soft: u32,
    pub accent: u32,
    pub tab: (u32, u32),
    pub active_tab: (u32, u32),
    /// A tab that rang.
    pub bell: u32,
    /// Between panes, and around the active one.
    pub line: u32,
    pub active_line: u32,
}

/// A row of the menu.
#[derive(Clone, PartialEq, Debug)]
pub enum Item {
    Do(Action),
    /// Move the pane to this window.
    Send(u64),
    Line,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Menu {
    /// Its corner.
    pub at: (usize, usize),
    pub items: Vec<(String, Item)>,
    /// The one under the mouse.
    pub over: Option<usize>,
}

impl Menu {
    fn rect(&self, cols: usize, rows: usize) -> Rect {
        let w = (self.items.iter().map(|i| width(&i.0)).max().unwrap_or(0) + 4).min(cols);
        let h = (self.items.len() + 2).min(rows);
        Rect { x: self.at.0.min(cols - w), y: self.at.1.min(rows - h), w, h }
    }
}

/// A key, what it does in a word, and what a click on it does.
pub type Hint = (String, String, Option<Action>);

/// Everything that decides what the window looks like, apart from what is in the panes.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Scene {
    pub cols: usize,
    pub rows: usize,
    /// None while there is only one. And whether something rang in it.
    pub tabs: Vec<(String, bool)>,
    pub at: usize,
    pub shape: Shape,
    /// At the right end of the bar, and the one under the mouse.
    pub buttons: bool,
    pub over: Option<Button>,
    /// The name being typed for the current one.
    pub renaming: Option<String>,
    pub places: Vec<Place>,
    /// Of the floating ones.
    pub titles: Vec<(Id, String)>,
    pub borders: Vec<Border>,
    pub active: Id,
    /// In the last row: a name, and keys and what they do.
    pub hint: Option<(String, Vec<Hint>)>,
    /// That row is always there, and whole.
    pub foot: bool,
    /// The hint under the mouse.
    pub over_hint: Option<usize>,
    pub menu: Option<Menu>,
}

/// What is at a place of the window.
#[derive(Clone, PartialEq, Debug)]
pub enum Hit {
    Tab(usize),
    NewTab,
    Button(Button),
    Hint(usize),
    Border(Border),
    /// The upper edge of a floating pane, and its lower corner or an edge next to that.
    Title(Id),
    Edge(Id, bool, bool),
    Pane(Id),
    Menu(Option<usize>),
    Nothing,
}

pub fn width(s: &str) -> usize {
    s.chars().filter_map(|c| c.width()).sum()
}

/// As much of it as fits.
fn cut(s: &str, room: usize) -> String {
    if width(s) <= room {
        return s.into();
    }
    let (mut out, mut w) = (String::new(), 0);
    for c in s.chars() {
        w += c.width().unwrap_or(0);
        if w + 1 > room {
            break;
        }
        out.push(c);
    }
    if room > 0 {
        out.push('…');
    }
    out
}

/// Where each tab is in the bar. Those that do not fit are left out, but never the current one.
fn tab_spots(scene: &Scene) -> Vec<(usize, usize, usize)> {
    let room = scene.cols.saturating_sub(scene.shape.start() + PLUS + scene.buttons_width());
    let name = |i: usize| if i == scene.at && scene.renaming.is_some() { scene.renaming.as_deref().unwrap_or_default() } else { &scene.tabs[i].0 };
    let mut widths: Vec<usize> = (0..scene.tabs.len()).map(|i| (width(name(i)) + scene.shape.extra() + (i == scene.at && scene.renaming.is_some()) as usize + (i + 1).to_string().len()).min(TAB)).collect();
    let least = 3 + scene.shape.extra();
    while widths.iter().sum::<usize>() > room && let Some(most) = widths.iter_mut().max().filter(|w| **w > least) {
        *most -= 1;
    }
    let mut first = 0;
    while first < scene.at && widths[first..=scene.at].iter().sum::<usize>() > room {
        first += 1;
    }
    let start = scene.shape.start();
    let mut x = start;
    (first..widths.len()).map_while(|i| {
        let spot = (i, x, widths[i]);
        x += widths[i];
        (x <= start + room || i == scene.at).then_some(spot)
    }).collect()
}

impl Scene {
    fn buttons_width(&self) -> usize {
        if self.buttons && self.cols >= ROOM { BUTTONS.len() * BUTTON } else { 0 }
    }

    /// A single pane and nothing else.
    pub fn plain(&self) -> bool {
        self.tabs.is_empty() && self.hint.is_none() && self.menu.is_none() && self.borders.is_empty() && self.places.len() == 1 && self.places[0].frame.is_none()
    }

    /// Where the name of the keys is in the last row, and each of them. The last one always has room: it says how to get out.
    fn hint_spots(&self) -> Vec<(usize, usize)> {
        let Some((name, keys)) = &self.hint else { return vec![] };
        // A key and what it does have a space between them, which the number of a tab has too.
        let w = |n: usize| n + self.shape.extra() - 1;
        let widths: Vec<usize> = std::iter::once(if name.is_empty() { 0 } else { w(width(name)) }).chain(keys.iter().map(|k| w(width(&k.0) + 1 + width(&k.1)))).collect();
        let last = if keys.is_empty() { 0 } else { widths[keys.len()] };
        let mut x = self.shape.start();
        widths.iter().enumerate().map(|(i, w)| {
            let fits = i == 0 || i == keys.len() || x + w + last <= self.cols;
            let w = if fits { (*w).min(self.cols.saturating_sub(x)) } else { 0 };
            x += w;
            (x - w, if w < self.shape.extra() { 0 } else { w })
        }).collect()
    }

    fn hint_rect(&self) -> Option<Rect> {
        if self.foot {
            return Some(Rect { x: 0, y: self.rows.checked_sub(1)?, w: self.cols, h: 1 });
        }
        let end = self.hint_spots().iter().map(|s| s.0 + s.1).max()?;
        Some(Rect { x: 0, y: self.rows.checked_sub(1)?, w: end.min(self.cols), h: 1 })
    }

    /// What lies over the panes.
    pub fn covers(&self) -> Vec<Rect> {
        self.hint_rect().into_iter().chain(self.menu.as_ref().map(|m| m.rect(self.cols, self.rows))).collect()
    }

    pub fn hit(&self, at: (usize, usize)) -> Hit {
        if let Some(m) = &self.menu {
            let r = m.rect(self.cols, self.rows);
            let i = r.has(at).then(|| at.1.wrapping_sub(r.y + 1)).filter(|i| m.items.get(*i).is_some_and(|i| i.1 != Item::Line));
            return Hit::Menu(i);
        }
        if !self.tabs.is_empty() && at.1 == 0 {
            let spots = tab_spots(self);
            let end = spots.last().map_or(0, |s| s.1 + s.2);
            // The corner of the window belongs to the first one.
            let x = at.0.max(self.shape.start());
            return match spots.iter().find(|s| (s.1..s.1 + s.2).contains(&x)) {
                Some(s) => Hit::Tab(s.0),
                None if (end..end + PLUS).contains(&at.0) => Hit::NewTab,
                None => {
                    let from = self.cols - self.buttons_width();
                    at.0.checked_sub(from).and_then(|x| BUTTONS.get(x / BUTTON)).map_or(Hit::Nothing, |b| Hit::Button(b.0))
                }
            };
        }
        if self.hint_rect().is_some_and(|r| r.has(at)) {
            let i = self.hint_spots().iter().skip(1).position(|(x, w)| (*x..x + w).contains(&at.0));
            return i.filter(|i| self.hint.as_ref().is_some_and(|h| h.1[*i].2.is_some())).map_or(Hit::Nothing, Hit::Hint);
        }
        for p in self.places.iter().rev() {
            if p.rect.has(at) {
                return Hit::Pane(p.id);
            }
            if let Some(f) = p.frame.filter(|f| f.has(at)) {
                return match (at.0 + 1 == f.x + f.w, at.1 + 1 == f.y + f.h) {
                    (right, bottom) if bottom || right && at.1 > f.y => Hit::Edge(p.id, right, bottom),
                    _ => Hit::Title(p.id),
                };
            }
        }
        self.borders.iter().find(|b| b.rect.has(at)).map_or(Hit::Nothing, |b| Hit::Border(b.clone()))
    }
}

/// One drawing of the scene. None where a pane shows.
struct Paper<'a> {
    cols: usize,
    cells: Vec<Option<Cell>>,
    atlas: &'a mut Atlas,
    fonts: &'a mut Fonts,
}

impl Paper<'_> {
    fn clear(&mut self, r: Rect, with: Option<Cell>) {
        for y in r.y..r.y + r.h {
            self.cells.iter_mut().skip(y * self.cols + r.x).take(r.w).for_each(|c| *c = with);
        }
    }
    /// What is behind a tab and the like: its ends, and after a round one a gap to the next. Returns from
    /// where to where there is room for text.
    fn ribbon(&mut self, shape: Shape, x: usize, y: usize, w: usize, (fg, bg): (u32, u32), around: u32) -> (usize, usize) {
        let (from, to) = match shape {
            Shape::Round => (x + 1, x + w - 2),
            Shape::Chevron => (x + 1, x + w - 1),
            Shape::Square => (x, x + w),
        };
        self.clear(Rect { x: from, y, w: to - from, h: 1 }, Some(Cell([0, fg, bg, fg])));
        match shape {
            Shape::Round => {
                self.shape(x, y, boxdraw::LEFT, 1, (bg, around));
                self.shape(to, y, boxdraw::RIGHT, 1, (bg, around));
                // A round end is as good as a space.
                return (from, to);
            }
            Shape::Chevron => {
                self.shape(x, y, 0xe0b0, 1, (around, bg));
                self.shape(to, y, 0xe0b0, 1, (bg, around));
            }
            Shape::Square => {}
        }
        (from + 1, to - 1)
    }
    /// One of those in `boxdraw`.
    fn shape(&mut self, x: usize, y: usize, code: u32, cells: usize, (fg, bg): (u32, u32)) {
        let glyph = char::from_u32(code).map_or(0, |c| self.atlas.letter(self.fonts, c, false, cells));
        for i in 0..cells {
            if let Some(cell) = self.cells.get_mut(y * self.cols + x + i) {
                *cell = Some(Cell([glyph + i as u32, fg, bg, fg]));
            }
        }
    }
    /// Returns where it ends.
    fn text(&mut self, mut x: usize, y: usize, s: &str, (fg, bg): (u32, u32), bold: bool) -> usize {
        for c in s.chars() {
            let w = c.width().unwrap_or(0);
            if w == 0 || x + w > self.cols {
                continue;
            }
            let glyph = self.atlas.letter(self.fonts, c, bold, w);
            for i in 0..w {
                let g = if glyph & 0xffff == 0 { 0 } else { glyph + i as u32 };
                if let Some(cell) = self.cells.get_mut(y * self.cols + x + i) {
                    *cell = Some(Cell([g, fg, bg, fg]));
                }
            }
            x += w;
        }
        x
    }
}

/// What the window draws over and around its panes. With the colors of text in them.
pub fn paint(scene: &Scene, atlas: &mut Atlas, fonts: &mut Fonts, colors: &Colors, (text, back): (u32, u32)) -> Vec<Option<Cell>> {
    let Colors { bar: (fore, bar), soft, accent, line, active_line, .. } = *colors;
    let mut p = Paper { cols: scene.cols, cells: vec![None; scene.cols * scene.rows], atlas, fonts };

    // Lines between panes, which meet where they meet.
    let on = |x: usize, y: usize| scene.borders.iter().any(|b| b.rect.has((x, y)));
    let active = scene.places.iter().find(|p| p.id == scene.active && p.frame.is_none()).map(|p| p.rect);
    for b in &scene.borders {
        for y in b.rect.y..b.rect.y + b.rect.h {
            for x in b.rect.x..b.rect.x + b.rect.w {
                let (l, r) = (x > 0 && on(x - 1, y), on(x + 1, y));
                let (u, d) = (y > 0 && on(x, y - 1), on(x, y + 1));
                let c = match (l || !b.upright, r || !b.upright, u || b.upright, d || b.upright) {
                    (true, true, true, true) if l && r && u && d => '┼',
                    (_, true, true, true) if b.upright && !l => '├',
                    (true, _, true, true) if b.upright && !r => '┤',
                    (true, true, _, true) if !b.upright && !u => '┬',
                    (true, true, true, _) if !b.upright && !d => '┴',
                    _ if b.upright => '│',
                    _ => '─',
                };
                let near = active.is_some_and(|a| x + 1 >= a.x && x <= a.x + a.w && y + 1 >= a.y && y <= a.y + a.h);
                p.text(x, y, c.encode_utf8(&mut [0; 4]), (if near { active_line } else { line }, back), false);
            }
        }
    }

    for place in &scene.places {
        let Some(f) = place.frame else { continue };
        p.clear(f, None);
        let colors = (if place.id == scene.active { active_line } else { line }, back);
        let across = "─".repeat(f.w.saturating_sub(2));
        p.text(f.x, f.y, &format!("╭{across}╮"), colors, false);
        for y in f.y + 1..(f.y + f.h).saturating_sub(1) {
            p.text(f.x, y, "│", colors, false);
            p.text(f.x + f.w - 1, y, "│", colors, false);
        }
        p.text(f.x, f.y + f.h - 1, &format!("╰{across}╯"), colors, false);
        let title = scene.titles.iter().find(|t| t.0 == place.id).map_or("", |t| &t.1);
        let pin = if place.pinned { "• " } else { "" };
        let title = cut(&format!("{pin}{title}"), f.w.saturating_sub(6));
        if !title.is_empty() {
            p.text(f.x + 2, f.y, &format!(" {title} "), (text, back), false);
        }
    }

    if !scene.tabs.is_empty() {
        p.clear(Rect { x: 0, y: 0, w: scene.cols, h: 1 }, Some(Cell([0, soft, bar, soft])));
        let mut end = 0;
        for (i, x, w) in tab_spots(scene) {
            let typed = scene.renaming.as_ref().filter(|_| i == scene.at);
            let (name, rang) = &scene.tabs[i];
            let here = i == scene.at;
            let (mut fg, bg) = if here { colors.active_tab } else { colors.tab };
            if *rang && !here {
                fg = colors.bell;
            }
            let (from, to) = p.ribbon(scene.shape, x, 0, w, (fg, bg), bar);
            let at = p.text(from, 0, &format!("{} ", i + 1), (fg, bg), false);
            let name = cut(typed.unwrap_or(name), to.saturating_sub(at + typed.is_some() as usize));
            let at = p.text(at, 0, &name, (fg, bg), here);
            if typed.is_some() {
                p.text(at, 0, "▏", (fg, bg), false);
            }
            end = x + w;
        }
        p.text(end, 0, " + ", (soft, bar), true);
        let from = scene.cols - scene.buttons_width();
        for (i, (button, shape, name)) in BUTTONS.iter().enumerate().filter(|_| from < scene.cols) {
            let (x, over) = (from + i * BUTTON, scene.over == Some(*button));
            let (fg, bg) = if over { colors.active_tab } else { (soft, bar) };
            p.clear(Rect { x, y: 0, w: BUTTON, h: 1 }, Some(Cell([0, fg, bg, fg])));
            if over && scene.shape != Shape::Square {
                p.shape(x, 0, boxdraw::LEFT, 1, (bg, bar));
                p.shape(x + 3, 0, boxdraw::RIGHT, 1, (bg, bar));
            }
            p.shape(x + 1, 0, *shape, 2, (fg, bg));
            if over && let Some(at) = from.checked_sub(width(name) + 1).filter(|at| *at >= end + PLUS) {
                p.text(at, 0, name, (fore, bar), false);
            }
        }
    }

    if let (Some((name, keys)), Some(r)) = (&scene.hint, scene.hint_rect()) {
        p.clear(r, Some(Cell([0, fore, bar, fore])));
        let spots = scene.hint_spots();
        if let Some((x, w)) = spots.first().filter(|s| s.1 > 0) {
            let (from, to) = p.ribbon(scene.shape, *x, r.y, *w, colors.active_tab, bar);
            p.text(from, r.y, &cut(name, to - from), colors.active_tab, true);
        }
        for (i, ((key, what, _), (x, w))) in keys.iter().zip(spots.iter().skip(1)).enumerate().filter(|k| k.1.1.1 > 0) {
            let over = scene.over_hint == Some(i);
            let (fg, bg) = if over { colors.active_tab } else { colors.tab };
            let accent = if over { fg } else { accent };
            let (from, to) = p.ribbon(scene.shape, *x, r.y, *w, (fg, bg), bar);
            let at = p.text(from, r.y, &cut(key, to - from), (accent, bg), true) + 1;
            p.text(at, r.y, &cut(what, to.saturating_sub(at)), (fg, bg), false);
        }
    }

    if let Some(m) = &scene.menu {
        let r = m.rect(scene.cols, scene.rows);
        p.clear(r, Some(Cell([0, fore, bar, fore])));
        let across = "─".repeat(r.w.saturating_sub(2));
        p.text(r.x, r.y, &format!("╭{across}╮"), (line, bar), false);
        for (i, (name, item)) in m.items.iter().enumerate().take(r.h.saturating_sub(2)) {
            let y = r.y + 1 + i;
            if *item == Item::Line {
                p.text(r.x, y, &format!("├{across}┤"), (line, bar), false);
                continue;
            }
            let (fg, bg) = if m.over == Some(i) { colors.active_tab } else { (fore, bar) };
            p.clear(Rect { x: r.x + 1, y, w: r.w.saturating_sub(2), h: 1 }, Some(Cell([0, fg, bg, fg])));
            p.text(r.x, y, "│", (line, bar), false);
            p.text(r.x + r.w - 1, y, "│", (line, bar), false);
            p.text(r.x + 2, y, &cut(name, r.w.saturating_sub(4)), (fg, bg), false);
        }
        p.text(r.x, r.y + r.h - 1, &format!("╰{across}╯"), (line, bar), false);
    }
    p.cells
}

/// A few words for the hints.
fn words(a: &Action) -> Option<&'static str> {
    use Action::*;
    Some(match a {
        NewPane(Option::None) => "new",
        NewPane(Some(Side::Right)) => "right",
        NewPane(Some(Side::Down)) => "down",
        NewPane(Some(Side::Left)) => "left",
        NewPane(Some(Side::Up)) => "up",
        NewFloatingPane => "new floating",
        ClosePane | CloseTab => "close",
        Zoom => "zoom",
        Float => "float",
        ShowFloating => "show floating",
        Pin => "pin",
        FocusNext => "next",
        NewTab => "new",
        RenameTab => "rename",
        NextTab => "next",
        PreviousTab => "previous",
        LastTab => "last",
        PaneToNewTab => "pane to new tab",
        PaneToNewWindow => "pane to new window",
        NewWindow => "new window",
        CloseWindow => "close window, all goes on",
        ScrollLineUp | ScrollHalfPageUp | ScrollLineDown | ScrollHalfPageDown => return Option::None,
        ScrollPageUp => "page up",
        ScrollPageDown => "page down",
        ScrollToBottom => "to the end",
        PreviousError => "error before",
        NextError => "next error",
        PreviousCommand => "command before",
        NextCommand => "next command",
        Group(Keys::Normal) => "unlock",
        _ => return Option::None,
    })
}

/// What a group of keys does, for the last row.
pub fn hints(cfg: &Config, keys: Keys) -> (String, Vec<Hint>) {
    let all = cfg.hints(keys);
    let mut out: Vec<Hint> = vec![];
    // Four keys for four sides are one thing.
    for (what, name) in [(Action::Focus as fn(Side) -> Action, "go"), (Action::Grow, "grow"), (Action::Shrink, "shrink"), (Action::MovePane, "move")] {
        let keys: String = [Side::Left, Side::Down, Side::Up, Side::Right].iter().filter_map(|s| all.iter().find(|a| a.1 == what(*s))).map(|a| a.0.as_str()).collect();
        if !keys.is_empty() {
            out.push((keys, name.into(), None));
        }
    }
    out.extend(all.iter().filter_map(|(k, a)| Some((k.clone(), words(a)?.to_owned(), Some(a.clone())))));
    if keys != Keys::Locked {
        out.push(("Esc".into(), "done".into(), Some(Action::Group(Keys::Normal))));
    }
    (keys.name().to_uppercase(), out)
}

/// What there is at any time: the keys that start a group. Those with Ctrl, as all are by default, say so only once.
pub fn groups(cfg: &Config) -> (String, Vec<Hint>) {
    let mut out: Vec<Hint> = cfg.hints(Keys::Normal).into_iter().filter_map(|(key, a)| {
        let what = match a {
            Action::Group(Keys::Pane) => "pane",
            Action::Group(Keys::Tab) => "tab",
            Action::Group(Keys::Resize) => "resize",
            Action::Group(Keys::Move) => "move",
            Action::Group(Keys::Scroll) => "scroll",
            Action::Group(Keys::Session) => "window",
            Action::Group(Keys::Locked) => "lock",
            _ => return None,
        };
        Some((key, what.into(), Some(a)))
    }).collect();
    let ctrl = |h: &Hint| h.0.strip_prefix("Ctrl+").is_some_and(|k| k.chars().count() == 1);
    if out.is_empty() || !out.iter().all(ctrl) {
        return (String::new(), out);
    }
    out.iter_mut().for_each(|h| h.0 = h.0.split_off(5));
    ("Ctrl+".into(), out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Layout;

    fn text(scene: &Scene) -> Vec<String> {
        let mut fonts = Fonts::new("monospace", 16.0).unwrap();
        let mut atlas = Atlas::new((fonts.m.w, fonts.m.h));
        let colors = Colors::default();
        // Which glyph is which letter.
        let mut names = std::collections::HashMap::from([(0, ' ')]);
        for c in "0123456789+abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ│─├┤┬┴┼╭╮╰╯•…▏←→↑↓,".chars() {
            for bold in [false, true] {
                names.entry(atlas.letter(&mut fonts, c, bold, 1)).or_insert(c);
            }
        }
        for (code, name, cells) in [(boxdraw::LEFT, '(', 1), (boxdraw::RIGHT, ')', 1), (0xe0b0, '>', 1), (boxdraw::SPLIT_RIGHT, 'R', 2), (boxdraw::SPLIT_DOWN, 'D', 2), (boxdraw::MENU, 'M', 2)] {
            let g = atlas.letter(&mut fonts, char::from_u32(code).unwrap(), false, cells);
            (0..cells as u32).for_each(|i| {
                names.insert(g + i, name);
            });
        }
        let cells = paint(scene, &mut atlas, &mut fonts, &colors, (1, 2));
        cells.chunks(scene.cols).map(|r| r.iter().map(|c| c.map_or('.', |c| names[&c.0[0]])).collect()).collect()
    }

    #[test]
    fn a_window_with_everything() {
        let mut l = Layout::new(1);
        l.add_tab(2);
        let area = Rect { x: 0, y: 1, w: 40, h: 9 };
        let t = l.tab_mut();
        assert!(t.split(3, Some(Side::Right), area) && t.split(4, Some(Side::Down), area));
        let mut s = Scene { cols: 40, rows: 10, tabs: vec![("one".into(), false), ("two".into(), false)], at: 1, places: t.places(area), borders: t.borders(area), active: 2, shape: Shape::Square, ..Scene::default() };
        assert_eq!(text(&s), [
            " 1 one  2 two  +                        ",
            "....................│...................",
            "....................│...................",
            "....................│...................",
            "....................│...................",
            "....................├───────────────────",
            "....................│...................",
            "....................│...................",
            "....................│...................",
            "....................│...................",
        ]);
        let at = |s: &Scene, x, y| s.hit((x, y));
        assert_eq!((at(&s, 1, 0), at(&s, 9, 0), at(&s, 15, 0), at(&s, 30, 0)), (Hit::Tab(0), Hit::Tab(1), Hit::NewTab, Hit::Nothing));
        assert_eq!((at(&s, 3, 4), at(&s, 30, 2), at(&s, 30, 8)), (Hit::Pane(2), Hit::Pane(3), Hit::Pane(4)));
        assert!(matches!(at(&s, 20, 3), Hit::Border(b) if b.upright) && matches!(at(&s, 30, 5), Hit::Border(b) if !b.upright));

        l.tab_mut().add_float(5);
        (s.places, s.titles) = (l.tab().places(area), vec![(5, "vim".into())]);
        s.hint = Some(("PANE".into(), vec![("n".into(), "new".into(), None), ("x".into(), "close".into(), None)]));
        s.menu = Some(Menu { at: (39, 1), items: vec![("Copy".into(), Item::Do(Action::Copy)), (String::new(), Item::Line), ("Split".into(), Item::Do(Action::NewPane(None)))], over: None });
        assert_eq!(text(&s), [
            " 1 one  2 two  +                        ",
            "....................│..........╭───────╮",
            "........╭─ vim ────────────────│ Copy  │",
            "........│......................├───────┤",
            "........│......................│ Split │",
            "........│......................╰───────╯",
            "........╰──────────────────────╯........",
            "....................│...................",
            "....................│...................",
            " PANE  n new  x close ..................",
        ]);
        assert_eq!((at(&s, 33, 2), at(&s, 33, 3), at(&s, 1, 1)), (Hit::Menu(Some(0)), Hit::Menu(None), Hit::Menu(None)));
        s.menu = None;
        assert_eq!((at(&s, 12, 2), at(&s, 12, 4), at(&s, 31, 6), at(&s, 31, 4), at(&s, 12, 6)), (Hit::Title(5), Hit::Pane(5), Hit::Edge(5, true, true), Hit::Edge(5, true, false), Hit::Edge(5, false, true)));
        assert!(!s.plain());
    }

    #[test]
    fn a_bar_with_shapes_and_buttons() {
        let places = vec![Place { id: 1, rect: Rect { x: 0, y: 1, w: 44, h: 1 }, frame: None, pinned: false }];
        let mut s = Scene { cols: 44, rows: 2, tabs: vec![("one".into(), false), ("two".into(), false)], buttons: true, places, active: 1, ..Scene::default() };
        assert_eq!(text(&s)[0], " (1 one) (2 two)  +              RR  DD  MM ");
        assert_eq!([0, 8, 9, 18, 21, 32, 35, 36, 43].map(|x| s.hit((x, 0))), [Hit::Tab(0), Hit::Tab(0), Hit::Tab(1), Hit::NewTab, Hit::Nothing, Hit::Button(Button::Right), Hit::Button(Button::Right), Hit::Button(Button::Down), Hit::Button(Button::Menu)]);
        s.over = Some(Button::Down);
        assert_eq!(text(&s)[0], " (1 one) (2 two)  +  Split down  RR (DD) MM ");
        s.shape = Shape::Chevron;
        assert_eq!(text(&s)[0], "> 1 one >> 2 two > + Split down  RR (DD) MM ");
        // No room for them.
        (s.cols, s.over) = (30, None);
        assert_eq!(text(&s)[0], "> 1 one >> 2 two > +          ");
        // Something typed shows where it goes on.
        (s.shape, s.renaming) = (Shape::Round, Some("new".into()));
        assert_eq!(text(&s)[0], " (1 new▏) (2 two)  +          ");
    }

    #[test]
    fn the_last_row_always_says_how_to_get_out() {
        let keys = |k: &[(&str, &str)]| k.iter().map(|(a, b)| (a.to_string(), b.to_string(), Some(Action::NewTab))).collect();
        let places = vec![Place { id: 1, rect: Rect { x: 0, y: 0, w: 50, h: 1 }, frame: None, pinned: false }];
        let mut s = Scene { cols: 50, rows: 1, places, active: 1, hint: Some(("TAB".into(), keys(&[("n", "new"), ("r", "rename"), ("x", "close"), ("Esc", "done")]))), ..Scene::default() };
        assert_eq!(text(&s)[0], " (TAB) (n new) (r rename) (x close) (Esc done) ...");
        (s.cols, s.places[0].rect.w) = (40, 40);
        assert_eq!(text(&s)[0], " (TAB) (n new) (r rename) (Esc done) ...");
        s.shape = Shape::Chevron;
        assert_eq!(text(&s)[0], "> TAB >> n new >> r rename >> Esc done >");
        // However narrow, and with a long text.
        for cols in 1..30 {
            (s.cols, s.places[0].rect.w) = (cols, cols);
            for shape in [Shape::Round, Shape::Chevron, Shape::Square] {
                s.shape = shape;
                text(&s);
            }
        }
        (s.shape, s.hint) = (Shape::Round, Some(("All keys go to the program".into(), vec![])));
        text(&s);
    }

    #[test]
    fn a_last_row_that_is_always_there() {
        let c = |s: &str| groups(&Config::from_table(&s.parse().unwrap()));
        let places = vec![Place { id: 1, rect: Rect { x: 0, y: 0, w: 90, h: 1 }, frame: None, pinned: false }];
        let s = Scene { cols: 90, rows: 2, places, active: 1, hint: Some(c("")), foot: true, ..Scene::default() };
        assert_eq!(text(&s)[1].trim_end(), " (Ctrl+) (g lock) (p pane) (t tab) (n resize) (h move) (s scroll) (o window)");
        let at = |x| s.hit((x, 1));
        assert_eq!((at(0), at(3), at(10), at(20), at(29), at(85)), (Hit::Nothing, Hit::Nothing, Hit::Hint(0), Hit::Hint(1), Hit::Hint(2), Hit::Nothing));
        assert_eq!(s.hit((3, 0)), Hit::Pane(1));
        // Another key for one of them, and none at all.
        let other = c("[[keyboard.bindings]]\nkey = \"F2\"\naction = \"PaneKeys\"\n[[keyboard.bindings]]\nkey = \"p\"\nmods = \"Control\"\naction = \"ReceiveChar\"");
        assert!(other.0.is_empty() || other.1.iter().all(|h| h.1 != "pane"), "{other:?}");
        assert!(c("[keyboard]\npane_keys = false").1.is_empty());
    }

    #[test]
    fn many_tabs_get_narrow() {
        let s = Scene { cols: 40, rows: 3, tabs: vec![("a long name for a tab".into(), false); 12], at: 9, shape: Shape::Square, ..Scene::default() };
        let spots = tab_spots(&s);
        assert!(spots.iter().any(|t| t.0 == 9) && spots.iter().all(|t| t.1 + t.2 <= 37), "{spots:?}");
        assert_eq!((cut("漢漢漢", 4), cut("abc", 3)), ("漢…".into(), "abc".into()));
    }
}
