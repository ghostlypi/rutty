//! Turns the terminal grid into the GPU's cell array, tracking exactly which rows changed.
use crate::config::dim;
use crate::font::{Fonts, Tile};
use crate::graphics::{Tag, parse_tag};
use rutty_term::{Color, Listener, Point, Span as Selected, Term, attr};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// glyph slot (16) | colour (1) | underline style (3) | strike (1), fg, bg, line colour.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Cell(pub [u32; 4]);

const COLOR: u32 = 1 << 16;
const UNSET: u32 = u32::MAX;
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
    next: [u32; 2],
    limit: [u32; 2],
    cols: [u32; 2],
    cell: (usize, usize),
    pub uploads: Vec<Upload>,
    pub bytes: Vec<u8>,
    full: bool,
}

impl Atlas {
    fn new(cell: (usize, usize)) -> Self {
        let fit = |s: usize| {
            let (c, r) = ((s / cell.0).min(256), (s / cell.1).min(256));
            (c as u32, (c * r) as u32)
        };
        let ((c0, n0), (c1, n1)) = (fit(MASK_SIZE), fit(COLOR_SIZE));
        Self {
            ascii: [[UNSET; 128]; 4],
            map: HashMap::default(),
            marked: HashMap::new(),
            next: [1; 2], // slot 0 means "no glyph"
            limit: [n0, n1],
            cols: [c0.max(1), c1.max(1)],
            cell,
            uploads: vec![],
            bytes: vec![],
            full: false,
        }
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
    pub atlas: Atlas,
    line: Vec<Cell>,
    row: Vec<rutty_term::Cell>,
    selection: Option<Selected>,
    all: bool,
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
            atlas: Atlas::new(cell),
            line: vec![],
            row: vec![],
            selection: None,
            all: true,
        }
    }

    pub fn reset_glyphs(&mut self, cell: (usize, usize)) {
        self.atlas = Atlas::new(cell);
        self.all = true;
    }

    /// Pull changes from the terminal. Returns the changed rows as `first..last+1`.
    pub fn update<L: Listener>(&mut self, term: &mut Term<L>, palette: &[u32; 269], fonts: &mut Fonts) -> Option<(usize, usize)> {
        let (cols, rows) = (term.cols(), term.lines());
        if (cols, rows) != (self.cols, self.rows) {
            (self.cols, self.rows, self.all) = (cols, rows, true);
            self.cells = vec![Cell::default(); cols * rows];
            self.stale = vec![0xff; rows];
            self.tags = vec![vec![]; rows];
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
        let mut style = None;
        let (mut fg0, mut bg0, mut f) = (0, 0, 0);
        for r in (0..self.rows).filter(|r| want(*r)) {
            let line = r as i32 - offset;
            term.read(line, &mut row);
            self.line.clear();
            self.tags[r].clear();
            let mut prev = 0;
            for (c, &cell) in row.iter().enumerate() {
                if style != Some(cell.style_bits()) {
                    style = Some(cell.style_bits());
                    let (a, b, attrs) = term.look(cell);
                    (fg0, bg0, f) = (ctx.color(a, attrs & attr::DIM != 0, 256), ctx.color(b, false, 257), attrs);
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
}
