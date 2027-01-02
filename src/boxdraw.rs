//! Box drawing, blocks and powerline shapes, drawn to fill the cell exactly so that
//! frames, tables and status bars join up without gaps at any font or size.

/// Arm weights (up, right, down, left) for U+2500..=U+257F: 0 none, 1 light, 2 heavy, 3 double.
/// 0000 marks characters drawn by special cases (dashes, arcs, diagonals).
#[rustfmt::skip]
const ARMS: [u16; 128] = [
    0x0101,0x0202,0x1010,0x2020,0,0,0,0,0,0,0,0,0x0110,0x0210,0x0120,0x0220,
    0x0011,0x0012,0x0021,0x0022,0x1100,0x1200,0x2100,0x2200,0x1001,0x1002,0x2001,0x2002,0x1110,0x1210,0x2110,0x1120,
    0x2120,0x2210,0x1220,0x2220,0x1011,0x1012,0x2011,0x1021,0x2021,0x2012,0x1022,0x2022,0x0111,0x0112,0x0211,0x0212,
    0x0121,0x0122,0x0221,0x0222,0x1101,0x1102,0x1201,0x1202,0x2101,0x2102,0x2201,0x2202,0x1111,0x1112,0x1211,0x1212,
    0x2111,0x1121,0x2121,0x2112,0x2211,0x1122,0x1221,0x2212,0x1222,0x2122,0x2221,0x2222,0,0,0,0,
    0x0303,0x3030,0x0310,0x0130,0x0330,0x0013,0x0031,0x0033,0x1300,0x3100,0x3300,0x1003,0x3001,0x3003,0x1310,0x3130,
    0x3330,0x1013,0x3031,0x3033,0x0313,0x0131,0x0333,0x1303,0x3101,0x3303,0x1313,0x3131,0x3333,0,0,0,
    0,0,0,0,0x0001,0x1000,0x0100,0x0010,0x0002,0x2000,0x0200,0x0020,0x0201,0x1020,0x0102,0x2010,
];

/// Shapes of our own, where no font has any: the ends of a round tab, and what is on the buttons.
pub const LEFT: u32 = 0x10ff00;
pub const RIGHT: u32 = 0x10ff01;
pub const SPLIT_RIGHT: u32 = 0x10ff02;
pub const SPLIT_DOWN: u32 = 0x10ff03;
pub const MENU: u32 = 0x10ff04;

struct Canvas {
    w: i32,
    h: i32,
    px: Vec<u8>,
}

impl Canvas {
    fn rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, v: u8) {
        for y in y0.max(0)..y1.min(self.h) {
            for x in x0.max(0)..x1.min(self.w) {
                self.px[(y * self.w + x) as usize] = v;
            }
        }
    }

    /// Fill from a signed distance (positive inside), antialiased over one pixel.
    fn shade(&mut self, dist: impl Fn(f32, f32) -> f32) {
        for y in 0..self.h {
            for x in 0..self.w {
                let a = (dist(x as f32 + 0.5, y as f32 + 0.5) + 0.5).clamp(0.0, 1.0);
                let p = &mut self.px[(y * self.w + x) as usize];
                *p = (*p).max((a * 255.0).round() as u8);
            }
        }
    }
}

/// Coverage mask of `w * h` for `c`, or None if the font should draw it.
pub fn draw(c: char, w: usize, h: usize, thickness: usize) -> Option<Vec<u8>> {
    let (w, h, t) = (w as i32, h as i32, thickness as i32);
    let mut cv = Canvas { w, h, px: vec![0; (w * h) as usize] };
    let (fw, fh, ft) = (w as f32, h as f32, t as f32);
    // Top-left of a centred line of thickness `t`, and the line's true centre.
    let (lx, ly) = ((w - t) / 2, (h - t) / 2);
    let (cx, cy) = (lx as f32 + ft / 2.0, ly as f32 + ft / 2.0);
    let code = c as u32;
    match code {
        0x2504..=0x250b | 0x254c..=0x254f => {
            let i = code - 0x2504;
            let n = if code >= 0x254c { 2 } else if i < 4 { 3 } else { 4 };
            let heavy = code & 1 == 1;
            let vertical = if code >= 0x254c { code >= 0x254e } else { i & 2 != 0 };
            let th = if heavy { t * 2 } else { t };
            for k in 0..n {
                let span = |len: i32| (len * k / n + 1, (len * (k + 1) / n - 1).max(len * k / n + 2));
                if vertical {
                    let (a, b) = span(h);
                    cv.rect((w - th) / 2, a, (w - th) / 2 + th, b, 255);
                } else {
                    let (a, b) = span(w);
                    cv.rect(a, (h - th) / 2, b, (h - th) / 2 + th, 255);
                }
            }
        }
        0x256d..=0x2570 => {
            let right = matches!(code, 0x256d | 0x2570);
            let down = matches!(code, 0x256d | 0x256e);
            let r = cx.min(cy).min(fw - cx).min(fh - cy);
            // Work in a frame where the arc always joins "right" and "down".
            cv.shade(|x, y| {
                let dx = if right { x - cx } else { cx - x };
                let dy = if down { y - cy } else { cy - y };
                let d = if dx < r && dy < r {
                    ((dx - r).hypot(dy - r) - r).abs()
                } else if dx >= r {
                    dy.abs()
                } else {
                    dx.abs()
                };
                ft / 2.0 - d
            });
        }
        0x2571..=0x2573 => {
            let len = fw.hypot(fh);
            if code != 0x2572 {
                cv.shade(|x, y| ft / 2.0 - ((fw - x) * fh - y * fw).abs() / len);
            }
            if code != 0x2571 {
                cv.shade(|x, y| ft / 2.0 - (x * fh - y * fw).abs() / len);
            }
        }
        0x2500..=0x257f => {
            let a = ARMS[(code - 0x2500) as usize];
            let arms = [a >> 12 & 15, a >> 8 & 15, a >> 4 & 15, a & 15];
            // An arm of thickness `th` from (near) the centre to the edge; `inset` shifts its start.
            let arm = |cv: &mut Canvas, dir: usize, th: i32, back: i32, v: u8| {
                let (x, y) = (lx - (th - t) / 2, ly - (th - t) / 2);
                match dir {
                    0 => cv.rect(x, 0, x + th, ly + t + back, v),
                    1 => cv.rect(lx - back, y, w, y + th, v),
                    2 => cv.rect(x, ly - back, x + th, h, v),
                    _ => cv.rect(0, y, lx + t + back, y + th, v),
                }
            };
            for d in 0..4 {
                if arms[d] == 3 {
                    let corner = arms[(d + 1) % 4] == 3 || arms[(d + 3) % 4] == 3;
                    arm(&mut cv, d, 3 * t, if corner { t } else { 0 }, 255);
                }
            }
            for d in 0..4 {
                if arms[d] == 3 {
                    arm(&mut cv, d, t, 0, 0);
                }
            }
            for d in 0..4 {
                let side = arms[(d + 1) % 4].max(arms[(d + 3) % 4]);
                match arms[d] {
                    1 if side == 3 && arms[(d + 2) % 4] == 0 => arm(&mut cv, d, t, -t, 255),
                    1 => arm(&mut cv, d, t, if side == 2 { t - t / 2 } else { 0 }, 255),
                    2 => arm(&mut cv, d, 2 * t, if side == 2 { t - t / 2 } else { 0 }, 255),
                    _ => {}
                }
            }
        }
        0x2580 => cv.rect(0, 0, w, h / 2, 255),
        0x2581..=0x2588 => cv.rect(0, h - (h * (code as i32 - 0x2580) + 4) / 8, w, h, 255),
        0x2589..=0x258f => cv.rect(0, 0, (w * (0x2590 - code as i32) + 4) / 8, h, 255),
        0x2590 => cv.rect(w / 2, 0, w, h, 255),
        0x2591..=0x2593 => cv.rect(0, 0, w, h, (code - 0x2590) as u8 * 64),
        0x2594 => cv.rect(0, 0, w, (h + 4) / 8, 255),
        0x2595 => cv.rect(w - (w + 4) / 8, 0, w, h, 255),
        0x2596..=0x259f => {
            // Bits: upper-left 1, upper-right 2, lower-left 4, lower-right 8.
            let q = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14][(code - 0x2596) as usize];
            let (mx, my) = (w / 2, h / 2);
            for (bit, r) in [(1, (0, 0, mx, my)), (2, (mx, 0, w, my)), (4, (0, my, mx, h)), (8, (mx, my, w, h))] {
                if q & bit != 0 {
                    cv.rect(r.0, r.1, r.2, r.3, 255);
                }
            }
        }
        0xe0b0..=0xe0b3 => {
            // Distance to the triangle's slanted sides; the flat side is the cell edge.
            let len = (fh / 2.0).hypot(fw);
            let left = code >= 0xe0b2;
            let side = move |x: f32, y: f32| {
                let x = if left { fw - x } else { x };
                (fw * (fh / 2.0 - (y - fh / 2.0).abs()) - x * fh / 2.0) / len
            };
            if code & 1 == 0 {
                cv.shade(side);
            } else {
                cv.shade(|x, y| ft / 2.0 - (side(x, y) - ft / 2.0).abs());
            }
        }
        0xe0b4 | 0xe0b6 => {
            let r = fw.min(fh / 2.0);
            cv.shade(|x, y| {
                let x = if code == 0xe0b6 { fw - x } else { x };
                let (nx, ny) = (x / fw, (y - fh / 2.0) / (fh / 2.0));
                (1.0 - nx.hypot(ny)) * r
            });
        }
        LEFT | RIGHT => {
            // The ends of a tab: round corners and a flat side.
            let r = fw.min(fh * 0.45);
            cv.shade(|x, y| {
                let x = if code == LEFT { x } else { fw - x };
                let (dx, dy) = (r - x, (y - fh / 2.0).abs() - (fh / 2.0 - r));
                if dx > 0.0 && dy > 0.0 { r - dx.hypot(dy) } else { 1.0 }
            });
        }
        SPLIT_RIGHT | SPLIT_DOWN => {
            // A pane, and the new half of it.
            let s = (w.min(h) * 3 / 4).max(5);
            let (x, y) = ((w - s) / 2, (h - s) / 2);
            cv.rect(x, y, x + s, y + s, 255);
            cv.rect(x + t, y + t, x + s - t, y + s - t, 0);
            match code {
                SPLIT_RIGHT => cv.rect(x + s / 2, y, x + s, y + s, 255),
                _ => cv.rect(x, y + s / 2, x + s, y + s, 255),
            }
        }
        MENU => {
            let s = (w.min(h) * 3 / 4).max(5);
            let (x, step) = ((w - s) / 2, (s - t) / 2);
            (0..3).for_each(|i| cv.rect(x, (h - s) / 2 + i * step, x + s, (h - s) / 2 + i * step + t, 255));
        }
        _ => return None,
    }
    Some(cv.px)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edges(c: char) -> [bool; 4] {
        let (w, h) = (10, 21);
        let p = draw(c, w, h, 1).unwrap();
        let on = |x: usize, y: usize| p[y * w + x] > 100;
        [
            (0..w).any(|x| on(x, 0)),
            (0..h).any(|y| on(w - 1, y)),
            (0..w).any(|x| on(x, h - 1)),
            (0..h).any(|y| on(0, y)),
        ]
    }

    #[test]
    fn arms_reach_the_right_edges() {
        for (i, a) in ARMS.iter().enumerate().filter(|(_, a)| **a != 0) {
            let c = char::from_u32(0x2500 + i as u32).unwrap();
            assert_eq!(edges(c), [a >> 12 != 0, a >> 8 & 15 != 0, a >> 4 & 15 != 0, a & 15 != 0], "{c}");
        }
        assert_eq!(edges('╭'), [false, true, true, false]);
        assert_eq!(edges('╯'), [true, false, false, true]);
    }

    #[test]
    fn tabs_have_round_ends() {
        let on = |c: u32, x: usize, y: usize| draw(char::from_u32(c).unwrap(), 9, 19, 1).unwrap()[y * 9 + x] > 128;
        for (c, out, inside) in [(LEFT, 0, 8), (RIGHT, 8, 0)] {
            assert!(!on(c, out, 0) && !on(c, out, 18) && on(c, out, 9), "corners are cut off and the side is flat");
            assert!((0..19).all(|y| on(c, inside, y)), "it joins the middle");
        }
    }

    #[test]
    fn full_block_and_font_glyphs() {
        assert!(draw('█', 9, 19, 1).unwrap().iter().all(|&v| v == 255));
        assert!(draw('A', 9, 19, 1).is_none());
    }
}
