//! Font selection and glyph rasterisation. Every glyph becomes one or two cell-sized tiles.
use crate::{boxdraw, fontconfig::Fontconfig};
use skrifa::color::{Brush, ColorPainter, ColorStop, CompositeMode, Extend, Transform as FT};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::TableProvider;
use skrifa::raw::types::BoundingBox;
use skrifa::{GlyphId, MetadataProvider};
use std::collections::HashMap;
use std::sync::Arc;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::shape::ShapeContext;
use swash::text::Codepoint;
use swash::zeno::{Angle, Format, Transform};
use tiny_skia as sk;

/// The bytes of a font file.
pub enum Data {
    Owned(Vec<u8>),
    #[cfg(target_os = "macos")]
    Mapped(memmap2::Mmap),
}

impl Data {
    pub fn open(path: impl AsRef<std::path::Path>) -> std::io::Result<Data> {
        // The emoji alone are 190 MB there. That part of the disk never changes under us.
        #[cfg(target_os = "macos")]
        if path.as_ref().starts_with("/System/Library") {
            // SAFETY: the system volume is read-only.
            return Ok(Data::Mapped(unsafe { memmap2::Mmap::map(&std::fs::File::open(path)?)? }));
        }
        std::fs::read(path).map(Data::Owned)
    }
}

impl std::ops::Deref for Data {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Data::Owned(v) => v,
            #[cfg(target_os = "macos")]
            Data::Mapped(m) => m,
        }
    }
}

#[derive(Clone)]
struct Face {
    data: Arc<Data>,
    path: Arc<str>,
    index: u32,
    /// swash's table offset and cache key; reusing the key keeps its hinting cache warm.
    offset: u32,
    key: swash::CacheKey,
    variations: Vec<(String, f32)>,
    /// Italic was asked for but the font has none: lean the outline.
    skew: bool,
}

impl Face {
    fn swash(&self) -> swash::FontRef<'_> {
        swash::FontRef { data: &self.data, offset: self.offset, key: self.key }
    }
    fn gid(&self, c: char) -> u16 {
        self.swash().charmap().map(c)
    }
}

/// Cell geometry in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub w: usize,
    pub h: usize,
    pub baseline: i32,
    pub line_y: i32,
    pub line_h: i32,
    pub strike_y: i32,
}

/// A rasterised glyph, `cells * w` by `h` pixels.
pub enum Tile {
    Blank,
    Mask(Vec<u8>),
    Color(Vec<u8>), // premultiplied RGBA
}

pub struct Fonts {
    fc: Fontconfig,
    family: String,
    faces: [Face; 4], // regular, bold, italic, bold italic
    fallback: Vec<Face>,
    ctx: ScaleContext,
    shaper: ShapeContext,
    ppem: f32,
    /// Which of `faces` join characters, as `=>` into an arrow.
    joins: [bool; 4],
    /// Left edge and width of the glyphs in ligatures.
    extents: HashMap<(usize, u16), (i32, i32)>,
    pub m: Metrics,
}

/// Degrees.
const LEAN: f32 = 14.0;

/// One glyph of a ligature: which, how many cells to the right it starts, and by how many
/// pixels it is moved from there.
pub type Piece = (u16, i16, [i16; 2]);

fn load(fc: &Fontconfig, known: &[&Face], family: &str, bold: bool, italic: bool, ch: Option<char>, color: Option<bool>) -> Option<Face> {
    let m = fc.find(family, bold, italic, ch, color)?;
    let old = known.iter().find(|f| *f.path == *m.path);
    let data = match old {
        Some(f) => f.data.clone(),
        None => Arc::new(Data::open(&m.path).ok()?),
    };
    let font = swash::FontRef::from_index(&data, m.index as usize)?;
    let tag = |t: swash::Tag| String::from_utf8_lossy(&t.to_be_bytes()).into_owned();
    // Set every axis: swash keeps the previous font's values when given none.
    let mut variations: Vec<_> = font.variations().map(|a| (tag(a.tag()), a.default_value())).collect();
    if let Some(inst) = (m.instance as usize).checked_sub(1).and_then(|i| font.instances().nth(i)) {
        let axes = font.variations().zip(inst.values());
        variations.extend(axes.map(|(a, v)| (tag(a.tag()), v)));
    }
    variations.extend(m.variations); // later settings win
    // fontconfig reports the slant we asked for even when the file is upright.
    let skew = italic && font.attributes().style() == swash::Style::Normal;
    let (offset, key) = (font.offset, font.key);
    Some(Face { data, path: m.path.into(), index: m.index, offset, key, variations, skew })
}

impl Fonts {
    pub fn new(family: &str, ppem: f32) -> Result<Self, String> {
        let fc = Fontconfig::new()?;
        let regular = load(&fc, &[], family, false, false, None, None).ok_or("no usable font found")?;
        let mut faces = vec![regular.clone()];
        for (b, i) in [(true, false), (false, true), (true, true)] {
            let known: Vec<&Face> = faces.iter().collect();
            let f = load(&fc, &known, family, b, i, None, None);
            faces.push(f.unwrap_or_else(|| regular.clone()));
        }
        let mut s = Self {
            fc,
            family: family.into(),
            faces: faces.try_into().ok().unwrap(),
            fallback: vec![],
            ctx: ScaleContext::new(), shaper: ShapeContext::new(),
            ppem,
            joins: [false; 4],
            extents: HashMap::new(),
            m: Metrics { w: 1, h: 1, baseline: 0, line_y: 0, line_h: 1, strike_y: 0 },
        };
        s.find_joins();
        s.set_size(ppem);
        Ok(s)
    }

    fn find_joins(&mut self) {
        self.joins = std::array::from_fn(|i| {
            let mut features = self.faces[i].swash().features();
            features.any(|f| [b"calt", b"liga", b"clig"].iter().any(|t| f.tag() == swash::tag_from_bytes(t)))
        });
    }

    /// With the font in `tests/fonts`, which has ligatures.
    #[cfg(test)]
    pub fn joining(ppem: f32) -> Self {
        let mut s = Self::new("monospace", ppem).unwrap();
        let data = Arc::new(Data::Owned(include_bytes!("../tests/fonts/FiraCode-ASCII.ttf").to_vec()));
        let swash::FontRef { offset, key, .. } = swash::FontRef::from_index(&data, 0).unwrap();
        s.faces.fill(Face { path: "test".into(), index: 0, offset, key, variations: vec![], skew: false, data });
        s.find_joins();
        s.set_size(ppem);
        s
    }

    pub fn no_ligatures(&mut self) {
        self.joins = [false; 4];
    }
    pub fn joins(&self, style: usize) -> bool {
        self.joins[style]
    }

    /// What the font makes of `text`, one ASCII character per cell: for each cell the glyphs that
    /// show in it, or nothing where the character looks as it does alone.
    pub fn join(&mut self, text: &[u8], style: usize) -> Vec<Option<Vec<Piece>>> {
        let mut out = vec![None; text.len()];
        let face = self.faces[style].clone();
        // Cells here are whole pixels, so count in the font's own.
        let advance = self.advance(&face, face.gid('=')).max(1.0);
        let own: Vec<u16> = text.iter().map(|c| face.gid(*c as char)).collect();
        if own.contains(&0) {
            return out;
        }
        let vars = face.variations.iter().map(|(k, v)| (k.as_str(), *v));
        let mut s = self.shaper.builder(face.swash()).script(swash::text::Script::Latin).size(self.ppem).variations(vars).build();
        s.add_str(std::str::from_utf8(text).unwrap_or_default());
        let (mut glyphs, mut x) = (vec![], 0.0);
        s.shape_with(|part| {
            for g in part.glyphs {
                let cell = ((x / advance).round() as usize).min(text.len() - 1);
                glyphs.push((g.id, cell, [g.x.round() as i16, g.y.round() as i16]));
                x += g.advance;
            }
        });
        let mut alone = vec![0; text.len()];
        glyphs.iter().for_each(|g| alone[g.1] += 1);
        let mut parts: Vec<Vec<Piece>> = vec![vec![]; text.len()];
        let mut joined = vec![false; text.len()];
        for &(gid, cell, at) in &glyphs {
            if gid == own[cell] && at == [0; 2] && alone[cell] == 1 {
                parts[cell].push((gid, 0, at));
                continue;
            }
            joined[cell] = true;
            let (left, width) = match self.extents.get(&(style, gid)) {
                Some(e) => *e,
                None => {
                    let e = self.piece(&face, gid).map_or((0, 0), |i| (i.placement.left, i.placement.width as i32));
                    self.extents.insert((style, gid), e);
                    e
                }
            };
            if width == 0 {
                continue;
            }
            let left = left + at[0] as i32;
            let (w, right) = (self.m.w as i32, left + width);
            for c in (left.div_euclid(w)..=(right - 1).div_euclid(w)).map(|d| cell as i32 + d) {
                if let Some(p) = parts.get_mut(c as usize) {
                    p.push((gid, (cell as i32 - c) as i16, at));
                    joined[c as usize] = true;
                }
            }
        }
        // A character that went into another without a glyph of its own.
        alone.iter().enumerate().filter(|(_, n)| **n == 0).for_each(|(c, _)| joined[c] = true);
        for ((o, p), _) in out.iter_mut().zip(parts).zip(joined).filter(|(_, j)| *j) {
            *o = Some(p);
        }
        out
    }

    /// Stretched to the width of a cell, which is rounded, or the parts of a long arrow would not meet.
    fn piece(&mut self, face: &Face, gid: u16) -> Option<swash::scale::image::Image> {
        let stretch = self.m.w as f32 / self.advance(face, face.gid('=')).max(1.0);
        let lean = self.lean(face).unwrap_or(Transform::IDENTITY);
        let vars = face.variations.iter().map(|(k, v)| (k.as_str(), *v));
        let mut scaler = self.ctx.builder(face.swash()).size(self.ppem).hint(true).variations(vars).build();
        Render::new(&[Source::Outline]).format(Format::Alpha).transform(Some(lean.then(&Transform::scale(stretch, 1.0)))).render(&mut scaler, gid)
    }

    /// For a font without italics. Around the middle of the small letters, so that they stay in the middle of their cells.
    fn lean(&self, face: &Face) -> Option<Transform> {
        let middle = face.swash().metrics(&[]).scale(self.ppem).x_height / 2.0;
        face.skew.then(|| Transform::skew(Angle::from_degrees(LEAN), Angle::ZERO).then_translate(-(middle * LEAN.to_radians().tan()).round(), 0.0))
    }

    /// A letter with room for one cell on either side of its own. None for pictures and lines, which end at their cell.
    fn spread(&mut self, c: char, style: usize) -> Option<Vec<u8>> {
        let (w, h) = (self.m.w, self.m.h);
        if c == ' ' || boxdraw::draw(c, w, h, self.m.line_h as usize).is_some() {
            return None;
        }
        let face = self.face_for(c, style, None)?;
        let gid = face.gid(c);
        if colr(&face, gid, w, h).is_some() {
            return None;
        }
        let advance = self.advance(&face, gid);
        let mut buf = vec![0; 3 * w * h];
        self.blit_in(&face, gid, (0.0, 0.0, advance), (w, 3 * w, w as i32), h, &mut buf).is_none().then_some(buf)
    }

    /// Whether a letter reaches into the cell on its left, and on its right.
    pub fn overhang(&mut self, c: char, style: usize) -> (bool, bool) {
        let w = self.m.w;
        let Some(px) = self.spread(c, style) else { return (false, false) };
        // Less than that is not seen.
        let ink = |from: usize| px.chunks_exact(3 * w).any(|row| row[from..from + w].iter().any(|v| *v > 24));
        (ink(0), ink(2 * w))
    }

    /// A cell with its own letter, if any, and what reaches into it from the left and the right one.
    pub fn render_between(&mut self, own: Option<(char, usize)>, left: Option<(char, usize)>, right: Option<(char, usize)>) -> Tile {
        let (w, h) = (self.m.w, self.m.h);
        let mut buf = match own.map(|(c, style)| self.render(c, &[], style, 1)) {
            Some(Tile::Mask(px)) => px,
            Some(color @ Tile::Color(_)) => return color,
            _ => vec![0; w * h],
        };
        for (of, from) in [(left, 2 * w), (right, 0)] {
            let Some(px) = of.and_then(|(c, style)| self.spread(c, style)) else { continue };
            for (to, row) in buf.chunks_exact_mut(w).zip(px.chunks_exact(3 * w)) {
                to.iter_mut().zip(&row[from..from + w]).for_each(|(d, s)| *d = (*d).max(*s));
            }
        }
        if buf.iter().all(|&v| v == 0) { Tile::Blank } else { Tile::Mask(buf) }
    }

    /// One cell of a ligature.
    pub fn render_pieces(&mut self, pieces: &[Piece], style: usize) -> Tile {
        let face = self.faces[style].clone();
        let mut buf = vec![0u8; self.m.w * self.m.h];
        for &(gid, cell, [x, y]) in pieces {
            if let Some(i) = self.piece(&face, gid) {
                self.stamp(&i, cell as i32 * self.m.w as i32 + x as i32, y as i32, self.m.w, self.m.h, &mut buf);
            }
        }
        if buf.iter().all(|&v| v == 0) { Tile::Blank } else { Tile::Mask(buf) }
    }

    pub fn set_size(&mut self, ppem: f32) {
        self.ppem = ppem;
        self.extents.clear();
        let f = &self.faces[0];
        let font = f.swash();
        let m = font.metrics(&[]).scale(ppem);
        let adv = font.glyph_metrics(&[]).scale(ppem).advance_width(f.gid('0'));
        let w = adv.round().max(1.0) as usize;
        let h = (m.ascent + m.descent + m.leading).round().max(1.0) as usize;
        let baseline = (m.ascent + m.leading / 2.0).round() as i32;
        let line_h = (m.stroke_size.round() as i32).max(1);
        let line_y = (baseline - m.underline_offset.round() as i32).clamp(0, h as i32 - line_h);
        let strike_y = baseline - (m.strikeout_offset.round() as i32).max(1);
        self.m = Metrics { w, h, baseline, line_y, line_h, strike_y };
    }

    /// Rasterise `c` plus combining marks into `cells` tiles.
    pub fn render(&mut self, c: char, marks: &[char], style: usize, cells: usize) -> Tile {
        let (w, h) = (self.m.w * cells, self.m.h);
        if let Some(px) = boxdraw::draw(c, w, h, self.m.line_h as usize) {
            return Tile::Mask(px);
        }
        let color = match marks.first() {
            Some('\u{fe0e}') => Some(false),
            _ if marks.contains(&'\u{fe0f}') || cells == 2 && is_emoji(c) => Some(true),
            _ => None,
        };
        let Some(face) = self.face_for(c, style, color) else { return Tile::Blank };
        let mut buf = vec![0u8; w * h];
        if !marks.is_empty() && let Some((glyphs, advance)) = self.shape(&face, c, marks) {
            // An emoji sequence that the font does not know comes back in pieces: show the first.
            if let Some(px) = colr(&face, glyphs[0].0, w, h) {
                return Tile::Color(px);
            }
            for (gid, x, y) in glyphs {
                if let Some(color) = self.blit(&face, gid, (x, y, advance), w, h, &mut buf) {
                    return Tile::Color(color);
                }
            }
            return if buf.iter().all(|&v| v == 0) { Tile::Blank } else { Tile::Mask(buf) };
        }
        let gid = face.gid(c);
        if let Some(px) = colr(&face, gid, w, h) {
            return Tile::Color(px);
        }
        let advance = self.advance(&face, gid);
        if let Some(color) = self.blit(&face, gid, (0.0, 0.0, advance), w, h, &mut buf) {
            return Tile::Color(color);
        }
        for &mark in marks.iter().filter(|m| !matches!(**m, '\u{200b}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}')) {
            if let Some(face) = self.face_for(mark, style, None) {
                let gid = face.gid(mark);
                let advance = self.advance(&face, gid);
                self.blit(&face, gid, (0.0, 0.0, advance), w, h, &mut buf);
            }
        }
        if buf.iter().all(|&v| v == 0) { Tile::Blank } else { Tile::Mask(buf) }
    }

    fn face_for(&mut self, c: char, style: usize, color: Option<bool>) -> Option<Face> {
        if color != Some(true) && self.faces[style].gid(c) != 0 {
            return Some(self.faces[style].clone());
        }
        let is_color = |f: &Face| skrifa::FontRef::from_index(&f.data, f.index)
            .is_ok_and(|r| r.colr().is_ok() || r.cbdt().is_ok() || r.sbix().is_ok());
        if let Some(f) = self.fallback.iter().find(|f| f.gid(c) != 0 && color.is_none_or(|c| is_color(f) == c)) {
            return Some(f.clone());
        }
        let known: Vec<&Face> = self.fallback.iter().chain(&self.faces).collect();
        let family = if color == Some(true) { "emoji" } else { &self.family };
        let f = load(&self.fc, &known, family, style & 1 != 0, style & 2 != 0, Some(c), color)?;
        if f.gid(c) == 0 && color.is_some() {
            // Better with the wrong colors than not at all.
            return self.face_for(c, style, None);
        }
        if f.gid(c) == 0 {
            // Nothing has it: show the primary font's missing-glyph box.
            return Some(self.faces[style].clone());
        }
        self.fallback.push(f.clone());
        Some(f)
    }

    fn advance(&self, face: &Face, gid: u16) -> f32 {
        face.swash().glyph_metrics(&[]).scale(self.ppem).advance_width(gid)
    }

    /// The glyphs for `c` with its marks and where they go, as the font wants it, and their width
    /// together. None if the font lacks one of them.
    fn shape(&mut self, face: &Face, c: char, marks: &[char]) -> Option<(Vec<(u16, f32, f32)>, f32)> {
        let vars = face.variations.iter().map(|(k, v)| (k.as_str(), *v));
        let mut s = self.shaper.builder(face.swash()).script(c.script()).size(self.ppem).variations(vars).build();
        // Only some fonts know the selectors; in the way of a ligature they break it in the others.
        let skip = |m: char| matches!(m, '\u{fe00}'..='\u{fe0f}') && face.gid(m) == 0;
        s.add_str(&String::from_iter([c].into_iter().chain(marks.iter().copied().filter(|m| !skip(*m)))));
        let (mut glyphs, mut x, mut whole) = (vec![], 0.0, true);
        s.shape_with(|part| {
            for g in part.glyphs {
                whole &= g.id != 0;
                glyphs.push((g.id, x + g.x, g.y));
                x += g.advance;
            }
        });
        (whole && !glyphs.is_empty()).then_some((glyphs, x))
    }

    /// Draw an outline into `buf`, or return pixels if the glyph is a colour bitmap. `x` and `y` are
    /// its place in a text of width `adv`.
    fn blit(&mut self, face: &Face, gid: u16, at: (f32, f32, f32), w: usize, h: usize, buf: &mut [u8]) -> Option<Vec<u8>> {
        self.blit_in(face, gid, at, (w, w, 0), h, buf)
    }

    /// `w` is for the glyph, `all` how wide `buf` is, and `start` where in it the glyph's place begins.
    fn blit_in(&mut self, face: &Face, gid: u16, (x, y, adv): (f32, f32, f32), (w, all, start): (usize, usize, i32), h: usize, buf: &mut [u8]) -> Option<Vec<u8>> {
        let font = face.swash();
        let own = self.faces.iter().any(|f| f.path == face.path);
        // Fallback glyphs come from fonts with other proportions: shrink them to fit.
        let fit = if own || adv <= w as f32 * 1.05 { 1.0 } else { w as f32 / adv };
        let vars = face.variations.iter().map(|(k, v)| (k.as_str(), *v));
        let lean = self.lean(face);
        let mut scaler = self.ctx.builder(font).size(self.ppem * fit).hint(true).variations(vars).build();
        let img = Render::new(&[Source::ColorBitmap(StrikeWith::BestFit), Source::Outline])
            .format(Format::Alpha)
            .transform(lean)
            .render(&mut scaler, gid)?;
        let (iw, ih) = (img.placement.width as usize, img.placement.height as usize);
        if iw == 0 || ih == 0 {
            return None;
        }
        if img.content == swash::scale::image::Content::Color {
            let mut src = img.data;
            for p in src.chunks_exact_mut(4) {
                for i in 0..3 {
                    p[i] = (p[i] as u32 * p[3] as u32 / 255) as u8;
                }
            }
            let src = sk::PixmapRef::from_bytes(&src, iw as u32, ih as u32)?;
            let mut dst = sk::Pixmap::new(w as u32, h as u32)?;
            let s = (w as f32 / iw as f32).min(h as f32 / ih as f32);
            let t = sk::Transform::from_scale(s, s)
                .post_translate((w as f32 - iw as f32 * s) / 2.0, (h as f32 - ih as f32 * s) / 2.0);
            let paint = sk::PixmapPaint { quality: sk::FilterQuality::Bilinear, ..Default::default() };
            dst.draw_pixmap(0, 0, src, &paint, t, None);
            return Some(dst.take());
        }
        let center = if own { 0 } else { ((w as f32 - adv * fit) / 2.0).max(0.0) as i32 };
        let (dx, dy) = ((x * fit).round() as i32, (y * fit).round() as i32);
        self.stamp(&img, start + center + dx, dy, all, h, buf);
        None
    }

    /// Adds `img`, moved by `dx` and `dy`, to a picture of `w` by `h`.
    fn stamp(&self, img: &swash::scale::image::Image, dx: i32, dy: i32, w: usize, h: usize, buf: &mut [u8]) {
        let (iw, ih) = (img.placement.width as usize, img.placement.height as usize);
        let (x0, y0) = (img.placement.left + dx, self.m.baseline - img.placement.top - dy);
        for y in 0..ih {
            let ty = y0 + y as i32;
            if ty < 0 || ty >= h as i32 {
                continue;
            }
            for x in 0..iw {
                let tx = x0 + x as i32;
                if tx >= 0 && tx < w as i32 {
                    let d = &mut buf[ty as usize * w + tx as usize];
                    *d = (*d).max(img.data[y * iw + x]);
                }
            }
        }
    }
}

fn is_emoji(c: char) -> bool {
    matches!(c as u32, 0x231a..=0x231b | 0x23e9..=0x23f3 | 0x25fd..=0x25fe | 0x2614..=0x2615 | 0x2648..=0x27bf
        | 0x2b1b..=0x2b1c | 0x2b50 | 0x2b55 | 0x1f000..=0x1faff)
}

// --- COLR colour glyphs -------------------------------------------------------------------

fn colr(face: &Face, gid: u16, w: usize, h: usize) -> Option<Vec<u8>> {
    let font = skrifa::FontRef::from_index(&face.data, face.index).ok()?;
    let gid = GlyphId::from(gid);
    let glyph = font.color_glyphs().get(gid)?;
    let size = skrifa::instance::Size::unscaled();
    let loc = skrifa::instance::LocationRef::default();
    let m = font.metrics(size, loc);
    let adv = font.glyph_metrics(size, loc).advance_width(gid)?;
    let (asc, desc) = (m.ascent, m.descent.abs());
    let s = (w as f32 / adv).min(h as f32 / (asc + desc));
    let base = sk::Transform::from_row(
        s, 0.0, 0.0, -s,
        (w as f32 - adv * s) / 2.0,
        (h as f32 - (asc + desc) * s) / 2.0 + asc * s,
    );
    let mut p = Painter {
        palette: font.color_palettes().get(0)?.colors().iter()
            .map(|c| [c.red, c.green, c.blue, c.alpha]).collect(),
        font,
        transforms: vec![base],
        clips: vec![],
        layers: vec![(sk::Pixmap::new(w as u32, h as u32)?, sk::BlendMode::SourceOver)],
    };
    glyph.paint(loc, &mut p).ok()?;
    Some(p.layers.swap_remove(0).0.take())
}

struct Painter<'a> {
    font: skrifa::FontRef<'a>,
    palette: Vec<[u8; 4]>,
    transforms: Vec<sk::Transform>,
    clips: Vec<sk::Mask>,
    layers: Vec<(sk::Pixmap, sk::BlendMode)>,
}

struct Pen(sk::PathBuilder);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) { self.0.move_to(x, y) }
    fn line_to(&mut self, x: f32, y: f32) { self.0.line_to(x, y) }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) { self.0.quad_to(a, b, x, y) }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) { self.0.cubic_to(a, b, c, d, x, y) }
    fn close(&mut self) { self.0.close() }
}

impl Painter<'_> {
    fn top(&self) -> sk::Transform {
        *self.transforms.last().unwrap()
    }

    fn clip(&mut self, path: Option<sk::Path>) {
        let (w, h) = (self.layers[0].0.width(), self.layers[0].0.height());
        let mut mask = self.clips.last().cloned();
        let t = self.top();
        match (path, &mut mask) {
            (Some(p), Some(m)) => m.intersect_path(&p, sk::FillRule::Winding, true, t),
            (Some(p), None) => {
                let mut m = sk::Mask::new(w, h).unwrap();
                m.fill_path(&p, sk::FillRule::Winding, true, t);
                mask = Some(m);
            }
            (None, _) => mask = sk::Mask::new(w, h), // empty clip: nothing shows
        }
        self.clips.push(mask.unwrap());
    }

    fn color(&self, i: u16, alpha: f32) -> sk::Color {
        // 0xffff means "text foreground"; emoji fonts barely use it, so black will do.
        let [r, g, b, a] = self.palette.get(i as usize).copied().unwrap_or([0, 0, 0, 255]);
        let mut c = sk::Color::from_rgba8(r, g, b, a);
        c.apply_opacity(alpha);
        c
    }

    fn stops(&self, s: &[ColorStop]) -> Vec<sk::GradientStop> {
        s.iter().map(|s| sk::GradientStop::new(s.offset, self.color(s.palette_index, s.alpha))).collect()
    }
}

fn spread(e: Extend) -> sk::SpreadMode {
    match e {
        Extend::Repeat => sk::SpreadMode::Repeat,
        Extend::Reflect => sk::SpreadMode::Reflect,
        _ => sk::SpreadMode::Pad,
    }
}

impl ColorPainter for Painter<'_> {
    fn push_transform(&mut self, t: FT) {
        let m = sk::Transform::from_row(t.xx, t.yx, t.xy, t.yy, t.dx, t.dy);
        self.transforms.push(self.top().pre_concat(m));
    }
    fn pop_transform(&mut self) {
        self.transforms.pop();
    }
    fn push_clip_glyph(&mut self, gid: GlyphId) {
        let mut pen = Pen(sk::PathBuilder::new());
        let set = DrawSettings::unhinted(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default());
        if let Some(g) = self.font.outline_glyphs().get(gid) {
            let _ = g.draw(set, &mut pen);
        }
        self.clip(pen.0.finish());
    }
    fn push_clip_box(&mut self, b: BoundingBox<f32>) {
        let r = sk::Rect::from_ltrb(b.x_min, b.y_min, b.x_max, b.y_max);
        self.clip(r.map(sk::PathBuilder::from_rect));
    }
    fn pop_clip(&mut self) {
        self.clips.pop();
    }
    fn fill(&mut self, brush: Brush<'_>) {
        let t = self.top();
        let pt = |p: skrifa::raw::types::Point<f32>| sk::Point::from_xy(p.x, p.y);
        let shader = match brush {
            Brush::Solid { palette_index, alpha } => Some(sk::Shader::SolidColor(self.color(palette_index, alpha))),
            Brush::LinearGradient { p0, p1, color_stops, extend } => {
                sk::LinearGradient::new(pt(p0), pt(p1), self.stops(color_stops), spread(extend), t)
            }
            Brush::RadialGradient { c0, r0, c1, r1, color_stops, extend } => {
                sk::RadialGradient::new(pt(c0), r0.max(0.0), pt(c1), r1.max(0.0), self.stops(color_stops), spread(extend), t)
            }
            Brush::SweepGradient { c0, start_angle, end_angle, color_stops, extend } => {
                sk::SweepGradient::new(pt(c0), start_angle, end_angle, self.stops(color_stops), spread(extend), t)
            }
        };
        let Some(shader) = shader else { return };
        let paint = sk::Paint { shader, anti_alias: false, ..Default::default() };
        let mask = self.clips.last();
        let px = &mut self.layers.last_mut().unwrap().0;
        let rect = sk::Rect::from_xywh(0.0, 0.0, px.width() as f32, px.height() as f32).unwrap();
        px.fill_rect(rect, &paint, sk::Transform::identity(), mask);
    }
    fn push_layer(&mut self, mode: CompositeMode) {
        use sk::BlendMode as B;
        let mode = match mode {
            CompositeMode::Clear => B::Clear,
            CompositeMode::Src => B::Source,
            CompositeMode::Dest => B::Destination,
            CompositeMode::DestOver => B::DestinationOver,
            CompositeMode::SrcIn => B::SourceIn,
            CompositeMode::DestIn => B::DestinationIn,
            CompositeMode::SrcOut => B::SourceOut,
            CompositeMode::DestOut => B::DestinationOut,
            CompositeMode::SrcAtop => B::SourceAtop,
            CompositeMode::DestAtop => B::DestinationAtop,
            CompositeMode::Xor => B::Xor,
            CompositeMode::Plus => B::Plus,
            CompositeMode::Screen => B::Screen,
            CompositeMode::Overlay => B::Overlay,
            CompositeMode::Darken => B::Darken,
            CompositeMode::Lighten => B::Lighten,
            CompositeMode::ColorDodge => B::ColorDodge,
            CompositeMode::ColorBurn => B::ColorBurn,
            CompositeMode::HardLight => B::HardLight,
            CompositeMode::SoftLight => B::SoftLight,
            CompositeMode::Difference => B::Difference,
            CompositeMode::Exclusion => B::Exclusion,
            CompositeMode::Multiply => B::Multiply,
            CompositeMode::HslHue => B::Hue,
            CompositeMode::HslSaturation => B::Saturation,
            CompositeMode::HslColor => B::Color,
            CompositeMode::HslLuminosity => B::Luminosity,
            _ => B::SourceOver,
        };
        let (w, h) = (self.layers[0].0.width(), self.layers[0].0.height());
        self.layers.push((sk::Pixmap::new(w, h).unwrap(), mode));
    }
    fn pop_layer(&mut self) {
        let (top, blend_mode) = self.layers.pop().unwrap();
        let paint = sk::PixmapPaint { blend_mode, ..Default::default() };
        let mask = self.clips.last();
        let below = &mut self.layers.last_mut().unwrap().0;
        below.draw_pixmap(0, 0, top.as_ref(), &paint, sk::Transform::identity(), mask);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_differ() {
        let mut f = Fonts::new("monospace", 20.0).unwrap();
        let mut ink = |style| match f.render('l', &[], style, 1) {
            Tile::Mask(p) => p,
            _ => panic!(),
        };
        let [r, b, i, bi] = [0, 1, 2, 3].map(&mut ink);
        let sum = |p: &[u8]| p.iter().map(|&v| v as u32).sum::<u32>();
        assert!(sum(&b) > sum(&r) * 11 / 10, "bold should be heavier");
        assert!(r != i && b != bi && i != bi);
        assert!(ink(0) == r, "bold must not leak into later regular glyphs");
    }

    #[test]
    fn slanted_letters_are_whole() {
        for ppem in [13.0, 16.0, 20.0, 33.0] {
            let mut f = Fonts::new("monospace", ppem).unwrap();
            let (w, mut over) = (f.m.w, 0);
            for c in ('!'..='~').chain('À'..='ÿ') {
                let Some(whole) = f.spread(c, 2) else { continue };
                let (left, right) = f.overhang(c, 2);
                over += (left || right) as usize;
                let mut tile = |own, l, r| match f.render_between(own, l, r) { Tile::Mask(p) => p, _ => vec![0; w * whole.len() / w / 3] };
                let me = Some((c, 2));
                // The three cells next to each other are the letter.
                let parts = [tile(None, None, me), tile(me, None, None), tile(None, me, None)];
                for (y, row) in whole.chunks_exact(3 * w).enumerate() {
                    for (i, p) in parts.iter().enumerate() {
                        assert_eq!(row[i * w..][..w], p[y * w..][..w], "{c} at {ppem}, part {i}");
                    }
                }
                assert!(whole.chunks_exact(3 * w).all(|r| r[0] == 0 && r[3 * w - 1] == 0), "{c} at {ppem} is wider than that");
            }
            assert!(over > 0, "none of them reaches over at {ppem}: then this tests nothing");
        }
    }

    #[test]
    fn symbols_join() {
        let mut f = Fonts::joining(20.0);
        assert!(f.joins(0));
        let mut joined = |s: &str| f.join(s.as_bytes(), 0).iter().map(|p| p.is_some() as u8).collect::<Vec<_>>();
        assert_eq!(joined("=>"), [1, 1]);
        assert_eq!(joined("(=>)"), [0, 1, 1, 0]);
        assert_eq!(joined("();,"), [0; 4]);
        assert_eq!(joined("=="), [1, 1]);
        assert_eq!(joined("="), [0]);
        // The parts of a long line meet: every column of it has ink, at the ends of cells too.
        let line = f.join(b"==========", 0);
        for p in line[1..9].iter().map(|p| p.clone().unwrap()) {
            let Tile::Mask(px) = f.render_pieces(&p, 0) else { panic!("part of a line is blank") };
            let w = f.m.w;
            assert!((0..w).all(|x| px.iter().skip(x).step_by(w).any(|v| *v > 100)), "a gap in the line");
        }
    }

    #[test]
    fn renders_text_emoji_and_wide() {
        let mut f = Fonts::new("monospace", 20.0).unwrap();
        assert!(f.m.w > 5 && f.m.h > f.m.w);
        assert!(matches!(f.render('A', &[], 0, 1), Tile::Mask(_)));
        assert!(matches!(f.render(' ', &[], 0, 1), Tile::Blank));
        assert!(matches!(f.render('漢', &[], 0, 2), Tile::Mask(p) if p.len() == f.m.w * 2 * f.m.h));
        let plain = f.render('e', &[], 0, 1);
        let marked = f.render('e', &['\u{301}'], 0, 1);
        assert!(matches!((plain, marked), (Tile::Mask(a), Tile::Mask(b)) if a != b));
        let Tile::Color(p) = f.render('🦀', &[], 0, 2) else { panic!("emoji should be coloured") };
        let red = p.chunks(4).filter(|p| p[3] > 200 && p[0] > p[2]).count();
        assert!(red > 50, "crab should be mostly red/orange, got {red} px");
    }

    #[test]
    fn sequences_are_one_picture() {
        let mut f = Fonts::new("monospace", 20.0).unwrap();
        let mut color = |s: &str| {
            let c: Vec<char> = s.chars().collect();
            match f.render(c[0], &c[1..], 0, 2) {
                Tile::Color(p) => p,
                _ => panic!("{s} should be coloured"),
            }
        };
        for (whole, part) in [("👨‍👩‍👧", "👨"), ("👋🏿", "👋"), ("🇮🇳", "🇮🇹"), ("1️⃣", "2️⃣"), ("🏴‍☠️", "🏴")] {
            assert!(color(whole) != color(part), "{whole} looks like {part}");
        }
        // Without color if any font has it so, as not everywhere; but never nothing.
        let plain = load(&f.fc, &[], "monospace", false, false, Some('❤'), Some(false)).is_some_and(|f| f.gid('❤') != 0);
        match f.render('❤', &['\u{fe0e}'], 0, 1) {
            Tile::Mask(_) => assert!(plain, "a box for a missing character"),
            Tile::Color(_) => assert!(!plain, "asked for without color"),
            Tile::Blank => panic!("nothing at all"),
        }
    }
}
