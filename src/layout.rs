//! Where the panes of a window are: tabs, panes next to each other, and floating ones. All in cells.
use serde_json::{Value, json};

/// Every pane that there ever was has its own.
pub type Id = u64;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Rect {
    pub fn has(&self, (x, y): (usize, usize)) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
    fn inner(self) -> Rect {
        Rect { x: self.x + 1, y: self.y + 1, w: self.w.saturating_sub(2), h: self.h.saturating_sub(2) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

impl Side {
    fn across(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }
    fn forward(self) -> bool {
        matches!(self, Side::Right | Side::Down)
    }
}

/// Smallest pane that one gets by splitting.
const LEAST: (usize, usize) = (8, 2);

#[derive(Clone, PartialEq, Debug)]
enum Node {
    Pane(Id),
    /// `across`: next to each other, rather than below. Sizes are relative.
    Split { across: bool, parts: Vec<(f32, Node)> },
}

/// A line between two parts of a split.
#[derive(Clone, PartialEq, Debug)]
pub struct Border {
    pub rect: Rect,
    /// It goes up and down.
    pub upright: bool,
    /// Which split, by the way there, and after which of its parts.
    path: Vec<usize>,
    after: usize,
}

/// Parts of the window, so that they stay in it at any size.
#[derive(Clone, PartialEq, Debug)]
struct Float {
    id: Id,
    at: [f32; 4],
    /// Stays when the others are hidden.
    pinned: bool,
}

/// A pane on display.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub id: Id,
    /// Of its text.
    pub rect: Rect,
    /// Floating panes have one around them.
    pub frame: Option<Rect>,
    pub pinned: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Tab {
    /// Given by the user.
    pub name: Option<String>,
    root: Option<Node>,
    floats: Vec<Float>,
    pub active: Id,
    /// The active pane has the whole window.
    pub zoomed: bool,
    /// Floating panes are shown.
    pub floating: bool,
}

/// How many cells each part gets, with a line between them.
fn shares(parts: &[(f32, Node)], room: usize) -> Vec<usize> {
    let room = room.saturating_sub(parts.len() - 1);
    let all: f32 = parts.iter().map(|p| p.0.max(0.0)).sum::<f32>().max(1e-6);
    let (mut done, mut given) = (0.0, 0);
    let mut out: Vec<usize> = parts.iter().map(|p| {
        done += p.0.max(0.0);
        let to = (done / all * room as f32).round() as usize;
        let n = to.min(room) - given;
        given += n;
        n
    }).collect();
    // None without any, for as long as there is enough.
    while let Some(none) = out.iter().position(|n| *n == 0) {
        match out.iter().enumerate().max_by_key(|n| n.1) {
            Some((most, n)) if *n > 1 => (out[most], out[none]) = (*n - 1, 1),
            _ => break,
        }
    }
    out
}

impl Node {
    fn walk(&self, area: Rect, path: &mut Vec<usize>, panes: &mut Vec<(Id, Rect)>, borders: &mut Vec<Border>) {
        let (across, parts) = match self {
            Node::Pane(id) => return panes.push((*id, area)),
            Node::Split { across, parts } => (*across, parts),
        };
        let mut at = if across { area.x } else { area.y };
        let end = if across { area.x + area.w } else { area.y + area.h };
        for (i, n) in shares(parts, if across { area.w } else { area.h }).into_iter().enumerate() {
            let rect = if across { Rect { x: at, w: n, ..area } } else { Rect { y: at, h: n, ..area } };
            path.push(i);
            parts[i].1.walk(rect, path, panes, borders);
            path.pop();
            at += n;
            // In a tiny window there may be no room for all.
            if i + 1 < parts.len() && at < end {
                let rect = if across { Rect { x: at, w: 1, ..area } } else { Rect { y: at, h: 1, ..area } };
                borders.push(Border { rect, upright: across, path: path.clone(), after: i });
                at += 1;
            }
        }
    }

    fn find(&mut self, path: &[usize]) -> Option<&mut Node> {
        match (self, path) {
            (n, []) => Some(n),
            (Node::Split { parts, .. }, [i, rest @ ..]) => parts.get_mut(*i)?.1.find(rest),
            _ => None,
        }
    }

    fn ids(&self, out: &mut Vec<Id>) {
        match self {
            Node::Pane(id) => out.push(*id),
            Node::Split { parts, .. } => parts.iter().for_each(|p| p.1.ids(out)),
        }
    }

    /// Puts `new` after pane `id`, or before it.
    fn split(&mut self, id: Id, new: Id, side: Side) -> bool {
        match self {
            Node::Pane(p) if *p == id => {
                let mut parts = vec![(1.0, Node::Pane(id)), (1.0, Node::Pane(new))];
                if !side.forward() {
                    parts.reverse();
                }
                *self = Node::Split { across: side.across(), parts };
                true
            }
            Node::Pane(_) => false,
            Node::Split { across, parts } => {
                // One more in the same direction is a part of its own, and takes half of its neighbor.
                if *across == side.across() && let Some(i) = parts.iter().position(|p| p.1 == Node::Pane(id)) {
                    parts[i].0 /= 2.0;
                    parts.insert(i + side.forward() as usize, (parts[i].0, Node::Pane(new)));
                    return true;
                }
                parts.iter_mut().any(|p| p.1.split(id, new, side))
            }
        }
    }

    /// None if nothing is left.
    fn without(self, id: Id) -> Option<Node> {
        match self {
            Node::Pane(p) => (p != id).then_some(self),
            Node::Split { across, parts } => {
                let mut left: Vec<(f32, Node)> = vec![];
                let mut spare = 0.0;
                for (w, n) in parts {
                    match n.without(id) {
                        // A split in the same direction as this one is part of it.
                        Some(Node::Split { across: a, parts }) if a == across => {
                            let all = parts.iter().map(|p| p.0).sum::<f32>().max(1e-6);
                            left.extend(parts.into_iter().map(|p| (p.0 / all * w, p.1)));
                        }
                        Some(n) => left.push((w, n)),
                        // Its neighbor gets the room.
                        None => match left.last_mut() {
                            Some(l) => l.0 += w,
                            None => spare = w,
                        },
                    }
                }
                if let Some(f) = left.first_mut() {
                    f.0 += spare;
                }
                if left.len() > 1 { Some(Node::Split { across, parts: left }) } else { left.pop().map(|l| l.1) }
            }
        }
    }

    fn swap(&mut self, a: Id, b: Id) {
        match self {
            Node::Pane(p) => *p = if *p == a { b } else if *p == b { a } else { *p },
            Node::Split { parts, .. } => parts.iter_mut().for_each(|p| p.1.swap(a, b)),
        }
    }

    fn save(&self) -> Value {
        match self {
            Node::Pane(id) => json!(id),
            Node::Split { across, parts } => json!({ "across": across, "parts": parts.iter().map(|p| json!([p.0, p.1.save()])).collect::<Vec<_>>() }),
        }
    }

    fn load(v: &Value) -> Option<Node> {
        if let Some(id) = v.as_u64() {
            return Some(Node::Pane(id));
        }
        let parts = v["parts"].as_array()?.iter().map(|p| Some((p[0].as_f64()? as f32, Node::load(&p[1])?))).collect::<Option<Vec<_>>>()?;
        (parts.len() > 1).then_some(Node::Split { across: v["across"].as_bool()?, parts })
    }
}

impl Tab {
    pub fn new(id: Id) -> Tab {
        Tab { name: None, root: Some(Node::Pane(id)), floats: vec![], active: id, zoomed: false, floating: false }
    }

    /// Those next to each other, then the floating ones from the lowest up.
    pub fn ids(&self) -> Vec<Id> {
        let mut ids = vec![];
        self.root.iter().for_each(|n| n.ids(&mut ids));
        ids.extend(self.floats.iter().map(|f| f.id));
        ids
    }

    pub fn is_floating(&self, id: Id) -> bool {
        self.floats.iter().any(|f| f.id == id)
    }

    fn tiles(&self, area: Rect) -> (Vec<(Id, Rect)>, Vec<Border>) {
        let (mut panes, mut borders) = (vec![], vec![]);
        if let Some(n) = &self.root {
            n.walk(area, &mut vec![], &mut panes, &mut borders);
        }
        (panes, borders)
    }

    fn frame(f: &Float, area: Rect) -> Rect {
        let part = |p: f32, room: usize| (p * room as f32).round().max(0.0) as usize;
        let w = part(f.at[2], area.w).clamp(LEAST.0 + 2, area.w.max(LEAST.0 + 2));
        let h = part(f.at[3], area.h).clamp(LEAST.1 + 2, area.h.max(LEAST.1 + 2));
        let x = part(f.at[0], area.w).min(area.w.saturating_sub(w));
        let y = part(f.at[1], area.h).min(area.h.saturating_sub(h));
        Rect { x: area.x + x, y: area.y + y, w, h }
    }

    /// What is on display, from the bottom up.
    pub fn places(&self, area: Rect) -> Vec<Place> {
        let tile = |(id, rect)| Place { id, rect, frame: None, pinned: false };
        if self.zoomed {
            return vec![tile((self.active, area))];
        }
        let mut out: Vec<Place> = self.tiles(area).0.into_iter().filter(|p| p.1.w > 0 && p.1.h > 0).map(tile).collect();
        for f in self.floats.iter().filter(|f| self.floating || f.pinned) {
            let frame = Self::frame(f, area);
            out.push(Place { id: f.id, rect: frame.inner(), frame: Some(frame), pinned: f.pinned });
        }
        out
    }

    pub fn borders(&self, area: Rect) -> Vec<Border> {
        if self.zoomed { vec![] } else { self.tiles(area).1 }
    }

    /// Next to the active pane, on its longer side unless told. False if there is no room.
    pub fn split(&mut self, new: Id, side: Option<Side>, area: Rect) -> bool {
        let panes = self.tiles(area).0;
        // From a floating pane, the largest of the others makes room.
        let by = if self.is_floating(self.active) { panes.iter().max_by_key(|p| p.1.w * p.1.h) } else { panes.iter().find(|p| p.0 == self.active) };
        let Some((id, r)) = by else {
            if self.root.is_some() {
                return false;
            }
            (self.root, self.active, self.zoomed) = (Some(Node::Pane(new)), new, false);
            return true;
        };
        let side = side.unwrap_or(if r.w > 2 * r.h { Side::Right } else { Side::Down });
        let fits = if side.across() { r.w > 2 * LEAST.0 } else { r.h > 2 * LEAST.1 };
        if !fits || !self.root.as_mut().is_some_and(|n| n.split(*id, new, side)) {
            return false;
        }
        (self.active, self.zoomed, self.floating) = (new, false, self.floating && !self.is_floating(self.active));
        true
    }

    pub fn add_float(&mut self, id: Id) {
        // Each a little further down, so that all can be seen.
        let n = (self.floats.len() % 5) as f32;
        self.floats.push(Float { id, at: [0.2 + n * 0.03, 0.15 + n * 0.05, 0.6, 0.6], pinned: false });
        (self.active, self.floating, self.zoomed) = (id, true, false);
    }

    /// False if it was the last one.
    pub fn remove(&mut self, id: Id) -> bool {
        let before = self.ids();
        self.floats.retain(|f| f.id != id);
        self.root = self.root.take().and_then(|n| n.without(id));
        if self.active == id {
            self.zoomed = false;
            let at = before.iter().position(|i| *i == id).unwrap_or(0);
            let left = self.ids();
            // Of the same kind, if there is one.
            let same = before.len() > left.len() && self.floating && !self.floats.is_empty();
            let next = if same { self.floats.last().map(|f| f.id) } else { left.get(at.saturating_sub(1)).copied() };
            self.active = next.or(left.first().copied()).unwrap_or(0);
        }
        self.floating = !self.floats.is_empty() && (self.floating || self.root.is_none());
        self.root.is_some() || !self.floats.is_empty()
    }

    pub fn activate(&mut self, id: Id) {
        if self.active != id {
            (self.active, self.zoomed) = (id, false);
        }
        if let Some(i) = self.floats.iter().position(|f| f.id == id) {
            let f = self.floats.remove(i);
            self.floating |= !f.pinned;
            self.floats.push(f);
        }
    }

    /// Show floating panes or hide them. False if there are none.
    pub fn toggle_floating(&mut self) -> bool {
        if self.floats.is_empty() {
            return false;
        }
        self.floating = !self.floating || self.root.is_none();
        self.zoomed = false;
        let mut tiles = vec![];
        self.root.iter().for_each(|n| n.ids(&mut tiles));
        self.active = if self.floating { self.floats.last().map(|f| f.id) } else { tiles.first().copied() }.unwrap_or(self.active);
        true
    }

    /// Out of the others into the air, or back.
    pub fn toggle_float(&mut self, id: Id, area: Rect) {
        if self.is_floating(id) {
            let kept = self.clone();
            self.floats.retain(|f| f.id != id);
            if self.active == id {
                self.active = self.tiles(area).0.iter().max_by_key(|p| p.1.w * p.1.h).map_or(id, |p| p.0);
            }
            if !self.split(id, None, area) {
                *self = kept;
            }
        } else {
            self.root = self.root.take().and_then(|n| n.without(id));
            self.add_float(id);
        }
    }

    pub fn toggle_pin(&mut self, id: Id) {
        self.floats.iter_mut().filter(|f| f.id == id).for_each(|f| f.pinned = !f.pinned);
    }

    pub fn is_pinned(&self, id: Id) -> bool {
        self.floats.iter().any(|f| f.id == id && f.pinned)
    }

    /// The pane that is next on that side.
    pub fn neighbor(&self, side: Side, area: Rect) -> Option<Id> {
        let places = if self.zoomed { Tab { zoomed: false, ..self.clone() }.places(area) } else { self.places(area) };
        let me = places.iter().find(|p| p.id == self.active)?;
        let (r, floats) = (me.frame.unwrap_or(me.rect), me.frame.is_some());
        let others = places.iter().filter(|p| p.id != me.id && p.frame.is_some() == floats).map(|p| (p.id, p.frame.unwrap_or(p.rect)));
        let middle = |r: Rect| (2 * r.x + r.w, 2 * r.y + r.h);
        others.filter_map(|(id, o)| {
            let (a, b) = if side.across() { ((r.x, r.w), (o.x, o.w)) } else { ((r.y, r.h), (o.y, o.h)) };
            let gap = if side.forward() { (b.0 + floats as usize).checked_sub(a.0 + if floats { 1 } else { a.1 }) } else { (a.0).checked_sub(b.0 + if floats { 1 } else { b.1 }) }?;
            let (m, n) = (middle(r), middle(o));
            let (p, q, s, t) = if side.across() { (r.y, r.y + r.h, o.y, o.y + o.h) } else { (r.x, r.x + r.w, o.x, o.x + o.w) };
            let aside = if side.across() { m.1.abs_diff(n.1) } else { m.0.abs_diff(n.0) };
            (floats || p < t && s < q).then_some(((gap, aside), id))
        }).min().map(|m| m.1)
    }

    pub fn swap(&mut self, a: Id, b: Id) {
        if let Some(n) = &mut self.root {
            n.swap(a, b);
        }
    }

    /// Move the line to `to`, which is a column or a row.
    pub fn drag(&mut self, b: &Border, to: usize, area: Rect) {
        let Some(from) = self.tiles(area).1.into_iter().find(|n| (&n.path, n.after) == (&b.path, b.after)) else { return };
        let room = self.room(&b.path, area);
        let Some(Node::Split { across, parts }) = self.root.as_mut().and_then(|n| n.find(&b.path)) else { return };
        let mut cells = shares(parts, if *across { room.w } else { room.h });
        let now = if from.upright { from.rect.x } else { from.rect.y };
        let least = if *across { LEAST.0 } else { LEAST.1 };
        let (i, j) = (b.after, b.after + 1);
        let both = cells[i] + cells[j];
        let want = (cells[i] + to).saturating_sub(now);
        cells[i] = want.clamp(least.min(both / 2), both - least.min(both / 2));
        cells[j] = both - cells[i];
        parts.iter_mut().zip(cells).for_each(|(p, c)| p.0 = (c as f32).max(0.1));
    }

    /// The part of the window that a split has.
    fn room(&self, path: &[usize], area: Rect) -> Rect {
        let (mut node, mut area) = (self.root.as_ref(), area);
        for i in path {
            let Some(Node::Split { across, parts }) = node else { break };
            let sizes = shares(parts, if *across { area.w } else { area.h });
            let before = sizes[..*i].iter().sum::<usize>() + i;
            area = if *across { Rect { x: area.x + before, w: sizes[*i], ..area } } else { Rect { y: area.y + before, h: sizes[*i], ..area } };
            node = parts.get(*i).map(|p| &p.1);
        }
        area
    }

    /// Make the active pane larger towards `side`, or smaller if it has no neighbor there.
    pub fn resize(&mut self, side: Side, by: isize, area: Rect) {
        let id = self.active;
        if self.is_floating(id) {
            let d = if side.forward() { by } else { -by };
            return self.stretch_float(id, if side.across() { (d, 0) } else { (0, d) }, area);
        }
        let Some((_, r)) = self.tiles(area).0.into_iter().find(|p| p.0 == id) else { return };
        let borders = self.tiles(area).1;
        let touches = |b: &&Border, far: bool| {
            let (a, z) = if b.upright { ((r.y, r.y + r.h), (b.rect.y, b.rect.y + b.rect.h)) } else { ((r.x, r.x + r.w), (b.rect.x, b.rect.x + b.rect.w)) };
            let at = match (b.upright, far) { (true, true) => r.x + r.w == b.rect.x, (true, false) => b.rect.x + 1 == r.x, (false, true) => r.y + r.h == b.rect.y, _ => b.rect.y + 1 == r.y };
            b.upright == side.across() && at && a.0 < z.1 && z.0 < a.1
        };
        let border = borders.iter().find(|b| touches(b, side.forward())).or_else(|| borders.iter().find(|b| touches(b, !side.forward())));
        if let Some(b) = border {
            let at = if b.upright { b.rect.x } else { b.rect.y } as isize;
            self.drag(b, (at + if side.forward() { by } else { -by }).max(0) as usize, area);
        }
    }

    fn place_float(&mut self, id: Id, r: Rect, area: Rect) {
        let part = |n: usize, room: usize| n as f32 / room.max(1) as f32;
        if let Some(f) = self.floats.iter_mut().find(|f| f.id == id) {
            f.at = [part(r.x - area.x, area.w), part(r.y - area.y, area.h), part(r.w, area.w), part(r.h, area.h)];
        }
    }

    pub fn move_float(&mut self, id: Id, (dx, dy): (isize, isize), area: Rect) {
        let Some(mut r) = self.floats.iter().find(|f| f.id == id).map(|f| Self::frame(f, area)) else { return };
        let go = |from: usize, d: isize, first: usize, room: usize, size: usize| from.saturating_add_signed(d).clamp(first, (first + room).saturating_sub(size).max(first));
        (r.x, r.y) = (go(r.x, dx, area.x, area.w, r.w), go(r.y, dy, area.y, area.h, r.h));
        self.place_float(id, r, area);
    }

    pub fn stretch_float(&mut self, id: Id, (dx, dy): (isize, isize), area: Rect) {
        let Some(mut r) = self.floats.iter().find(|f| f.id == id).map(|f| Self::frame(f, area)) else { return };
        r.w = r.w.saturating_add_signed(dx).clamp(LEAST.0 + 2, (area.x + area.w - r.x).max(LEAST.0 + 2));
        r.h = r.h.saturating_add_signed(dy).clamp(LEAST.1 + 2, (area.y + area.h - r.y).max(LEAST.1 + 2));
        self.place_float(id, r, area);
    }

    pub fn save(&self) -> Value {
        json!({
            "name": self.name, "panes": self.root.as_ref().map(Node::save), "active": self.active, "zoomed": self.zoomed, "floating": self.floating,
            "floats": self.floats.iter().map(|f| json!({ "id": f.id, "at": f.at, "pinned": f.pinned })).collect::<Vec<_>>(),
        })
    }

    pub fn load(v: &Value) -> Option<Tab> {
        let floats = v["floats"].as_array()?.iter().map(|f| {
            let at = f["at"].as_array()?.iter().map(|n| Some(n.as_f64()? as f32)).collect::<Option<Vec<_>>>()?;
            Some(Float { id: f["id"].as_u64()?, at: at.try_into().ok()?, pinned: f["pinned"].as_bool()? })
        }).collect::<Option<Vec<_>>>()?;
        let mut t = Tab {
            name: v["name"].as_str().map(str::to_owned),
            root: if v["panes"].is_null() { None } else { Some(Node::load(&v["panes"])?) },
            floats,
            active: v["active"].as_u64()?,
            zoomed: v["zoomed"].as_bool()?,
            floating: v["floating"].as_bool()?,
        };
        let ids = t.ids();
        let mut once = ids.clone();
        once.sort_unstable();
        once.dedup();
        if ids.is_empty() || once.len() != ids.len() {
            return None;
        }
        if !ids.contains(&t.active) {
            t.active = ids[0];
        }
        Some(t)
    }
}

/// The tabs of a window.
#[derive(Clone, PartialEq, Debug)]
pub struct Layout {
    pub tabs: Vec<Tab>,
    pub at: usize,
}

impl Layout {
    pub fn new(id: Id) -> Layout {
        Layout { tabs: vec![Tab::new(id)], at: 0 }
    }
    pub fn tab(&self) -> &Tab {
        &self.tabs[self.at]
    }
    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.at]
    }
    pub fn ids(&self) -> Vec<Id> {
        self.tabs.iter().flat_map(Tab::ids).collect()
    }
    pub fn add_tab(&mut self, id: Id) {
        self.tabs.insert(self.at + 1, Tab::new(id));
        self.at += 1;
    }
    /// False if that was the last pane of the window.
    pub fn remove(&mut self, id: Id) -> bool {
        let Some(i) = self.tabs.iter().position(|t| t.ids().contains(&id)) else { return true };
        if !self.tabs[i].remove(id) {
            self.tabs.remove(i);
            self.at = (self.at - (i < self.at) as usize).min(self.tabs.len().saturating_sub(1));
        }
        !self.tabs.is_empty()
    }
    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from < self.tabs.len() && to < self.tabs.len() {
            let (active, t) = (self.at == from, self.tabs.remove(from));
            self.tabs.insert(to, t);
            self.at = if active { to } else { self.at - (from < self.at) as usize + (to <= self.at - (from < self.at) as usize) as usize };
        }
    }
    pub fn save(&self) -> Value {
        json!({ "tabs": self.tabs.iter().map(Tab::save).collect::<Vec<_>>(), "at": self.at })
    }
    pub fn load(v: &Value) -> Option<Layout> {
        let tabs = v["tabs"].as_array()?.iter().map(Tab::load).collect::<Option<Vec<_>>>()?;
        let at = v["at"].as_u64()? as usize;
        (at < tabs.len()).then_some(Layout { tabs, at })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 0, y: 1, w: 120, h: 40 };

    fn rects(t: &Tab) -> Vec<(Id, [usize; 4])> {
        t.places(AREA).iter().map(|p| (p.id, [p.rect.x, p.rect.y, p.rect.w, p.rect.h])).collect()
    }

    #[test]
    fn splits_share_the_room() {
        let mut t = Tab::new(1);
        assert_eq!(rects(&t), [(1, [0, 1, 120, 40])]);
        assert!(t.split(2, None, AREA)); // next to it, since it is wide
        assert_eq!(rects(&t), [(1, [0, 1, 60, 40]), (2, [61, 1, 59, 40])]);
        assert!(t.split(3, Some(Side::Down), AREA));
        assert_eq!(rects(&t), [(1, [0, 1, 60, 40]), (2, [61, 1, 59, 20]), (3, [61, 22, 59, 19])]);
        assert_eq!((t.neighbor(Side::Left, AREA), t.neighbor(Side::Up, AREA), t.neighbor(Side::Right, AREA)), (Some(1), Some(2), None));
        t.activate(1);
        assert_eq!(t.neighbor(Side::Right, AREA), Some(2));
        t.zoomed = true;
        assert_eq!(rects(&t), [(1, [0, 1, 120, 40])]);
        assert_eq!(t.neighbor(Side::Right, AREA), Some(2));
        t.zoomed = false;
        // The line between them, by mouse and by key.
        let b = t.borders(AREA).into_iter().find(|b| b.upright).unwrap();
        t.drag(&b, 30, AREA);
        assert_eq!(rects(&t)[0].1, [0, 1, 30, 40]);
        t.resize(Side::Right, 5, AREA);
        assert_eq!(rects(&t)[0].1[2], 35);
        t.activate(3);
        t.resize(Side::Up, 3, AREA);
        assert_eq!(rects(&t)[2].1[3], 22);
        t.drag(&b, 500, AREA);
        assert_eq!(rects(&t)[1].1[2], 8, "a pane keeps a few columns");
        assert!(t.remove(1));
        assert_eq!(rects(&t), [(2, [0, 1, 120, 17]), (3, [0, 19, 120, 22])]);
        assert!(t.remove(3) && t.active == 2 && !t.remove(2));
    }

    #[test]
    fn floats_stay_in_the_window() {
        let mut t = Tab::new(1);
        t.add_float(2);
        assert_eq!(rects(&t)[1], (2, [25, 8, 70, 22]));
        t.move_float(2, (-99, 99), AREA);
        assert_eq!(rects(&t)[1], (2, [1, 18, 70, 22]));
        t.stretch_float(2, (999, -5), AREA);
        assert_eq!(rects(&t)[1], (2, [1, 18, 118, 17]));
        let small = Rect { x: 0, y: 0, w: 20, h: 9 };
        assert_eq!(t.places(small)[1].rect, Rect { x: 1, y: 5, w: 18, h: 2 });
        assert!(t.toggle_floating() && rects(&t).len() == 1 && t.active == 1);
        t.toggle_pin(2);
        assert_eq!(rects(&t).len(), 2, "a pinned one stays");
        t.activate(2);
        t.toggle_float(2, AREA);
        assert_eq!(rects(&t), [(1, [0, 1, 60, 40]), (2, [61, 1, 59, 40])]);
        t.toggle_float(1, AREA);
        assert_eq!((t.is_floating(1), rects(&t)[0]), (true, (2, [0, 1, 120, 40])));
        assert!(t.remove(2) && t.floating && t.active == 1, "never an empty window");
    }

    #[test]
    fn tabs_move() {
        let mut l = Layout::new(1);
        (2..6).for_each(|i| l.add_tab(i));
        let order = |l: &Layout| (l.tabs.iter().map(|t| t.active).collect::<Vec<_>>(), l.tab().active);
        assert_eq!(order(&l), (vec![1, 2, 3, 4, 5], 5));
        l.move_tab(4, 1);
        assert_eq!(order(&l), (vec![1, 5, 2, 3, 4], 5));
        for (a, b) in [(0, 4), (4, 0), (0, 1), (1, 0), (3, 2)] {
            l.move_tab(a, b);
            assert_eq!(l.tab().active, 5, "{a} {b}");
        }
        assert!(l.remove(1) && l.remove(5) && l.tabs.len() == 3);
        assert_eq!(Layout::load(&l.save()), Some(l));
    }

    /// Whatever is done: every pane has a place, none overlap, and all of the window is used.
    #[test]
    fn nothing_overlaps() {
        let mut seed = 5u64;
        let mut random = move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let sides = [Side::Left, Side::Right, Side::Up, Side::Down];
        for _ in 0..200 {
            let (mut t, mut next) = (Tab::new(1), 2);
            for _ in 0..60 {
                let area = Rect { x: 0, y: random(2), w: 10 + random(200), h: 4 + random(60) };
                let ids = t.ids();
                let id = ids[random(ids.len())];
                match random(9) {
                    0..3 => next += t.split(next, [None, Some(sides[random(4)])][random(2)], area) as u64,
                    3 if ids.len() > 1 => assert!(t.remove(id)),
                    4 => t.activate(id),
                    5 => t.resize(sides[random(4)], random(9) as isize, area),
                    6 => if let Some(b) = t.borders(area).first() { t.drag(&b.clone(), random(200), area) },
                    7 => t.toggle_float(id, area),
                    8 => { t.neighbor(sides[random(4)], area).inspect(|n| assert!(ids.contains(n))); }
                    _ => {}
                }
                assert!(t.ids().contains(&t.active));
                let (panes, borders) = t.tiles(area);
                assert_eq!(panes.len() + t.floats.len(), t.ids().len());
                let mut used = vec![0; area.w * area.h];
                for r in panes.iter().map(|p| p.1).chain(borders.iter().map(|b| b.rect)) {
                    (r.y..r.y + r.h).for_each(|y| (r.x..r.x + r.w).for_each(|x| used[(y - area.y) * area.w + x] += 1));
                }
                let crowded = panes.iter().any(|p| p.1.w == 0 || p.1.h == 0);
                assert!(used.iter().all(|n| *n <= 1), "{t:?} {area:?}");
                assert!(t.root.is_none() || crowded || used.iter().all(|n| *n == 1), "{t:?} {area:?}");
                assert_eq!(Tab::load(&t.save()), Some(t.clone()));
            }
        }
    }
}
