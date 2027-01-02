//! Turns the terminal grid into the GPU's cell array, tracking exactly which rows changed.
use crate::config::dim;
use crate::font::{Fonts, Piece, Tile};
use crate::graphics::{Tag, parse_tag};
use rutty_term::{Color, Listener, Number, Point, Span as Selected, Term, attr};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// glyph slot (16) | colour (1) | underline style (3) | strike (1), fg, bg, line colour.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Cell(pub [u32; 4]);

const COLOR: u32 = 1 << 16;
const UNSET: u32 = u32::MAX;
const ALONE: u32 = u32::MAX;
/// Enough for several full screens of nothing but symbols.
const MAX_JOINED: usize = 1 << 17;

/// What can be part of a ligature: ASCII without letters, digits and spaces.
const SYMBOLS: [bool; 128] = {
    let mut s = [false; 128];
    let mut i = 0;
    while i < 128 {
        s[i] = (i as u8).is_ascii_punctuation();
        i += 1;
    }
    s
};

/// Symbols of one look next to each other.
#[derive(Clone, Copy)]
struct Run {
    from: usize,
    to: usize,
    look: u64,
    style: usize,
}
const NO_RUN: Run = Run { from: 0, to: 0, look: 0, style: 0 };
pub const MASK_SIZE: usize = 2048;
pub const COLOR_SIZE: usize = 1024;

/// Small integer keys only; a multiply is plenty.
#[derive(Default)]
struct Mul(u64);
impl Hasher for Mul {
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 32
    }
    fn write(&mut self, b: &[u8]) {
        b.iter().for_each(|&b| self.write_u32(b as u32));
    }
    fn write_u32(&mut self, v: u32) {
        self.0 = (self.0.rotate_left(5) ^ v as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

pub struct Upload {
    pub color: bool,
    pub slot: u32,
    pub offset: usize,
}

/// A character and its style.
type Letter = (char, usize);

/// Changed columns of a row, `start..end`; empty when `start >= end`.
pub type Span = (u16, u16);
pub const CLEAN: Span = (u16::MAX, 0);

pub fn widen(s: &mut Span, with: Span) {
    *s = (s.0.min(with.0), s.1.max(with.1));
}

/// Glyph cache. Slots are cell-sized; a slot number is `row << 8 | column` in the atlas.
pub struct Atlas {
    ascii: [[u32; 128]; 4],
    map: HashMap<(char, u32), u32, BuildHasherDefault<Mul>>,
    marked: HashMap<(char, u32, Vec<char>), u32>,
    pieces: HashMap<(usize, Vec<Piece>), u32>,
    /// Cells into which slanted letters next to them reach: their own, the left and the right one.
    between: HashMap<[Option<Letter>; 3], u32>,
    over: HashMap<Letter, (bool, bool)>,
    /// For symbols in a row, the glyph of each: `ALONE` if it is as usual.
    joined: HashMap<(usize, Vec<u8>), Box<[u32]>>,
    /// Characters in `joined`.
    kept: usize,
    next: [u32; 2],
    limit: [u32; 2],
    cols: [u32; 2],
    cell: (usize, usize),
    pub uploads: Vec<Upload>,
    pub bytes: Vec<u8>,
    full: bool,
    /// Another number each time it starts over: slots then mean other glyphs.
    pub age: u64,
}

impl Atlas {
    pub fn new(cell: (usize, usize)) -> Self {
        let fit = |s: usize| {
            let (c, r) = ((s / cell.0).min(256), (s / cell.1).min(256));
            (c as u32, (c * r) as u32)
        };
        let ((c0, n0), (c1, n1)) = (fit(MASK_SIZE), fit(COLOR_SIZE));
        Self {
            ascii: [[UNSET; 128]; 4],
            map: HashMap::default(),
            marked: HashMap::new(),
            pieces: HashMap::new(),
            between: HashMap::new(),
            over: HashMap::new(),
            joined: HashMap::new(),
            kept: 0,
            next: [1; 2], // slot 0 means "no glyph"
            limit: [n0, n1],
            cols: [c0.max(1), c1.max(1)],
            cell,
            uploads: vec![],
            bytes: vec![],
            full: false,
            age: 0,
        }
    }

    fn restart(&mut self, cell: (usize, usize)) {
        *self = Atlas { age: self.age + 1, ..Atlas::new(cell) };
    }

    /// For the window's own text, in the regular font or bold.
    pub fn letter(&mut self, fonts: &mut Fonts, c: char, bold: bool, cells: usize) -> u32 {
        if c == ' ' { 0 } else { self.get(fonts, c, bold as usize, cells, None) }
    }

    /// Glyphs of another size.
    pub fn reset(&mut self, cell: (usize, usize)) {
        self.restart(cell);
    }

    #[inline]
    fn get(&mut self, fonts: &mut Fonts, c: char, style: usize, cells: usize, marks: Option<&[char]>) -> u32 {
        if marks.is_none() && (c as usize) < 128 {
            let g = self.ascii[style][c as usize];
            if g != UNSET {
                return g;
            }
        }
        self.get_slow(fonts, c, style, cells, marks)
    }

    fn get_slow(&mut self, fonts: &mut Fonts, c: char, style: usize, cells: usize, marks: Option<&[char]>) -> u32 {
        let key = (style | cells << 2) as u32;
        if let Some(m) = marks {
            let k = (c, key, m.to_vec());
            if let Some(&g) = self.marked.get(&k) {
                return g;
            }
            let g = self.add(fonts.render(c, m, style, cells), cells);
            self.marked.insert(k, g);
            return g;
        }
        if let Some(&g) = self.map.get(&(c, key)) {
            return g;
        }
        let g = self.add(fonts.render(c, &[], style, cells), cells);
        self.map.insert((c, key), g);
        if (c as usize) < 128 {
            self.ascii[style][c as usize] = g;
        }
        g
    }

    fn overhang(&mut self, fonts: &mut Fonts, of: Letter) -> (bool, bool) {
        *self.over.entry(of).or_insert_with(|| fonts.overhang(of.0, of.1))
    }

    fn between(&mut self, fonts: &mut Fonts, key: [Option<Letter>; 3]) -> u32 {
        if let Some(g) = self.between.get(&key) {
            return *g;
        }
        let g = self.add(fonts.render_between(key[0], key[1], key[2]), 1);
        self.between.insert(key, g);
        g
    }

    /// The glyphs for symbols that stand next to each other.
    fn join(&mut self, fonts: &mut Fonts, key: &(usize, Vec<u8>)) -> &[u32] {
        if !self.joined.contains_key(key) {
            if self.kept > MAX_JOINED {
                self.joined.clear();
                self.kept = 0;
            }
            let (style, text) = key;
            let glyphs = fonts.join(text, *style).into_iter().map(|p| {
                let k = (*style, p?);
                Some(self.pieces.get(&k).copied().unwrap_or_else(|| {
                    let g = self.add(fonts.render_pieces(&k.1, *style), 1);
                    self.pieces.insert(k, g);
                    g
                }))
            });
            let glyphs = glyphs.map(|g| g.unwrap_or(ALONE)).collect();
            self.kept += text.len();
            self.joined.insert(key.clone(), glyphs);
        }
        &self.joined[key]
    }

    fn add(&mut self, tile: Tile, cells: usize) -> u32 {
        let (px, color, bpp) = match tile {
            Tile::Blank => return 0,
            Tile::Mask(p) => (p, false, 1),
            Tile::Color(p) => (p, true, 4),
        };
        let k = color as usize;
        let (n, cols) = (cells as u32, self.cols[k]);
        if self.next[k] % cols + n > cols {
            self.next[k] = self.next[k].next_multiple_of(cols); // keep wide glyphs on one row
        }
        if self.next[k] + n > self.limit[k] || n > cols {
            self.full = true;
            return 0;
        }
        let slot = (self.next[k] / cols) << 8 | self.next[k] % cols;
        self.next[k] += n;
        let (w, h) = self.cell;
        let stride = w * cells * bpp;
        for i in 0..cells {
            self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
            self.uploads.push(Upload { color, slot: slot + i as u32, offset: self.bytes.len() });
            for y in 0..h {
                let at = y * stride + i * w * bpp;
                self.bytes.extend_from_slice(&px[at..at + w * bpp]);
            }
        }
        slot | if color { COLOR } else { 0 }
    }
}

/// Text an input method is still composing, shown over the grid. The program does not know of it.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Compose {
    pub text: String,
    /// The part being worked on, in bytes: an empty one is a cursor, None hides it.
    pub at: Option<(usize, usize)>,
    /// Where the program's cursor is on the screen.
    pub row: usize,
    pub col: usize,
}

/// `text` in characters as the grid has them, with their start in bytes and their width.
fn pieces(text: &str) -> Vec<(usize, Vec<char>, usize)> {
    let parts = text.grapheme_indices(true).map(|(at, g)| (at, g.chars().filter(|c| !c.is_control()).collect::<Vec<_>>(), g.width().clamp(1, 2)));
    parts.filter(|(_, g, _)| !g.is_empty()).collect()
}

pub struct Screen {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    /// Bit per frame in flight: that frame's buffer still needs this row.
    pub stale: Vec<u8>,
    /// What the last `update` changed, per row.
    pub spans: Vec<Span>,
    /// Image rows anchored in each row.
    pub tags: Vec<Vec<Tag>>,
    /// Columns with text, in rows that have such: Sixel images are only seen where there is none.
    pub text: Vec<Vec<(u16, u16)>>,
    pub atlas: Atlas,
    line: Vec<Cell>,
    row: Vec<rutty_term::Cell>,
    selection: Option<Selected>,
    /// None while nothing is being composed.
    pub compose: Option<Compose>,
    composed: Option<Compose>,
    /// How lines with errors look, see `Config::errors`, and the one that was jumped to.
    pub errors: Option<[u32; 3]>,
    pub error: Option<Number>,
    told: (Option<[u32; 3]>, Option<Number>),
    /// Something to say at the right end of a row, over what is there.
    pub note: Option<(usize, String)>,
    noted: Option<(usize, String)>,
    bytes: Vec<u8>,
    /// Row and column of the program's cursor: a ligature there shows its characters.
    pub cursor: Option<(usize, usize)>,
    split: Option<(usize, usize)>,
    /// Rows with ligatures.
    joins: Vec<bool>,
    runs: Vec<Run>,
    /// See `lean`.
    letters: Vec<Option<Option<Letter>>>,
    key: (usize, Vec<u8>),
    /// The composing cursor's column.
    pub compose_col: Option<usize>,
    all: bool,
    /// Of the glyphs in `cells`.
    pub age: u64,
}

struct Ctx<'a, L> {
    palette: &'a [u32; 269],
    term: &'a Term<L>,
}

impl<L: Listener> Ctx<'_, L> {
    #[inline]
    fn index(&self, i: usize) -> u32 {
        self.term.color(i).unwrap_or(self.palette[i])
    }
    /// `default` is 256 for the foreground and 257 for the background.
    #[inline]
    fn color(&self, c: Color, faint: bool, default: usize) -> u32 {
        match c {
            // The configuration has its own faint colors for these.
            Color::Named(n) if faint => self.index(if n < 8 { 259 + n as usize } else { n as usize - 8 }),
            Color::Default if faint => self.index(268),
            Color::Default => self.index(default),
            Color::Named(i) => self.index(i as usize),
            Color::Indexed(i) if faint => dim(self.index(i as usize)),
            Color::Indexed(i) => self.index(i as usize),
            Color::Rgb(r, g, b) => {
                let v = (r as u32) << 16 | (g as u32) << 8 | b as u32;
                if faint { dim(v) } else { v }
            }
        }
    }
}

impl Screen {
    pub fn new(cell: (usize, usize)) -> Self {
        Self {
            cols: 0,
            rows: 0,
            cells: vec![],
            stale: vec![],
            spans: vec![],
            tags: vec![],
            text: vec![],
            atlas: Atlas::new(cell),
            line: vec![],
            row: vec![],
            selection: None,
            compose: None,
            composed: None,
            compose_col: None,
            errors: None,
            error: None,
            told: (None, None),
            note: None,
            noted: None,
            bytes: vec![],
            cursor: None,
            split: None,
            joins: vec![],
            runs: vec![],
            letters: vec![],
            key: Default::default(),
            all: true,
            age: 0,
        }
    }

    pub fn reset_glyphs(&mut self, cell: (usize, usize)) {
        self.atlas.restart(cell);
        self.all = true;
    }

    /// `update` with an atlas that several have in common. Call it again for all whose `age` is not the
    /// atlas' afterwards: it was full and has started over.
    pub fn update_in<L: Listener>(&mut self, atlas: &mut Atlas, term: &mut Term<L>, palette: &[u32; 269], fonts: &mut Fonts) -> Option<(usize, usize)> {
        let old = self.age != atlas.age;
        self.all |= old;
        std::mem::swap(&mut self.atlas, atlas);
        let mut changed = self.update(term, palette, fonts);
        std::mem::swap(&mut self.atlas, atlas);
        if old {
            self.spans.fill((0, self.cols as u16));
            self.stale.fill(0xff);
            changed = Some((0, self.rows));
        }
        self.age = atlas.age;
        changed
    }

    /// All of it is new to whoever draws it.
    pub fn forget(&mut self) {
        self.stale.fill(0xff);
    }

    /// Pull changes from the terminal. Returns the changed rows as `first..last+1`.
    pub fn update<L: Listener>(&mut self, term: &mut Term<L>, palette: &[u32; 269], fonts: &mut Fonts) -> Option<(usize, usize)> {
        let (cols, rows) = (term.cols(), term.lines());
        if (cols, rows) != (self.cols, self.rows) {
            (self.cols, self.rows, self.all) = (cols, rows, true);
            self.cells = vec![Cell::default(); cols * rows];
            self.stale = vec![0xff; rows];
            self.tags = vec![vec![]; rows];
            self.text = vec![vec![]; rows];
            self.joins = vec![false; rows];
        }
        self.spans.clear();
        self.spans.resize(rows, CLEAN);
        let selection = term.selected();
        let mut all = std::mem::take(&mut self.all) || selection != self.selection;
        self.selection = selection;

        let mut damaged = [0u64; 16]; // up to 1024 rows
        let mut far = false;
        all |= term.changes(|r| if r < 1024 { damaged[r / 64] |= 1 << (r % 64) } else { far = true });
        all |= far;
        if self.told != (self.errors, self.error) {
            self.told = (self.errors, self.error);
            all = true;
        }
        if self.errors.is_some() && !all {
            // What comes later in a line can make all of it an error.
            for r in (1..rows.min(1024)).rev().filter(|r| term.wrapped(*r as i32 - term.offset() as i32 - 1)) {
                damaged[(r - 1) / 64] |= (damaged[r / 64] >> (r % 64) & 1) << ((r - 1) % 64);
            }
        }
        if self.note != self.noted {
            for r in [&self.note, &self.noted].into_iter().flatten().map(|n| n.0) {
                if r < 1024 { damaged[r / 64] |= 1 << (r % 64) } else { all = true }
            }
            self.noted = self.note.clone();
        }

        if self.cursor != self.split {
            for r in [self.cursor, self.split].into_iter().flatten().map(|c| c.0) {
                if self.joins.get(r) == Some(&true) {
                    if r < 1024 { damaged[r / 64] |= 1 << (r % 64) } else { all = true }
                }
            }
            self.split = self.cursor;
        }
        if self.compose != self.composed {
            for r in [&self.compose, &self.composed].into_iter().flatten().map(|c| c.row) {
                if r < 1024 { damaged[r / 64] |= 1 << (r % 64) } else { all = true }
            }
            self.composed = self.compose.clone();
        }

        let mut changed = self.build(term, palette, fonts, |r| all || r < 1024 && damaged[r / 64] >> (r % 64) & 1 != 0);
        if self.atlas.full {
            // Start the atlas over with just what is on screen now.
            self.reset_glyphs(self.atlas.cell);
            self.all = false;
            self.build(term, palette, fonts, |_| true);
            // Slots were reused, so equal cells may now mean different glyphs: repaint it all.
            self.spans.fill((0, cols as u16));
            self.stale.fill(0xff);
            changed = Some((0, rows));
            self.atlas.full = false;
        }
        changed
    }

    fn build<L: Listener>(
        &mut self,
        term: &Term<L>,
        palette: &[u32; 269],
        fonts: &mut Fonts,
        want: impl Fn(usize) -> bool,
    ) -> Option<(usize, usize)> {
        let ctx = Ctx { palette, term };
        let offset = term.offset() as i32;
        let mut range: Option<(usize, usize)> = None;
        let mut row = std::mem::take(&mut self.row);
        // Neighbors mostly look the same.
        let (mut style, mut shown) = (None, None);
        let (mut fg0, mut bg0, mut f) = (0, 0, 0);
        for r in (0..self.rows).filter(|r| want(*r)) {
            let line = r as i32 - offset;
            term.read(line, &mut row);
            self.line.clear();
            self.tags[r].clear();
            self.runs.clear();
            let mut run = NO_RUN;
            let mut prev = 0;
            let mut slanted = false;
            let error = self.errors.filter(|_| term.is_error(line, &mut self.bytes)).map(|[fg, bg, here]| {
                let first = self.error.map_or(i64::MAX, |n| n as i64 - term.top() as i64);
                let ours = (first..=line as i64).contains(&(line as i64)) && line as i64 - first < 16 && (first as i32..line).all(|l| term.wrapped(l));
                (fg, if ours { here } else { bg })
            });
            if error != shown {
                (style, shown) = (None, error);
            }
            for (c, &cell) in row.iter().enumerate() {
                if style != Some(cell.style_bits()) {
                    style = Some(cell.style_bits());
                    let (a, b, attrs) = term.look(cell);
                    (fg0, bg0, f) = (ctx.color(a, attrs & attr::DIM != 0, 256), ctx.color(b, false, 257), attrs);
                    if let Some((fg, bg)) = error {
                        // What has a color of its own keeps it.
                        fg0 = if a == Color::Default { fg } else { fg0 };
                        bg0 = if b == Color::Default { bg } else { bg0 };
                    }
                    if f & attr::INVERSE != 0 {
                        std::mem::swap(&mut fg0, &mut bg0);
                    }
                }
                let (mut fg, mut bg) = (fg0, bg0);
                if self.selection.is_some_and(|s| s.contains(Point { line, col: c })) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                let mut glyph = if cell.is_spacer() {
                    if prev & 0xffff != 0 { prev + 1 } else { 0 }
                } else {
                    match term.char(cell) {
                        ' ' | '\t' => 0,
                        _ if f & attr::HIDDEN != 0 => 0,
                        text => {
                            let style = (f & attr::BOLD != 0) as usize | ((f & attr::ITALIC != 0) as usize) << 1;
                            let marks = term.cluster(cell).get(1..);
                            slanted |= f & attr::ITALIC != 0;
                            if (text as usize) < 128 && SYMBOLS[text as usize] && marks.is_none() && fonts.joins(style) {
                                let look = cell.style_bits();
                                if run.to == c && run.look == look {
                                    run.to = c + 1;
                                } else {
                                    if run.to - run.from > 1 {
                                        self.runs.push(run);
                                    }
                                    run = Run { from: c, to: c + 1, look, style };
                                }
                            }
                            self.atlas.get(fonts, text, style, 1 + cell.is_wide() as usize, marks)
                        }
                    }
                };
                prev = if cell.is_wide() { glyph } else { 0 };
                let mut deco = fg;
                let mut link = term.link(cell);
                if let Some((uid, row)) = link.and_then(parse_tag) {
                    self.tags[r].push((c as u16, uid, row));
                    link = None;
                }
                if f & (attr::UNDERLINE | attr::STRIKE) != 0 || link.is_some() {
                    // Single, double, curly, dotted, dashed, as in the shader.
                    let style = ((f & attr::UNDERLINE) as u32 >> attr::UNDERLINE.trailing_zeros()).max(link.is_some() as u32);
                    glyph |= style << 17 | ((f & attr::STRIKE != 0) as u32) << 20;
                    deco = term.underline_color(cell).map_or(fg, |c| ctx.color(c, false, 256));
                }
                self.line.push(Cell([glyph, fg, bg, deco]));
            }
            if run.to - run.from > 1 {
                self.runs.push(run);
            }
            let composing = self.compose.as_ref().is_some_and(|c| c.row == r);
            self.joins[r] = false;
            if !self.runs.is_empty() && !composing {
                self.join(r, term, &row, fonts);
            }
            if slanted {
                self.lean(term, &row, fonts);
            }
            if composing {
                self.overlay(&row, ctx.color(Color::Default, false, 256), ctx.color(Color::Default, false, 257), fonts);
            }
            if let Some((_, text)) = self.note.as_ref().filter(|n| n.0 == r)
                && let Some(start) = self.cols.checked_sub(text.chars().count())
            {
                let (fg, bg) = (ctx.color(Color::Default, false, 257), ctx.color(Color::Default, false, 256));
                for (i, c) in text.chars().enumerate() {
                    let glyph = if c == ' ' { 0 } else { self.atlas.get(fonts, c, 0, 1, None) };
                    self.line[start + i] = Cell([glyph, fg, bg, fg]);
                }
                if start > 0 && row.get(start).is_some_and(|c| c.is_spacer()) {
                    self.line[start - 1].0[0] &= !0x1ffff; // half of a wide character
                }
            }
            self.text[r].clear();
            if !self.tags[r].is_empty() {
                for (c, _) in self.line.iter().enumerate().filter(|(_, l)| l.0[0] & 0xffff != 0) {
                    match self.text[r].last_mut() {
                        Some(t) if t.1 == c as u16 => t.1 += 1,
                        _ => self.text[r].push((c as u16, c as u16 + 1)),
                    }
                }
            }
            let old = &mut self.cells[r * self.cols..][..self.cols];
            if let Some(first) = old.iter().zip(&self.line).position(|(a, b)| a != b) {
                let last = old.iter().zip(&self.line).rposition(|(a, b)| a != b).unwrap_or(first);
                widen(&mut self.spans[r], (first as u16, last as u16 + 1));
                old.copy_from_slice(&self.line);
                self.stale[r] = 0xff;
                range = Some(range.map_or((r, r + 1), |(a, _)| (a, r + 1)));
            }
        }
        self.row = row;
        range
    }

    /// Puts the ligatures into `line`.
    fn join<L: Listener>(&mut self, r: usize, term: &Term<L>, row: &[rutty_term::Cell], fonts: &mut Fonts) {
        let cursor = self.cursor.filter(|c| c.0 == r).map(|c| c.1);
        for run in &self.runs {
            self.key.0 = run.style;
            self.key.1.clear();
            self.key.1.extend(row[run.from..run.to].iter().map(|c| term.char(*c) as u8));
            let glyphs = self.atlas.join(fonts, &self.key);
            // Around the cursor, up to the next character that is not part of one.
            let mut whole = 0..0;
            if let Some(c) = cursor.and_then(|c| c.checked_sub(run.from)).filter(|c| *c < glyphs.len()) {
                self.joins[r] |= glyphs[c] != ALONE;
                let from = glyphs[..c].iter().rposition(|g| *g == ALONE).map_or(0, |i| i + 1);
                let to = glyphs[c..].iter().position(|g| *g == ALONE).map_or(glyphs.len(), |i| c + i);
                whole = from..to;
            }
            for (i, g) in glyphs.iter().enumerate().filter(|(i, g)| **g != ALONE && !whole.contains(i)) {
                let cell = &mut self.line[run.from + i].0[0];
                *cell = *cell & !0x1ffff | g;
                self.joins[r] = true;
            }
        }
    }

    /// Slanted letters reach into the cells next to them. Those show that part too, in their own color, or that of
    /// the letter where they are empty.
    fn lean<L: Listener>(&mut self, term: &Term<L>, row: &[rutty_term::Cell], fonts: &mut Fonts) {
        // What is in a cell, if it is a letter as usual: no picture, no part of a ligature or of something wide.
        let mut letters = std::mem::take(&mut self.letters);
        letters.clear();
        for (c, cell) in row.iter().enumerate().take(self.line.len()) {
            let shown = self.line[c].0[0] & 0x1ffff;
            letters.push(if shown == 0 {
                Some(None)
            } else if cell.is_spacer() || cell.is_wide() || shown & COLOR != 0 || term.cluster(*cell).len() > 1 {
                None
            } else {
                let f = term.look(*cell).2;
                let style = (f & attr::BOLD != 0) as usize | ((f & attr::ITALIC != 0) as usize) << 1;
                let text = term.char(*cell);
                (self.atlas.get(fonts, text, style, 1, None) == shown).then_some(Some((text, style)))
            });
        }
        for c in 0..letters.len() {
            let Some(own) = letters[c] else { continue };
            let [_, fg, bg, _] = self.line[c].0;
            let mut reach = |at: Option<usize>, right: bool| {
                let at = at?;
                let of = (*letters.get(at)?)?.filter(|l| l.1 & 2 != 0)?;
                let [_, its, behind, _] = self.line[at].0;
                let over = self.atlas.overhang(fonts, of);
                (behind == bg && (own.is_none() || its == fg) && if right { over.1 } else { over.0 }).then_some((of, its))
            };
            let (left, mut right) = (reach(c.checked_sub(1), true), reach(Some(c + 1), false));
            let Some(color) = left.or(right).map(|l| l.1) else { continue };
            right = right.filter(|r| r.1 == color);
            let g = self.atlas.between(fonts, [own, left.map(|l| l.0), right.map(|r| r.0)]);
            let cell = &mut self.line[c].0;
            (cell[0], cell[1]) = (cell[0] & !0x1ffff | g, color);
        }
        self.letters = letters;
    }

    /// Puts what is being composed into `line`.
    fn overlay(&mut self, row: &[rutty_term::Cell], fg: u32, bg: u32, fonts: &mut Fonts) {
        let Some(c) = &self.compose else { return };
        let cols = self.line.len();
        let parts = pieces(&c.text);
        let total: usize = parts.iter().map(|p| p.2).sum();
        let before = |at: usize| parts.iter().filter(|p| p.0 < at).map(|p| p.2).sum::<usize>();
        let (from, to) = c.at.unwrap_or((usize::MAX, usize::MAX));
        // Room for the cursor behind it. What does not fit moves left, then out of the window.
        let start = c.col.min(cols.saturating_sub(total + 1));
        let cursor = c.at.map_or(total, |_| before(from)).min(total);
        let skip = (start + cursor + 1).saturating_sub(cols);
        let (mut x, mut first, mut end) = (0, None, 0);
        for (at, g, width) in &parts {
            let left = x;
            x += width;
            if left < skip || start + x - skip > cols {
                continue;
            }
            let col = start + left - skip;
            let marks = Some(&g[1..]).filter(|m| !m.is_empty());
            let glyph = if g[0] == ' ' { 0 } else { self.atlas.get(fonts, g[0], 0, *width, marks) };
            let (fg, bg) = if (from..to).contains(at) { (bg, fg) } else { (fg, bg) };
            for i in 0..*width {
                let glyph = if glyph & 0xffff == 0 { 0 } else { glyph + i as u32 };
                self.line[col + i] = Cell([glyph | 1 << 17, fg, bg, fg]);
            }
            first.get_or_insert(col);
            end = col + width;
        }
        // Halves of wide characters that stick out would look broken.
        if let Some(first) = first {
            if first > 0 && row[first].is_spacer() {
                self.line[first - 1].0[0] &= !0x1ffff;
            }
            if end < cols && row[end].is_spacer() {
                self.line[end].0[0] &= !0x1ffff;
            }
        }
        self.compose_col = c.at.map(|_| (start + cursor - skip).min(cols - 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rutty_term::{Parser, Size};

    #[test]
    fn tracks_changes_and_attributes() {
        let mut fonts = Fonts::new("monospace", 16.0).unwrap();
        let mut term = Term::new(Default::default(), Size { cols: 20, lines: 5 }, ());
        let mut parser = Parser::new();
        let palette = std::array::from_fn(|i| i as u32);
        let mut s = Screen::new((fonts.m.w, fonts.m.h));
        assert_eq!(s.update(&mut term, &palette, &mut fonts), Some((0, 5)));
        assert_eq!(s.update(&mut term, &palette, &mut fonts), None);

        parser.advance(&mut term, "\x1b[3;1H\x1b[31;4mA\x1b[0;7mB\x1b[0m漢A".as_bytes());
        assert_eq!(s.update(&mut term, &palette, &mut fonts), Some((2, 3)));
        assert_eq!((s.spans[1], s.spans[2]), (CLEAN, (0, 5)));
        let row = &s.cells[40..60];
        let [a, b, w1, w2, a2] = [row[0].0, row[1].0, row[2].0, row[3].0, row[4].0];
        assert_eq!((a[1], a[2], a[0] >> 17), (1, 257, 1));
        assert_eq!((b[1], b[2]), (257, 256));
        assert_eq!(w2[0], w1[0] + 1);
        assert_eq!(a2[0], a[0] & 0xffff);
        assert_eq!(s.atlas.uploads.len(), 4);
        // Rewriting identical content is not a change.
        parser.advance(&mut term, b"\x1b[3;5HA");
        assert_eq!(s.update(&mut term, &palette, &mut fonts), None);
    }

    #[test]
    fn ligatures_come_and_go() {
        let mut fonts = Fonts::joining(16.0);
        let mut term = Term::new(Default::default(), Size { cols: 12, lines: 3 }, ());
        let palette = std::array::from_fn(|i| i as u32);
        let mut s = Screen::new((fonts.m.w, fonts.m.h));
        let mut parser = Parser::new();
        // Which cells of the first row are not the letter's own glyph.
        let joined = |s: &Screen, text: &str| -> Vec<usize> {
            let own = |i: usize| s.atlas.ascii[0][text.as_bytes()[i] as usize];
            (0..text.len()).filter(|i| text.as_bytes()[*i] != b' ' && s.cells[*i].0[0] & 0x1ffff != own(*i)).collect()
        };
        parser.advance(&mut term, b"a=>b != c\r\n");
        s.update(&mut term, &palette, &mut fonts);
        assert_eq!(joined(&s, "a=>b != c"), [1, 2, 5, 6]);
        // The cursor takes one apart, and only that one.
        s.cursor = Some((0, 2));
        assert_eq!(s.update(&mut term, &palette, &mut fonts), Some((0, 1)));
        assert_eq!((joined(&s, "a=>b != c"), s.spans[0]), (vec![5, 6], (1, 3)));
        s.cursor = Some((0, 3));
        s.update(&mut term, &palette, &mut fonts);
        assert_eq!(joined(&s, "a=>b != c"), [1, 2, 5, 6]);
        // Moving elsewhere draws nothing.
        s.cursor = Some((2, 0));
        s.update(&mut term, &palette, &mut fonts);
        s.cursor = Some((2, 1));
        assert_eq!(s.update(&mut term, &palette, &mut fonts), None);
        // Colors divide them, and an underline stays.
        parser.advance(&mut term, b"\x1b[H\x1b[2K=\x1b[31m>\x1b[4m=>");
        s.update(&mut term, &palette, &mut fonts);
        assert_eq!(joined(&s, "=>=>"), [2, 3]);
        assert_eq!([0, 1, 2, 3].map(|i| s.cells[i].0[0] >> 17), [0, 0, 1, 1]);
        fonts.no_ligatures();
        s.reset_glyphs((fonts.m.w, fonts.m.h));
        s.update(&mut term, &palette, &mut fonts);
        assert!(joined(&s, "=>=>").is_empty());
    }

    #[test]
    fn slanted_letters_reach_over() {
        let mut fonts = Fonts::new("monospace", 16.0).unwrap();
        let mut term = Term::new(Default::default(), Size { cols: 12, lines: 2 }, ());
        let palette = std::array::from_fn(|i| i as u32);
        let mut s = Screen::new((fonts.m.w, fonts.m.h));
        let mut parser = Parser::new();
        // One that reaches to the right, in whatever font this is.
        let c = ('!'..='~').find(|c| fonts.overhang(*c, 2).1).unwrap();
        parser.advance(&mut term, format!("\x1b[3;31m{c}\x1b[0m  \x1b[3m{c}\x1b[41m \x1b[0m {c} {c}").as_bytes());
        s.update(&mut term, &palette, &mut fonts);
        let cell = |s: &Screen, i: usize| (s.cells[i].0[0] & 0x1ffff != 0, s.cells[i].0[1]);
        assert_eq!(cell(&s, 1), (true, 1), "the space after it, in its color");
        assert!(!cell(&s, 4).0, "not over another background");
        assert_eq!([6, 7, 8, 9].map(|i| cell(&s, i).0), [true, false, true, false], "upright ones stay in their cells");
        // It goes away with the letter.
        parser.advance(&mut term, b"\x1b[H ");
        s.update(&mut term, &palette, &mut fonts);
        assert!(!cell(&s, 0).0 && !cell(&s, 1).0);
    }

    #[test]
    fn a_note_leaves_no_trace() {
        let mut fonts = Fonts::new("monospace", 16.0).unwrap();
        let mut term = Term::new(Default::default(), Size { cols: 11, lines: 3 }, ());
        let palette = std::array::from_fn(|i| i as u32);
        let mut s = Screen::new((fonts.m.w, fonts.m.h));
        Parser::new().advance(&mut term, "ab漢漢漢漢x".as_bytes());
        s.update(&mut term, &palette, &mut fonts);
        let before = s.cells.clone();
        s.note = Some((0, " ‹ 2/5 › ".into()));
        assert_eq!(s.update(&mut term, &palette, &mut fonts), Some((0, 1)));
        assert_eq!((0..11).map(|i| (s.cells[i].0[0] & 0xffff != 0) as u8).collect::<Vec<_>>(), [1, 1, 0, 1, 0, 1, 1, 1, 0, 1, 0]);
        s.note = None;
        s.update(&mut term, &palette, &mut fonts);
        assert!(s.cells == before);
    }

    #[test]
    fn errors_stand_out() {
        let mut fonts = Fonts::new("monospace", 16.0).unwrap();
        let mut term = Term::new(Default::default(), Size { cols: 12, lines: 5 }, ());
        let palette = std::array::from_fn(|i| i as u32);
        let mut s = Screen::new((fonts.m.w, fonts.m.h));
        let mut parser = Parser::new();
        s.errors = Some([1000, 1001, 1002]);
        parser.advance(&mut term, b"fine\r\na/long.c:10:");
        s.update(&mut term, &palette, &mut fonts);
        let look = |s: &Screen, r: usize, c: usize| (s.cells[r * 12 + c].0[1], s.cells[r * 12 + c].0[2]);
        assert_eq!(look(&s, 1, 0), (256, 257));
        // The rest comes, and the row above it is part of the same.
        parser.advance(&mut term, b" \x1b[32merror\x1b[0m: no\r\nfine");
        s.update(&mut term, &palette, &mut fonts);
        assert_eq!([look(&s, 0, 0), look(&s, 1, 0), look(&s, 2, 9), look(&s, 3, 0)], [(256, 257), (1000, 1001), (1000, 1001), (256, 257)]);
        assert_eq!(look(&s, 1, 11).1, 1001);
        assert_eq!(look(&s, 2, 2), (2, 1001), "a color of its own");
        s.error = Some(1);
        s.update(&mut term, &palette, &mut fonts);
        assert_eq!([look(&s, 0, 0).1, look(&s, 1, 0).1, look(&s, 2, 0).1, look(&s, 3, 0).1], [257, 1002, 1002, 257]);
        (s.errors, s.error) = (None, None);
        s.update(&mut term, &palette, &mut fonts);
        assert_eq!(look(&s, 1, 0), (256, 257));
    }

    #[test]
    fn full_atlas_recovers() {
        let mut fonts = Fonts::new("monospace", 90.0).unwrap();
        let mut term = Term::new(Default::default(), Size { cols: 40, lines: 4 }, ());
        let mut parser = Parser::new();
        let palette = [0; 269];
        let mut s = Screen::new((fonts.m.w, fonts.m.h));
        for page in 0..8 {
            let text: String = (0..150).filter_map(|i| char::from_u32(0xa1 + page * 150 + i)).collect();
            parser.advance(&mut term, format!("\x1b[2J\x1b[H{text}\x1b[Hxyz").as_bytes());
            s.update(&mut term, &palette, &mut fonts);
            assert!(s.cells[0].0[0] & 0xffff != 0);
            assert!(!s.atlas.full);
        }
    }

    #[test]
    fn composing_covers_the_row_and_leaves_no_trace() {
        let mut fonts = Fonts::new("monospace", 16.0).unwrap();
        let mut term = Term::new(Default::default(), Size { cols: 10, lines: 3 }, ());
        let palette = std::array::from_fn(|i| i as u32);
        let mut s = Screen::new((fonts.m.w, fonts.m.h));
        Parser::new().advance(&mut term, "a漢漢漢bcd\x1b[1;2H".as_bytes());
        s.update(&mut term, &palette, &mut fonts);
        let before = s.cells.clone();
        let mut show = |text: &str, at, col| {
            s.compose = Some(Compose { text: text.into(), at, row: 0, col });
            assert_eq!(s.update(&mut term, &palette, &mut fonts), Some((0, 1)));
            let line = &s.cells[..10];
            let under = (0..10).filter(|i| line[*i].0[0] >> 17 == 1).collect::<Vec<_>>();
            let inverse = (0..10).filter(|i| line[*i].0[2] == 256).collect::<Vec<_>>();
            (under, inverse, s.compose_col, (0..10).map(|i| (line[i].0[0] & 0xffff != 0) as u8).collect::<Vec<_>>())
        };
        // One letter and a wide one, over one and a half: the other half goes.
        assert_eq!(show("x日", Some((4, 4)), 1), (vec![1, 2, 3], vec![], Some(4), vec![1, 1, 1, 1, 0, 1, 1, 1, 1, 1]));
        // From the second half of a wide one on.
        assert_eq!(show("x", None, 2), (vec![2], vec![], None, vec![1, 0, 1, 1, 1, 1, 1, 1, 1, 1]));
        // The part being chosen is inverted.
        assert_eq!(show("日本語", Some((3, 6)), 0).1, [2, 3]);
        // At the edge it moves left, and shows the end of what is longer than the row.
        let (under, _, at, _) = show("日本", Some((6, 6)), 9);
        assert_eq!((under, at), (vec![5, 6, 7, 8], Some(9)));
        let (under, _, at, _) = show("あいうえおかき", Some((21, 21)), 3);
        assert_eq!((under, at), (vec![1, 2, 3, 4, 5, 6, 7, 8], Some(9)));
        let (under, _, at, _) = show("あいうえおかき", Some((0, 0)), 3);
        assert_eq!((under, at), ((0..10).collect(), Some(0)));
        s.compose = None;
        assert_eq!(s.update(&mut term, &palette, &mut fonts), Some((0, 1)));
        assert!(s.cells == before);
    }
}
