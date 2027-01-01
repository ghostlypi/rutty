//! Puts the panes of a window together in one grid of cells. Not used while there is only one pane: that
//! goes to the GPU as it is.
use crate::graphics::Draw;
use crate::layout::{Place, Rect};
use crate::screen::{CLEAN, Cell, Screen, Span, widen};

#[derive(Default)]
pub struct Canvas {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    /// See `Screen`.
    pub stale: Vec<u8>,
    pub spans: Vec<Span>,
    /// Of the glyphs in `cells`.
    age: u64,
}

/// What is left of `r` with `hole` cut out of it.
fn without(r: Rect, hole: Rect) -> Vec<Rect> {
    let (x0, x1) = (hole.x.max(r.x), (hole.x + hole.w).min(r.x + r.w));
    let (y0, y1) = (hole.y.max(r.y), (hole.y + hole.h).min(r.y + r.h));
    if x0 >= x1 || y0 >= y1 {
        return vec![r];
    }
    let all = [
        Rect { h: y0 - r.y, ..r },
        Rect { y: y0, h: y1 - y0, w: x0 - r.x, ..r },
        Rect { x: x1, y: y0, w: r.x + r.w - x1, h: y1 - y0 },
        Rect { y: y1, h: r.y + r.h - y1, ..r },
    ];
    all.into_iter().filter(|r| r.w > 0 && r.h > 0).collect()
}

/// The parts of each pane that nothing above it covers. `covers` are above all of them.
pub fn visible(places: &[Place], covers: &[Rect]) -> Vec<Vec<Rect>> {
    let above = |i: usize| places[i + 1..].iter().map(|p| p.frame.unwrap_or(p.rect)).chain(covers.iter().copied());
    (0..places.len()).map(|i| above(i).fold(vec![places[i].rect], |left, hole| left.into_iter().flat_map(|r| without(r, hole)).collect())).collect()
}

/// Pictures of a pane, where they are in the window.
pub fn clip(draws: &[Draw], rect: Rect, parts: &[Rect], (w, h): (usize, usize)) -> Vec<Draw> {
    let mut out = vec![];
    for d in draws {
        let at = [d.dst[0] + (rect.x * w) as f32, d.dst[1] + (rect.y * h) as f32];
        for p in parts {
            let (x0, x1) = (at[0].max((p.x * w) as f32), (at[0] + d.dst[2]).min(((p.x + p.w) * w) as f32));
            let (y0, y1) = (at[1].max((p.y * h) as f32), (at[1] + d.dst[3]).min(((p.y + p.h) * h) as f32));
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            let u = |x: f32| d.src[0] + (x - at[0]) / d.dst[2] * (d.src[2] - d.src[0]);
            let v = |y: f32| d.src[1] + (y - at[1]) / d.dst[3] * (d.src[3] - d.src[1]);
            out.push(Draw { dst: [x0, y0, x1 - x0, y1 - y0], src: [u(x0), v(y0), u(x1), v(y1)], ..*d });
        }
    }
    out
}

impl Canvas {
    /// Call before the others. True if all panes must be put again in full.
    pub fn begin(&mut self, cols: usize, rows: usize, age: u64) -> bool {
        self.spans.clear();
        self.spans.resize(rows, CLEAN);
        if (self.cols, self.rows, self.age) == (cols, rows, age) {
            return false;
        }
        (self.cols, self.rows, self.age) = (cols, rows, age);
        self.cells.clear();
        self.cells.resize(cols * rows, Cell::default());
        self.stale = vec![0xff; rows];
        self.spans.fill((0, cols as u16));
        true
    }

    fn write(&mut self, x: usize, y: usize, new: &[Cell]) {
        let old = &mut self.cells[y * self.cols + x..][..new.len()];
        let Some(first) = old.iter().zip(new).position(|(a, b)| a != b) else { return };
        let last = old.iter().zip(new).rposition(|(a, b)| a != b).unwrap_or(first);
        old[first..=last].copy_from_slice(&new[first..=last]);
        widen(&mut self.spans[y], ((x + first) as u16, (x + last) as u16 + 1));
        self.stale[y] = 0xff;
    }

    /// What changed in a pane, or all of it.
    pub fn put(&mut self, s: &Screen, rect: Rect, parts: &[Rect], all: bool) {
        for p in parts {
            for y in p.y..(p.y + p.h).min(self.rows) {
                let row = y - rect.y;
                let changed = if all { (0, s.cols as u16) } else { s.spans.get(row).copied().unwrap_or(CLEAN) };
                let from = (p.x - rect.x).max(changed.0 as usize);
                let to = (p.x + p.w - rect.x).min(changed.1 as usize).min(s.cols);
                if row < s.rows && from < to {
                    let to = to.min(self.cols.saturating_sub(rect.x));
                    if from < to {
                        self.write(rect.x + from, y, &s.cells[row * s.cols..][from..to]);
                    }
                }
            }
        }
    }

    pub fn set(&mut self, x: usize, y: usize, c: Cell) {
        if x < self.cols && y < self.rows {
            self.write(x, y, &[c]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: usize, y: usize, w: usize, h: usize) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn what_is_covered_is_not_seen() {
        let place = |id, r, frame: Option<Rect>| Place { id, rect: r, frame, pinned: false };
        let places = [place(1, rect(0, 0, 10, 10), None), place(2, rect(11, 0, 10, 10), None), place(3, rect(6, 3, 8, 3), Some(rect(5, 2, 10, 5)))];
        let parts = visible(&places, &[rect(0, 9, 21, 1)]);
        // Each cell belongs to one of them, to the frame, to the line between, or to what covers all.
        let mut seen = vec![0; 21 * 10];
        for r in parts.iter().flatten().chain(&[rect(0, 9, 21, 1)]) {
            (r.y..r.y + r.h).for_each(|y| (r.x..r.x + r.w).for_each(|x| seen[y * 21 + x] += 1));
        }
        for (i, n) in seen.iter().enumerate() {
            let (x, y) = (i % 21, i / 21);
            let frame = rect(5, 2, 10, 5).has((x, y)) && !rect(6, 3, 8, 3).has((x, y));
            assert_eq!(*n, !(frame || x == 10 && y < 9 && !rect(5, 2, 10, 5).has((x, y))) as i32, "{x} {y}");
        }
        assert_eq!(parts[2], [rect(6, 3, 8, 3)]);
    }

    #[test]
    fn pictures_are_cut_at_the_edge() {
        let d = Draw { key: 1, dst: [0.0, 0.0, 100.0, 40.0], src: [0.0, 0.0, 1.0, 1.0], z: 0 };
        let c = clip(&[d], rect(2, 1, 5, 5), &[rect(2, 1, 5, 1), rect(2, 2, 2, 4)], (10, 20));
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].dst, c[0].src), ([20.0, 20.0, 50.0, 20.0], [0.0, 0.0, 0.5, 0.5]));
        assert_eq!((c[1].dst, c[1].src), ([20.0, 40.0, 20.0, 20.0], [0.0, 0.5, 0.2, 1.0]));
    }
}
