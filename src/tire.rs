//! The tire from the logo, rolling from pothole to pothole in a corner: output goes on, but is drawn less often.
use crate::graphics::{Draw, Upload};
use tiny_skia as sk;

/// Frames from one pothole to the next, in which the tire turns once.
pub const FRAMES: u32 = 24;
/// The frames are next to and below each other in one picture.
const ACROSS: u32 = 4;
/// No picture of a program's has it.
pub const KEY: u64 = u64::MAX;
/// Its size in rows, and the smallest window it goes into.
pub const ROWS: usize = 3;
const ROOM: (usize, usize) = (30, 8);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Corner {
    TopRight,
    BottomRight,
    TopLeft,
    BottomLeft,
}

impl Corner {
    /// Some(None) for "off".
    pub fn parse(s: &str) -> Option<Option<Corner>> {
        Some(match s {
            "top-right" => Some(Corner::TopRight),
            "bottom-right" => Some(Corner::BottomRight),
            "top-left" => Some(Corner::TopLeft),
            "bottom-left" => Some(Corner::BottomLeft),
            "off" => None,
            _ => return None,
        })
    }
}

/// Width and height in pixels, whole cells.
fn size(cell: (usize, usize)) -> (u32, u32) {
    let h = ROWS * cell.1;
    (((2 * h).div_ceil(cell.0) * cell.0) as u32, h as u32)
}

/// Where a frame goes. None if the window is too small.
pub fn place(frame: u32, corner: Corner, grid: (usize, usize), cell: (usize, usize)) -> Option<Draw> {
    if grid.0 < ROOM.0 || grid.1 < ROOM.1 {
        return None;
    }
    let (w, h) = size(cell);
    let right = (grid.0 * cell.0) as f32 - w as f32;
    let below = (grid.1 * cell.1) as f32 - h as f32;
    let (x, y) = match corner {
        Corner::TopLeft => (0.0, 0.0),
        Corner::TopRight => (right, 0.0),
        Corner::BottomLeft => (0.0, below),
        Corner::BottomRight => (right, below),
    };
    let (i, j) = ((frame % FRAMES % ACROSS) as f32, (frame % FRAMES / ACROSS) as f32);
    let (u, v) = (1.0 / ACROSS as f32, 1.0 / (FRAMES / ACROSS) as f32);
    Some(Draw { key: KEY, dst: [x, y, w as f32, h as f32], src: [i * u, j * v, (i + 1.0) * u, (j + 1.0) * v], z: i32::MAX })
}

/// All frames, on `background`.
pub fn picture(cell: (usize, usize), background: u32) -> Option<Upload> {
    let (w, h) = size(cell);
    let mut sheet = sk::Pixmap::new(w * ACROSS, h * (FRAMES / ACROSS))?;
    for i in 0..FRAMES {
        let frame = frame(i as f32 / FRAMES as f32, (w, h), background)?;
        sheet.draw_pixmap((i % ACROSS * w) as i32, (i / ACROSS * h) as i32, frame.as_ref(), &sk::PixmapPaint::default(), sk::Transform::identity(), None);
    }
    Some(Upload { key: KEY, w: sheet.width(), h: sheet.height(), data: sheet.take() })
}

/// The tire's middle while a pothole is this far ahead of it, as a change in height: into it, and
/// out with a hop.
fn bump(ahead: f32) -> f32 {
    const DEEP: f32 = 0.09;
    match ahead {
        a if a.abs() < HOLE => DEEP * (1.0 - (a / HOLE).powi(2)),
        a if a < 0.0 && a > -HOLE - 0.7 => -0.1 * ((-a - HOLE) / 0.7 * std::f32::consts::PI).sin(),
        _ => 0.0,
    }
}
/// Half of a pothole's width. All lengths are in heights of the picture.
const HOLE: f32 = 0.3;

/// `at`: how far it is from one pothole to the next, 0 to 1.
fn frame(at: f32, (w, h): (u32, u32), background: u32) -> Option<sk::Pixmap> {
    const TAU: f32 = std::f32::consts::TAU;
    const R: f32 = 0.33;
    const GROUND: f32 = 0.84;
    let mut map = sk::Pixmap::new(w, h)?;
    map.fill(sk::Color::from_rgba8((background >> 16) as u8, (background >> 8) as u8, background as u8, 255));
    let wide = w as f32 / h as f32;
    let to_pixels = sk::Transform::from_scale(h as f32, h as f32);
    let mut paint = sk::Paint { anti_alias: true, ..Default::default() };
    paint.set_color_rgba8(0xc0, 0x5f, 0x52, 255);
    let mut line = |path: sk::PathBuilder, width: f32| {
        let stroke = sk::Stroke { width, line_cap: sk::LineCap::Round, line_join: sk::LineJoin::Round, ..Default::default() };
        if let Some(p) = path.finish() {
            map.stroke_path(&p, &paint, &stroke, to_pixels, None);
        }
    };
    let apart = TAU * R; // one turn
    let middle = wide * 0.5;
    let first = middle + apart * (0.5 - at);

    // The road comes from the right.
    let mut road = sk::PathBuilder::new();
    road.move_to(-1.0, GROUND);
    for i in -2..=2 {
        let x = first + i as f32 * apart;
        for (dx, dy) in [(-1.0, 0.0), (-0.85, 0.06), (-0.6, 0.075), (-0.45, 0.125), (-0.15, 0.125), (0.05, 0.095), (0.3, 0.13), (0.55, 0.13), (0.7, 0.08), (0.87, 0.06), (1.0, 0.0)] {
            road.line_to(x + dx * HOLE, GROUND + dy);
        }
    }
    road.line_to(wide + 1.0, GROUND);
    line(road, 0.035);

    let ahead = (-2..=2).map(|i| first + i as f32 * apart - middle).min_by(|a, b| a.abs().total_cmp(&b.abs()))?;
    let y = GROUND - 0.02 - R + bump(ahead);
    // Two sides of it, as in the logo.
    for (dx, rx, width) in [(0.07, 0.3, 0.03), (0.0, 0.3, 0.045)] {
        let mut side = sk::PathBuilder::new();
        side.push_oval(sk::Rect::from_ltrb(middle + dx - rx, y - R, middle + dx + rx, y + R)?);
        line(side, width);
    }
    // What shows that it turns.
    for i in 0..5 {
        let (sin, cos) = (TAU * (at + i as f32 / 5.0)).sin_cos();
        let mut mark = sk::PathBuilder::new();
        mark.move_to(middle + cos * 0.3 * 0.62, y + sin * R * 0.62);
        mark.line_to(middle + cos * 0.3 * 0.8, y + sin * R * 0.8);
        line(mark, 0.035);
    }
    // A stone flies off behind.
    let gone = (-ahead - HOLE * 0.6) / 0.75;
    if (0.0..1.0).contains(&gone) {
        let (x, y) = (middle - 0.3 - gone * 0.6, GROUND - 0.08 - 0.28 * (gone * std::f32::consts::PI * 0.9).sin());
        let mut stone = sk::PathBuilder::new();
        for (i, (dx, dy)) in [(-0.05, 0.0), (-0.025, -0.035), (0.03, -0.025), (0.05, 0.01), (0.02, 0.035), (-0.03, 0.03)].into_iter().enumerate() {
            if i == 0 { stone.move_to(x + dx, y + dy) } else { stone.line_to(x + dx, y + dy) }
        }
        stone.close();
        line(stone, 0.025);
    }
    Some(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolls_in_a_circle_without_a_jump() {
        let p = picture((9, 20), 0x102030).unwrap();
        assert_eq!((p.w, p.h, p.data.len()), (126 * ACROSS, 60 * 6, (126 * 4 * 360 * 4) as usize));
        assert_eq!(p.data[..4], [0x10, 0x20, 0x30, 255]);
        let pixels = |at| frame(at, (126, 60), 0).unwrap().take();
        let apart = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>();
        let n = FRAMES as f32;
        let steps: Vec<u64> = (0..FRAMES).map(|i| apart(&pixels(i as f32 / n), &pixels((i + 1) as f32 / n))).collect();
        assert!(steps.iter().all(|s| *s > 0), "something moves in every frame");
        assert!(apart(&pixels(0.0), &pixels(1.0)) * 20 < steps[0], "the last frame leads to the first");
        assert_eq!((bump(0.0) > 0.0, bump(-0.6) < 0.0, bump(0.9)), (true, true, 0.0));
    }

    #[test]
    fn sits_in_its_corner() {
        let at = |c, grid| place(25, c, grid, (9, 20)).map(|d| (d.dst, d.src[0], d.src[1]));
        assert_eq!(at(Corner::TopRight, (100, 30)), Some(([774.0, 0.0, 126.0, 60.0], 0.25, 0.0)));
        assert_eq!(at(Corner::BottomLeft, (100, 30)).unwrap().0, [0.0, 540.0, 126.0, 60.0]);
        assert_eq!(at(Corner::TopLeft, (29, 30)), None);
        assert_eq!((Corner::parse("off"), Corner::parse("middle")), (Some(None), None));
    }
}
