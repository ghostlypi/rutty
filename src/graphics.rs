//! Images: the Kitty graphics protocol, and Sixel.
//!
//! The terminal library drops these sequences, so `Filter` takes them out of the byte stream
//! before it. What must happen at an exact point in the stream (synchronized updates delay
//! parsing) is put back as a private marker the library reports to us when it gets there.
//!
//! On the normal screen every row of an image is anchored to a real cell through a private
//! hyperlink. Scrolling, reflow and erasing then treat images like text. On the alternate
//! screen images stay where they were put until deleted, which is what multiplexers expect.
//!
//! Sixel images are like text everywhere: whatever is written over them replaces them there.
use crate::flow::Flow;
use crate::sixel;
use rutty_term::save::{In, Out};
use base64::Engine;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, STANDARD};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{self, ErrorKind, Read};
use std::sync::{Arc, Mutex};

const B64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);
const MAX_SIDE: u32 = 10_000;
const MAX_BYTES: usize = 256 << 20; // one image, and one transmission
const QUOTA: usize = 512 << 20; // all images
/// All Sixel images. Programs never say when they are done with one.
const SIXEL_QUOTA: usize = 128 << 20;
/// Look for unused ones after this much.
const FRESH: usize = 24 << 20;
pub const TAG: &str = "rutty-image:";

pub type Shared = Arc<Mutex<Graphics>>;

struct Image {
    key: u64,
    number: u32,
    w: u32,
    h: u32,
    /// No id was given, so nobody can delete it, and nothing in it is see-through.
    replaceable: bool,
    sixel: bool,
    /// Premultiplied RGBA until the GPU takes it.
    data: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
struct Placement {
    image: u32,
    id: u32,
    src: [u32; 4],
    /// Drawn size and offset in the first cell, in pixels.
    size: [u32; 2],
    offset: [u32; 2],
    rows: u32,
    z: i32,
    /// Line and column on the alternate screen; None when anchored to cells.
    at: Option<(i32, i32)>,
    /// Text hides it, as for Sixel.
    under_text: bool,
    /// It came on the alternate screen.
    alternate: bool,
}

enum Op {
    Place(Placement),
    Delete(Command),
    ClearAlternate,
}

/// One textured rectangle, in pixels from the grid's corner, with texture coordinates.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Draw {
    pub key: u64,
    pub dst: [f32; 4],
    pub src: [f32; 4],
    pub z: i32,
}

/// An anchored image row found in the grid: column, placement, image row.
pub type Tag = (u16, u64, u32);

pub struct Upload {
    pub key: u64,
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

pub struct Graphics {
    images: HashMap<u32, Image>,
    order: VecDeque<u32>, // oldest first, for the quota
    placements: HashMap<u64, Placement>,
    ops: HashMap<u64, Op>,
    awaiting: Option<u64>,
    serial: u64,
    secret: String,
    pub cell: (u32, u32),
    pub background: [u8; 3],
    /// Bytes of Sixel images since the last `drop_unused`.
    fresh: usize,
    /// GPU textures no longer needed.
    pub freed: Vec<u64>,
}

/// The GPU has the pictures of all panes, so no two may have the same.
fn key() -> u64 {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    LAST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

impl Graphics {
    pub fn new() -> Shared {
        use std::hash::{BuildHasher, Hasher};
        // Programs must not be able to forge markers.
        let secret = std::hash::RandomState::new().build_hasher().finish();
        Arc::new(Mutex::new(Graphics {
            images: HashMap::new(),
            order: VecDeque::new(),
            placements: HashMap::new(),
            ops: HashMap::new(),
            awaiting: None,
            serial: 1,
            secret: format!("{secret:016x}"),
            cell: (10, 20),
            background: [0; 3],
            fresh: 0,
            freed: vec![],
        }))
    }

    /// Write it down. Images that the GPU has are missing, unless they were put back with `keep`.
    pub fn save(&self, o: &mut Out) {
        o.num(self.cell.0);
        o.num(self.cell.1);
        o.num(self.serial);
        let images: Vec<_> = self.order.iter().filter_map(|id| Some((id, self.images.get(id)?))).filter(|i| i.1.data.is_some()).collect();
        o.num(images.len());
        for (id, i) in &images {
            for n in [**id, i.number, i.w, i.h, i.replaceable as u32 | (i.sixel as u32) << 1] {
                o.num(n);
            }
            o.bytes(i.data.as_deref().unwrap_or_default());
        }
        let kept: HashSet<u32> = images.iter().map(|i| *i.0).collect();
        let placed: Vec<_> = self.placements.iter().filter(|p| kept.contains(&p.1.image)).collect();
        o.num(placed.len());
        for (uid, p) in placed {
            o.num(*uid);
            for n in [p.image, p.id, p.src[0], p.src[1], p.src[2], p.src[3], p.size[0], p.size[1], p.offset[0], p.offset[1], p.rows, p.z as u32] {
                o.num(n);
            }
            o.maybe(p.at, |o, (l, c)| {
                o.num(l as u32);
                o.num(c as u32);
            });
            o.num(p.under_text as u64 | (p.alternate as u64) << 1);
        }
    }

    pub fn load(&mut self, i: &mut In) -> Option<()> {
        self.cell = (i.num()? as u32, i.num()? as u32);
        self.serial = i.num()?;
        for _ in 0..i.num()? {
            let id = i.num()? as u32;
            let (number, w, h, flags) = (i.num()? as u32, i.num()? as u32, i.num()? as u32, i.num()?);
            let data = i.bytes()?.to_vec();
            if data.len() as u64 == w as u64 * h as u64 * 4 {
                self.images.insert(id, Image { key: key(), number, w, h, replaceable: flags & 1 != 0, sixel: flags & 2 != 0, data: Some(data) });
                self.order.push_back(id);
            }
        }
        for _ in 0..i.num()? {
            let uid = i.num()?;
            let mut n = [0; 12];
            for n in &mut n {
                *n = i.num()? as u32;
            }
            let at = i.maybe(|i| Some((i.num()? as u32 as i32, i.num()? as u32 as i32)))?;
            let flags = i.num()?;
            let [image, id, a, b, c, d, w, h, x, y, rows, z] = n;
            self.placements.insert(uid, Placement { image, id, src: [a, b, c, d], size: [w, h], offset: [x, y], rows, z: z as i32, at, under_text: flags & 1 != 0, alternate: flags & 2 != 0 });
        }
        Some(())
    }

    /// All that the GPU may have.
    pub fn keys(&self) -> Vec<u64> {
        self.images.values().map(|i| i.key).collect()
    }

    /// The GPU's pictures that are in use.
    pub fn taken(&self) -> Vec<u64> {
        let used: HashSet<u32> = self.placements.values().map(|p| p.image).collect();
        self.images.iter().filter(|i| i.1.data.is_none() && used.contains(i.0)).map(|i| i.1.key).collect()
    }

    /// Take one back from there.
    pub fn keep(&mut self, key: u64, data: Vec<u8>) {
        self.images.values_mut().filter(|i| i.key == key && i.w as usize * i.h as usize * 4 == data.len()).for_each(|i| i.data = Some(data.clone()));
    }

    fn next(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    fn queue(&mut self, op: Op, out: &mut Vec<u8>) {
        let n = self.next();
        let cursor = matches!(op, Op::Place(_));
        self.ops.insert(n, op);
        let mark = STANDARD.encode(format!("{}{n}", self.secret));
        out.extend_from_slice(format!("\x1b]52;c;{mark}\x07").as_bytes());
        if cursor {
            out.extend_from_slice(b"\x1b[6n");
        }
    }

    /// A clipboard request from the terminal: ours if it carries the secret.
    pub fn marker(&mut self, text: &str) -> bool {
        let Some(n) = text.strip_prefix(&self.secret) else { return false };
        let Ok(n) = n.parse() else { return true };
        match self.ops.get(&n) {
            Some(Op::Place(_)) => self.awaiting = Some(n),
            Some(_) => match self.ops.remove(&n) {
                Some(Op::Delete(c)) => self.delete(&c),
                _ => {
                    self.placements.retain(|_, p| p.at.is_none());
                    let gone = self.placements.values().filter(|p| p.under_text && p.alternate).map(|p| p.image);
                    gone.collect::<Vec<_>>().into_iter().for_each(|i| self.drop_image(i));
                }
            },
            None => {}
        }
        true
    }

    /// The cursor report we asked for right after a placement marker.
    pub fn cursor_report(&mut self, text: &str) -> bool {
        let Some(n) = self.awaiting.take() else { return false };
        let pos = text.strip_prefix("\x1b[").and_then(|t| t.strip_suffix('R')).and_then(|t| t.split_once(';'));
        if let (Some((l, c)), Some(Op::Place(mut p))) = (pos, self.ops.remove(&n)) {
            p.at = Some((l.parse().unwrap_or(1) - 1, c.parse().unwrap_or(1) - 1));
            self.placements.retain(|_, q| !(p.id != 0 && q.id == p.id && q.image == p.image));
            // Players that send frames without ids would pile them up in the same spot.
            let replaceable = |i: u32| self.images.get(&i).is_some_and(|i| i.replaceable);
            if replaceable(p.image) {
                let spot = |p: &Placement| (p.at, p.size, p.offset, p.z);
                let hidden = self.placements.values().filter(|q| replaceable(q.image) && spot(q) == spot(&p));
                let hidden: Vec<u32> = hidden.map(|q| q.image).filter(|i| *i != p.image).collect();
                hidden.into_iter().for_each(|i| self.drop_image(i));
            }
            let uid = self.next();
            self.placements.insert(uid, p);
        }
        true
    }

    fn drop_image(&mut self, id: u32) {
        if let Some(i) = self.images.remove(&id) {
            self.freed.push(i.key);
            self.order.retain(|o| *o != id);
            self.placements.retain(|_, p| p.image != id);
        }
    }

    fn delete(&mut self, c: &Command) {
        let id = if c.number != 0 { self.by_number(c.number) } else { c.id };
        match c.what.to_ascii_lowercase() {
            b'a' => {
                let used: Vec<u32> = self.placements.values().map(|p| p.image).collect();
                self.placements.clear();
                if c.what == b'A' {
                    used.into_iter().for_each(|i| self.drop_image(i));
                }
            }
            b'i' | b'n' => {
                self.placements.retain(|_, p| !(p.image == id && (c.placement == 0 || p.id == c.placement)));
                if c.what.is_ascii_uppercase() && !self.placements.values().any(|p| p.image == id) {
                    self.drop_image(id);
                }
            }
            _ => {}
        }
    }

    fn by_number(&self, n: u32) -> u32 {
        let newest = self.images.iter().filter(|(_, i)| i.number == n).max_by_key(|(_, i)| i.key);
        newest.map_or(0, |(id, _)| *id)
    }

    fn free_id(&self) -> u32 {
        // Ids we hand out count down from the top, away from ones programs pick.
        (0..u32::MAX).rev().find(|i| !self.images.contains_key(i)).unwrap_or(1)
    }

    fn store(&mut self, id: u32, number: u32, replaceable: bool, (w, h, data): (u32, u32, Vec<u8>), out: &mut Vec<u8>) {
        if let Some(old) = self.images.remove(&id) {
            // New contents for an image on screen: keep showing the old one until the terminal
            // gets to this point, or video would flicker.
            let ghost = self.free_id();
            self.images.insert(ghost, old);
            self.order.iter_mut().filter(|o| **o == id).for_each(|o| *o = ghost);
            self.placements.values_mut().filter(|p| p.image == id).for_each(|p| p.image = ghost);
            // Commands still on their way to the terminal meant the old contents too.
            for op in self.ops.values_mut() {
                match op {
                    Op::Place(p) if p.image == id => p.image = ghost,
                    Op::Delete(c) if c.id == id => c.id = ghost,
                    _ => {}
                }
            }
            self.queue(Op::Delete(Command { what: b'I', id: ghost, ..Default::default() }), out);
        }
        let replaceable = replaceable && data.chunks_exact(4).all(|p| p[3] == 255);
        let size = |i: &Image| i.w as usize * i.h as usize * 4;
        let mut total = data.len() + self.images.values().map(size).sum::<usize>();
        while total > QUOTA {
            let Some(&old) = self.order.front() else { break };
            total -= self.images.get(&old).map_or(0, size);
            self.drop_image(old);
        }
        let key = key();
        self.images.insert(id, Image { key, number, w, h, replaceable, sixel: false, data: Some(data) });
        self.order.push_back(id);
    }

    /// So much came since the last look that it is time to `drop_unused`.
    pub fn crowded(&self) -> bool {
        self.fresh > FRESH
    }

    /// Forgets the Sixel images that are in the text no more, or a video would fill the memory.
    /// `links` are those in the text. The newest there tells how far the terminal has come.
    pub fn drop_unused<'a>(&mut self, links: impl Iterator<Item = &'a str>) {
        self.fresh = 0;
        let used: HashSet<u64> = links.filter_map(parse_tag).map(|t| t.0).collect();
        let newest = used.iter().max().copied().unwrap_or(0);
        let unused = self.placements.iter().filter(|(uid, p)| p.under_text && **uid < newest && !used.contains(uid));
        unused.map(|(_, p)| p.image).collect::<Vec<_>>().into_iter().for_each(|i| self.drop_image(i));
        // SAFETY: always is. Without it the memory stays ours, since large pieces were in use before.
        #[cfg(target_os = "linux")]
        unsafe { libc::malloc_trim(0) };
        #[cfg(target_os = "macos")]
        unsafe {
            unsafe extern "C" {
                fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
            }
            malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }

    /// Puts a Sixel image at the cursor, which ends up in the same column on its last row.
    fn sixel(&mut self, image: sixel::Image, alternate: bool, out: &mut Vec<u8>) {
        let (w, h) = (image.w, image.h);
        let size = |i: &Image| i.w as usize * i.h as usize * 4;
        self.fresh += image.data.len();
        let mut total = image.data.len() + self.images.values().filter(|i| i.sixel).map(size).sum::<usize>();
        while total > SIXEL_QUOTA {
            let Some(old) = self.order.iter().copied().find(|o| self.images.get(o).is_some_and(|i| i.sixel)) else { break };
            total -= self.images.get(&old).map_or(0, size);
            self.drop_image(old);
        }
        let id = self.free_id();
        self.store(id, 0, false, (w, h, image.data), out);
        if let Some(i) = self.images.get_mut(&id) {
            i.sixel = true;
        }
        let (cols, rows) = (w.div_ceil(self.cell.0), image.shown.div_ceil(self.cell.1));
        let uid = self.next();
        let p = Placement { image: id, id: 0, src: [0, 0, w, h], size: [w, image.shown], offset: [0; 2], rows, z: 0, at: None, under_text: true, alternate };
        self.placements.insert(uid, p);
        for r in 0..rows {
            let down = if r > 0 { "\x1bD" } else { "" };
            out.extend_from_slice(format!("{down}\x1b[{cols}X\x1b]8;;{TAG}{uid}:{r}\x1b\\ \x1b]8;;\x1b\\\x08").as_bytes());
        }
    }

    /// Everything visible, bottom to top. `tags` lists the anchors per screen row, `text` where
    /// text hides Sixel images.
    pub fn visible(&self, tags: &[Vec<Tag>], text: &[Vec<(u16, u16)>], alternate: bool) -> Vec<Draw> {
        if self.placements.is_empty() {
            return vec![];
        }
        let mut out = vec![];
        let (cw, ch) = (self.cell.0 as f32, self.cell.1 as f32);
        // `from..to` are the image rows shown, starting at screen row `line`.
        let mut add = |uid: u64, line: i32, col: i32, from: u32, to: u32| {
            let Some(p) = self.placements.get(&uid) else { return };
            let Some(i) = self.images.get(&p.image) else { return };
            let (top, bottom) = (p.offset[1] as f32, (p.offset[1] + p.size[1]) as f32);
            let y0 = top.max(from as f32 * ch);
            let y1 = bottom.min(to as f32 * ch);
            if y1 <= y0 {
                return;
            }
            let v = |y: f32| (p.src[1] as f32 + (y - top) / p.size[1] as f32 * p.src[3] as f32) / i.h as f32;
            let u = |x: u32| x as f32 / i.w as f32;
            if p.under_text {
                // Row by row, joining those that show the same columns.
                let end = col + p.size[0].div_ceil(self.cell.0) as i32;
                let free = |r: u32| {
                    let (mut at, mut free) = (col, vec![]);
                    for &(a, b) in text.get((line + r as i32) as usize).into_iter().flatten() {
                        let (a, b) = ((a as i32).min(end), b as i32);
                        if a > at {
                            free.push((at, a));
                        }
                        at = at.max(b);
                    }
                    if at < end {
                        free.push((at, end));
                    }
                    free
                };
                let mut r = 0;
                while r < to - from {
                    let (cols, first) = (free(r), r);
                    r += 1;
                    while r < to - from && free(r) == cols {
                        r += 1;
                    }
                    let (a, b) = ((from + first) as f32 * ch, bottom.min((from + r) as f32 * ch));
                    for (left, right) in cols {
                        let x0 = (left - col) as f32 * cw;
                        let x1 = ((right - col) as f32 * cw).min(p.size[0] as f32);
                        out.push((uid, Draw {
                            key: i.key,
                            dst: [col as f32 * cw + x0, (line + first as i32) as f32 * ch, x1 - x0, b - a],
                            src: [x0 / p.size[0] as f32, v(a), x1 / p.size[0] as f32, v(b)],
                            z: p.z,
                        }));
                    }
                }
                return;
            }
            let y = line as f32 * ch + y0 - from as f32 * ch;
            out.push((uid, Draw {
                key: i.key,
                dst: [col as f32 * cw + p.offset[0] as f32, y, p.size[0] as f32, y1 - y0],
                src: [u(p.src[0]), v(y0), u(p.src[0] + p.src[2]), v(y1)],
                z: p.z,
            }));
        };
        // Join neighbouring rows of the same image into one rectangle.
        let mut runs: Vec<(Tag, i32, u32)> = vec![];
        for (r, row) in tags.iter().enumerate() {
            for &t in row {
                let next = |x: &&mut (Tag, i32, u32)| {
                    (x.0.0, x.0.1, x.0.2 + x.2, x.1 + x.2 as i32) == (t.0, t.1, t.2, r as i32)
                };
                match runs.iter_mut().rev().find(next) {
                    Some(x) => x.2 += 1,
                    None => runs.push((t, r as i32, 1)),
                }
            }
        }
        for ((col, uid, from), line, n) in runs {
            add(uid, line, col as i32, from, from + n);
        }
        if alternate {
            for (uid, p) in &self.placements {
                if let Some((l, c)) = p.at {
                    add(*uid, l, c, 0, p.rows);
                }
            }
        }
        out.sort_by_key(|(uid, d)| (d.z, *uid, d.dst[1] as i32));
        out.into_iter().map(|(_, d)| d).collect()
    }

    /// Pixels for images about to be drawn for the first time.
    pub fn uploads(&mut self, draws: &[Draw]) -> Vec<Upload> {
        let wanted = self.images.values_mut().filter(|i| i.data.is_some() && draws.iter().any(|d| d.key == i.key));
        wanted.filter_map(|i| Some(Upload { key: i.key, w: i.w, h: i.h, data: i.data.take()? })).collect()
    }
}

/// `uri` of a cell's hyperlink, if it anchors an image row.
pub fn parse_tag(uri: &str) -> Option<(u64, u32)> {
    let (uid, row) = uri.strip_prefix(TAG)?.split_once(':')?;
    Some((uid.parse().ok()?, row.parse().ok()?))
}

#[derive(Clone, Debug, Default)]
struct Command {
    action: u8,
    quiet: u32,
    id: u32,
    number: u32,
    placement: u32,
    format: u32,
    medium: u8,
    deflate: bool,
    more: bool,
    dims: [u32; 2],
    file_size: usize,
    file_offset: u64,
    src: [u32; 4],
    offset: [u32; 2],
    cells: [u32; 2],
    z: i32,
    still: bool,
    what: u8,
}

fn parse(control: &[u8]) -> Command {
    let mut c = Command { action: b't', format: 32, medium: b'd', what: b'a', ..Default::default() };
    for kv in control.split(|b| *b == b',') {
        let [k, b'=', v @ ..] = kv else { continue };
        let first = v.first().copied().unwrap_or(0);
        let text = std::str::from_utf8(v).unwrap_or("");
        let n: u32 = text.parse().unwrap_or(0);
        match k {
            b'a' => c.action = first,
            b'q' => c.quiet = n,
            b'i' => c.id = n,
            b'I' => c.number = n,
            b'p' => c.placement = n,
            b'f' => c.format = n,
            b't' => c.medium = first,
            b'o' => c.deflate = first == b'z',
            b'm' => c.more = n == 1,
            b's' => c.dims[0] = n,
            b'v' => c.dims[1] = n,
            b'S' => c.file_size = n as usize,
            b'O' => c.file_offset = n as u64,
            b'x' => c.src[0] = n,
            b'y' => c.src[1] = n,
            b'w' => c.src[2] = n,
            b'h' => c.src[3] = n,
            b'X' => c.offset[0] = n,
            b'Y' => c.offset[1] = n,
            b'c' => c.cells[0] = n.min(2000),
            b'r' => c.cells[1] = n.min(2000),
            b'z' => c.z = text.parse().unwrap_or(0),
            b'C' => c.still = n == 1,
            b'd' => c.what = first,
            _ => {}
        }
    }
    c
}

/// Shared memory is not in any directory on a Mac, and can only be mapped.
#[cfg(target_os = "macos")]
fn read_shm(name: &str, c: &Command) -> Result<Vec<u8>, &'static str> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let name = std::ffi::CString::new(format!("/{name}")).map_err(|_| "EINVAL:bad shared memory name")?;
    // SAFETY: the descriptor is ours alone, and the mapping is no longer than the memory.
    unsafe {
        let fd = libc::shm_open(name.as_ptr(), libc::O_RDONLY);
        if fd < 0 {
            return Err("ENOENT:cannot open shared memory");
        }
        let f = File::from_raw_fd(fd);
        libc::shm_unlink(name.as_ptr());
        let size = f.metadata().map_err(|_| "EIO:cannot read shared memory")?.len() as usize;
        let from = usize::try_from(c.file_offset).unwrap_or(usize::MAX).min(size);
        let limit = if c.file_size > 0 { c.file_size.min(MAX_BYTES) } else { MAX_BYTES };
        if size == 0 {
            return Ok(vec![]);
        }
        let p = libc::mmap(std::ptr::null_mut(), size, libc::PROT_READ, libc::MAP_SHARED, f.as_raw_fd(), 0);
        if p == libc::MAP_FAILED {
            return Err("EIO:cannot read shared memory");
        }
        let data = std::slice::from_raw_parts(p.cast::<u8>().add(from), (size - from).min(limit)).to_vec();
        libc::munmap(p, size);
        Ok(data)
    }
}

fn read_media(c: &Command, name: &[u8]) -> Result<Vec<u8>, &'static str> {
    use std::io::Seek;
    use std::os::unix::fs::OpenOptionsExt;
    let name = std::str::from_utf8(name).map_err(|_| "EINVAL:bad file name")?;
    let shm = c.medium == b's';
    let path = if shm {
        let leaf = name.trim_start_matches('/');
        if leaf.is_empty() || leaf.contains('/') {
            return Err("EINVAL:bad shared memory name");
        }
        #[cfg(target_os = "macos")]
        return read_shm(leaf, c);
        #[cfg(not(target_os = "macos"))]
        std::path::Path::new("/dev/shm").join(leaf)
    } else {
        std::fs::canonicalize(name).map_err(|_| "ENOENT:cannot open file")?
    };
    if !shm && ["/proc", "/sys", "/dev"].iter().any(|d| path.starts_with(d)) && !path.starts_with("/dev/shm") {
        return Err("EPERM:refusing to read that file");
    }
    let mut options = File::options();
    // Not blocking on a pipe, nor following a planted link in shared memory.
    options.read(true).custom_flags(libc::O_NONBLOCK | if shm { libc::O_NOFOLLOW } else { 0 });
    let mut f = options.open(&path).map_err(|_| "ENOENT:cannot open file")?;
    let meta = f.metadata().map_err(|_| "EIO:cannot read file")?;
    if !meta.is_file() {
        return Err("EINVAL:not a regular file");
    }
    f.seek(io::SeekFrom::Start(c.file_offset)).map_err(|_| "EIO:cannot read file")?;
    let limit = if c.file_size > 0 { c.file_size.min(MAX_BYTES) } else { MAX_BYTES };
    let mut data = vec![];
    f.take(limit as u64).read_to_end(&mut data).map_err(|_| "EIO:cannot read file")?;
    // The sender hands over temporary files; only delete what is clearly one.
    let temporary = c.medium == b't'
        && path.to_string_lossy().contains("tty-graphics-protocol")
        && ["/tmp".into(), "/dev/shm".into(), std::env::temp_dir()].iter().any(|d: &std::path::PathBuf| {
            // `path` has no links in it, and on a Mac these do.
            path.starts_with(d) || d.canonicalize().is_ok_and(|d| path.starts_with(d))
        });
    if shm || temporary {
        let _ = std::fs::remove_file(&path);
    }
    Ok(data)
}

/// Decode to premultiplied RGBA.
fn decode(c: &Command, payload: &[u8]) -> Result<(u32, u32, Vec<u8>), &'static str> {
    let mut raw = B64.decode(payload).map_err(|_| "EINVAL:bad base64")?;
    if c.medium != b'd' {
        raw = read_media(c, &raw)?;
    }
    if c.deflate {
        raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&raw, MAX_BYTES).map_err(|_| "EINVAL:bad zlib data")?;
    }
    let (w, h, mut data) = match c.format {
        100 => {
            let mut d = png::Decoder::new_with_limits(io::Cursor::new(raw), png::Limits { bytes: MAX_BYTES });
            d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
            let mut r = d.read_info().map_err(|_| "EBADPNG:bad PNG")?;
            let size = r.output_buffer_size().filter(|s| *s <= MAX_BYTES).ok_or("EFBIG:image too large")?;
            let mut buf = vec![0; size];
            let info = r.next_frame(&mut buf).map_err(|_| "EBADPNG:bad PNG")?;
            buf.truncate(info.buffer_size());
            let rgba = match info.color_type {
                png::ColorType::Rgba => buf,
                png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
                png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
                _ => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
            };
            (info.width, info.height, rgba)
        }
        24 => (c.dims[0], c.dims[1], raw.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect()),
        32 => (c.dims[0], c.dims[1], raw),
        _ => return Err("EINVAL:unknown format"),
    };
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err("EINVAL:bad image size");
    }
    let need = w as usize * h as usize * 4;
    if need > MAX_BYTES {
        return Err("EFBIG:image too large");
    }
    if data.len() < need {
        return Err("ENODATA:not enough image data");
    }
    data.truncate(need);
    for p in data.chunks_exact_mut(4).filter(|p| p[3] != 255) {
        for i in 0..3 {
            p[i] = ((p[i] as u32 * p[3] as u32 + 127) / 255) as u8;
        }
    }
    Ok((w, h, data))
}

/// Reads the PTY, removing graphics commands and putting markers or anchors in their place.
pub struct Filter<R> {
    pty: R,
    flow: Arc<Flow>,
    /// The caller's whole buffer; it offers less when some of it is still unparsed.
    room: usize,
    shared: Shared,
    reply: Box<dyn Fn(String) + Send>,
    /// Start of a sequence cut off by the end of a read.
    held: Vec<u8>,
    /// Contents of the graphics command being received.
    apc: Option<Vec<u8>>,
    sixel: Option<sixel::Decoder>,
    /// A chunked transmission in progress.
    partial: Option<(Command, Vec<u8>)>,
    alternate: bool,
    ready: Vec<u8>,
}

/// Sequences worth stopping for. Everything else passes through untouched.
const WATCHED: [&[u8]; 7] = [b"\x1b_", b"\x1b[2J", b"\x1b[16t", b"\x1b[?1049h", b"\x1b[?1049l", b"\x1bc", b"\x1bP"];
const ROOM: usize = 256 << 10;

impl<R: Read> Read for Filter<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.ready.is_empty() {
            if buf.len() < ROOM {
                // The caller retries once it has parsed what it holds and has room again.
                return Err(ErrorKind::WouldBlock.into());
            }
            self.room = self.room.max(buf.len());
            let max = self.flow.allowance(self.room - buf.len()).min(ROOM / 2);
            if max == 0 {
                return Err(ErrorKind::WouldBlock.into());
            }
            let mut total = 0;
            loop {
                let n = self.pty.read(&mut buf[..max])?;
                self.flow.read(&buf[..n]);
                total += n;
                if n == 0 {
                    return Ok(0);
                }
                if self.apc.is_none() && self.sixel.is_none() && self.held.is_empty() && !interesting(&buf[..n]) {
                    return Ok(n);
                }
                let mut input = std::mem::take(&mut self.held);
                input.extend_from_slice(&buf[..n]);
                let mut out = std::mem::take(&mut self.ready);
                self.process(&input, &mut out);
                self.ready = out;
                if !self.ready.is_empty() {
                    break;
                }
                if total > 1 << 20 {
                    return Ok(0); // let the event loop breathe during a long transfer
                }
            }
        }
        let n = self.ready.len().min(buf.len());
        buf[..n].copy_from_slice(&self.ready[..n]);
        self.ready.drain(..n);
        Ok(n)
    }
}

fn interesting(b: &[u8]) -> bool {
    memchr::memchr_iter(0x1b, b).any(|i| watched(&b[i..]).is_some())
}

/// The watched sequence `b` starts with, or `None` in the tuple if `b` ends too soon to tell.
fn watched(b: &[u8]) -> Option<Option<usize>> {
    WATCHED.iter().enumerate().find_map(|(i, w)| {
        if b.starts_with(w) {
            Some(Some(i))
        } else if w.starts_with(b) {
            Some(None)
        } else {
            None
        }
    })
}

impl<R: Read> Filter<R> {
    pub fn new(pty: R, flow: Arc<Flow>, shared: Shared, reply: Box<dyn Fn(String) + Send>) -> Self {
        Filter { pty, flow, room: 0, shared, reply, held: vec![], apc: None, sixel: None, partial: None, alternate: false, ready: vec![] }
    }

    /// Nothing is cut off in the middle.
    pub fn idle(&self) -> bool {
        self.held.is_empty() && self.apc.is_none() && self.sixel.is_none() && self.partial.is_none() && self.ready.is_empty()
    }

    /// The terminal shows the alternate screen already, or not.
    pub fn start_at(&mut self, alternate: bool) {
        self.alternate = alternate;
    }

    fn process(&mut self, mut b: &[u8], out: &mut Vec<u8>) {
        while !b.is_empty() {
            if let Some(apc) = &mut self.apc {
                match memchr::memchr(0x1b, b) {
                    None => {
                        if apc.len() < MAX_BYTES * 2 {
                            apc.extend_from_slice(b);
                        }
                        return;
                    }
                    Some(i) if i + 1 == b.len() => {
                        apc.extend_from_slice(&b[..i]);
                        self.held = b[i..].to_vec();
                        return;
                    }
                    Some(i) => {
                        apc.extend_from_slice(&b[..i]);
                        let apc = self.apc.take().unwrap_or_default();
                        // Anything but ST aborts the command, and is itself a new sequence.
                        if b[i + 1] == b'\\' {
                            b = &b[i + 2..];
                            if let [b'G', rest @ ..] = &apc[..] {
                                self.command(rest, out);
                            }
                        } else {
                            b = &b[i..];
                        }
                    }
                }
                continue;
            }
            if let Some(s) = &mut self.sixel {
                let Some(i) = memchr::memchr3(0x1b, 0x18, 0x1a, b) else { return s.push(b) };
                s.push(&b[..i]);
                b = &b[i..];
                if b == b"\x1b" {
                    self.held = b.to_vec();
                    return;
                }
                let s = self.sixel.take();
                if let Some(rest) = b.strip_prefix(b"\x1b\\") {
                    b = rest;
                    if let Some(image) = s.and_then(|s| s.finish()) {
                        self.shared.lock().unwrap().sixel(image, self.alternate, out);
                    }
                } else if b[0] != 0x1b {
                    b = &b[1..]; // canceled
                }
                continue;
            }
            let Some(i) = memchr::memchr(0x1b, b) else { return out.extend_from_slice(b) };
            out.extend_from_slice(&b[..i]);
            b = &b[i..];
            let Some(hit) = watched(b) else {
                out.push(0x1b);
                b = &b[1..];
                continue;
            };
            let Some(which) = hit else {
                self.held = b.to_vec();
                return;
            };
            let len = WATCHED[which].len();
            if which == 0 {
                self.apc = Some(vec![]);
            } else if which == 6 {
                // Sixel is numbers and a q. Other such strings are questions for the terminal.
                let n = b[2..].iter().take_while(|c| c.is_ascii_digit() || **c == b';').count();
                match b.get(2 + n) {
                    None if n < 64 => {
                        self.held = b.to_vec();
                        return;
                    }
                    Some(b'q') => {
                        self.sixel = Some(sixel::Decoder::new(&b[2..2 + n], self.shared.lock().unwrap().background));
                        b = &b[3 + n..];
                        continue;
                    }
                    _ => out.extend_from_slice(&b[..len]),
                }
            } else if which == 2 {
                let (w, h) = self.shared.lock().unwrap().cell;
                (self.reply)(format!("\x1b[6;{h};{w}t"));
            } else {
                out.extend_from_slice(&b[..len]);
                // Clearing or leaving the alternate screen takes its images along.
                if self.alternate {
                    self.shared.lock().unwrap().queue(Op::ClearAlternate, out);
                }
                match which {
                    3 => self.alternate = true,
                    4 | 5 => self.alternate = false,
                    _ => {}
                }
            }
            b = &b[len..];
        }
    }

    fn command(&mut self, body: &[u8], out: &mut Vec<u8>) {
        let split = memchr::memchr(b';', body).unwrap_or(body.len());
        let (control, payload) = (&body[..split], body.get(split + 1..).unwrap_or(&[]));
        let mut c = parse(control);
        let data;
        if let Some((first, mut got)) = self.partial.take() {
            if c.action != b'd' {
                got.extend_from_slice(payload);
                if got.len() > MAX_BYTES * 2 {
                    return self.answer(&first, Err("EFBIG:image too large"));
                }
                if c.more {
                    self.partial = Some((first, got));
                    return;
                }
                (c, data) = (first, got);
            } else {
                data = vec![]; // a delete abandons the transmission
            }
        } else if c.more && matches!(c.action, b't' | b'T' | b'q') {
            self.partial = Some((c, payload.to_vec()));
            return;
        } else {
            data = payload.to_vec();
        }
        let result = self.run(&mut c, &data, out);
        self.answer(&c, result);
    }

    fn run(&mut self, c: &mut Command, data: &[u8], out: &mut Vec<u8>) -> Result<(), &'static str> {
        match c.action {
            b'q' => decode(c, data).map(drop),
            b't' | b'T' => {
                let image = decode(c, data)?;
                let mut g = self.shared.lock().unwrap();
                let anonymous = c.id == 0 && c.number == 0;
                if c.id == 0 {
                    c.id = g.free_id();
                    if c.number == 0 {
                        c.quiet = 2; // nothing to address a reply to
                    }
                }
                g.store(c.id, c.number, anonymous, image, out);
                if c.action == b'T' { place(&mut g, c, self.alternate, out) } else { Ok(()) }
            }
            b'p' => {
                let mut g = self.shared.lock().unwrap();
                if c.id == 0 {
                    c.id = g.by_number(c.number);
                }
                place(&mut g, c, self.alternate, out)
            }
            b'd' => {
                self.shared.lock().unwrap().queue(Op::Delete(c.clone()), out);
                c.quiet = 2;
                Ok(())
            }
            _ => Err("ENOTSUP:animation is not supported"),
        }
    }

    fn answer(&self, c: &Command, result: Result<(), &str>) {
        if (c.id == 0 && c.number == 0) || c.quiet >= 2 || (c.quiet == 1 && result.is_ok()) {
            return;
        }
        let mut keys = format!("i={}", c.id);
        if c.number != 0 {
            keys += &format!(",I={}", c.number);
        }
        if c.placement != 0 {
            keys += &format!(",p={}", c.placement);
        }
        (self.reply)(format!("\x1b_G{keys};{}\x1b\\", result.err().unwrap_or("OK")));
    }
}

fn place(g: &mut Graphics, c: &Command, alternate: bool, out: &mut Vec<u8>) -> Result<(), &'static str> {
    let i = g.images.get(&c.id).ok_or("ENOENT:no such image")?;
    let (cw, ch) = g.cell;
    let [x, y, w, h] = c.src;
    let (x, y) = (x.min(i.w - 1), y.min(i.h - 1));
    let w = if w == 0 { i.w - x } else { w.min(i.w - x) };
    let h = if h == 0 { i.h - y } else { h.min(i.h - y) };
    let offset = [c.offset[0].min(cw - 1), c.offset[1].min(ch - 1)];
    // Fit to the requested cells; one missing dimension follows the aspect ratio.
    let scale = |to: u32, a: u32, b: u32| (to as u64 * a as u64 / b as u64).clamp(1, 1 << 16) as u32;
    let size = match c.cells {
        [0, 0] => [w, h],
        [cols, 0] => [cols * cw, scale(cols * cw, h, w)],
        [0, rows] => [scale(rows * ch, w, h), rows * ch],
        [cols, rows] => [cols * cw, rows * ch],
    };
    let rows = if c.cells[1] > 0 { c.cells[1] } else { (offset[1] + size[1]).div_ceil(ch) };
    let cols = if c.cells[0] > 0 { c.cells[0] } else { (offset[0] + size[0]).div_ceil(cw) };
    let p = Placement { image: c.id, id: c.placement, src: [x, y, w, h], size, offset, rows, z: c.z, at: None, under_text: false, alternate };
    if alternate {
        g.queue(Op::Place(p), out);
        if !c.still {
            out.extend_from_slice(format!("\x1b[{cols}C").as_bytes());
        }
        return Ok(());
    }
    g.placements.retain(|_, q| !(p.id != 0 && q.id == p.id && q.image == p.image));
    if g.placements.len() > 4096 {
        let oldest = g.placements.keys().min().copied();
        oldest.map(|k| g.placements.remove(&k));
    }
    let uid = g.next();
    g.placements.insert(uid, p);
    for r in 0..rows {
        if r > 0 {
            out.push(b'\n');
        }
        out.extend_from_slice(format!("\x1b]8;;{TAG}{uid}:{r}\x1b\\ \x1b]8;;\x1b\\\x08").as_bytes());
    }
    let after = if !c.still {
        format!("\x1b[{cols}C")
    } else if rows > 1 {
        format!("\x1b[{}A", rows - 1)
    } else {
        String::new()
    };
    out.extend_from_slice(after.as_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds input in pieces of `step` bytes.
    struct Pieces(Vec<u8>, usize);
    impl Read for Pieces {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            if self.0.is_empty() {
                return Err(ErrorKind::WouldBlock.into());
            }
            let n = self.1.min(self.0.len());
            b[..n].copy_from_slice(&self.0[..n]);
            self.0.drain(..n);
            Ok(n)
        }
    }

    fn run(input: &[u8], step: usize) -> (Vec<u8>, Vec<String>, Shared) {
        let shared = Graphics::new();
        let replies = Arc::new(Mutex::new(vec![]));
        let r = replies.clone();
        let mut f = Filter::new(Pieces(input.to_vec(), step), Flow::new(), shared.clone(), Box::new(move |s| r.lock().unwrap().push(s)));
        let (mut buf, mut out) = (vec![0; ROOM], vec![]);
        while let Ok(n) = f.read(&mut buf) {
            out.extend_from_slice(&buf[..n]);
        }
        let replies = replies.lock().unwrap().clone();
        (out, replies, shared)
    }

    #[test]
    fn passes_text_and_extracts_images_at_any_split() {
        let rgb = STANDARD.encode([10u8; 2 * 3 * 3]);
        let (a, b) = rgb.split_at(8);
        let input = format!("hi\x1b[31mred\x1b_Ga=t,f=24,i=7,s=2,v=3,m=1;{a}\x1b\\\x1b_Gm=0;{b}\x1b\\end\x1b[16t\x1b_junk\x1b\\!");
        for step in 1..input.len() {
            let (out, replies, g) = run(input.as_bytes(), step);
            assert_eq!(String::from_utf8(out).unwrap(), "hi\x1b[31mredend!", "step {step}");
            assert_eq!(replies, ["\x1b_Gi=7;OK\x1b\\", "\x1b[6;20;10t"]);
            let g = g.lock().unwrap();
            assert_eq!((g.images[&7].w, g.images[&7].h), (2, 3));
        }
    }

    #[test]
    fn log_mode_loses_nothing_while_reading_back() {
        use rutty_term::{Config, Parser, Scroll, Size, Term};
        const HISTORY: usize = 10_000;
        const LINES: usize = 60_000;
        let text: String = (0..LINES).map(|i| format!("{i}\r\n")).collect();
        let flow = Flow::new();
        flow.log.store(true, std::sync::atomic::Ordering::Release);
        let mut f = Filter::new(Pieces(text.into_bytes(), 4096), flow.clone(), Graphics::new(), Box::new(|_| {}));
        let mut term = Term::new(Config { history: HISTORY, commands: 0, sixel: true, ..Config::default() }, Size { cols: 40, lines: 10 }, ());
        let mut parser = Parser::new();
        let mut buf = vec![0; 1 << 20];
        let mut feed = |term: &mut Term<()>, reads: usize| {
            for _ in 0..reads {
                let Ok(n) = f.read(&mut buf) else { return };
                parser.advance(term, &buf[..n]);
            }
        };
        let top = |term: &Term<()>| -> usize {
            let mut row = vec![];
            term.read(-(term.offset() as i32), &mut row);
            row.iter().map(|c| term.char(*c)).collect::<String>().trim().parse().unwrap()
        };
        let room = |term: &Term<()>| {
            let back = term.offset();
            flow.set_room((back > 0).then(|| HISTORY - back), term.cols());
        };
        feed(&mut term, 3);
        term.scroll(Scroll::Lines(5));
        room(&term);
        let start = top(&term);
        feed(&mut term, 1000);
        assert_eq!(top(&term), start, "the text moved");
        assert!(flow.held(), "output should be waiting");
        // Scroll down to the end: every line passes by, in order.
        let mut at = start;
        while term.offset() > 0 {
            term.scroll(Scroll::Lines(-3));
            room(&term);
            let now = top(&term);
            assert!(now > at && now <= at + 3, "{at} -> {now}");
            at = now;
            feed(&mut term, 1000);
        }
        assert_eq!((at, flow.held()), (LINES - 9, false));
    }

    #[test]
    fn zellij_probes_and_errors() {
        let q = b"\x1b_Ga=q,i=31,s=1,v=1,t=d,f=24;AAAA\x1b\\\x1b_Ga=q,i=32,s=4,v=4,t=d,f=24,o=z;eJxjYCANAAAAMAAB\x1b\\\x1b_Ga=q,i=5,s=9,v=9,f=32;AAAA\x1b\\\x1b_Ga=p,i=99\x1b\\";
        let (out, replies, _) = run(q, 4096);
        assert!(out.is_empty());
        assert_eq!(replies[..2], ["\x1b_Gi=31;OK\x1b\\", "\x1b_Gi=32;OK\x1b\\"]);
        assert!(replies[2].contains("ENODATA") && replies[3].contains("ENOENT"));
        // /proc/self/environ, or /dev/null where there is no such thing
        let secret = if cfg!(target_os = "linux") { "L3Byb2Mvc2VsZi9lbnZpcm9u" } else { "L2Rldi9udWxs" };
        let (_, replies, _) = run(format!("\x1b_Ga=q,i=1,t=f,s=1,v=1;{secret}\x1b\\").as_bytes(), 4096);
        assert!(replies[0].contains("EPERM"));
    }

    #[test]
    fn anchors_on_normal_screen() {
        let px = STANDARD.encode([255u8; 15 * 50 * 4]);
        let (out, _, g) = run(format!("\x1b_Ga=T,i=1,s=15,v=50,q=2;{px}\x1b\\").as_bytes(), 4096);
        let out = String::from_utf8(out).unwrap();
        assert_eq!((out.matches(TAG).count(), out.matches('\n').count()), (3, 2)); // 50 px in 20 px rows
        assert!(out.ends_with("\x1b[2C"));
        let uid = parse_tag(out.split("8;;").nth(1).unwrap().split('\x1b').next().unwrap()).unwrap().0;
        // Scrolled so that only the last two image rows remain, at the top of the screen.
        let d = g.lock().unwrap().visible(&[vec![(4, uid, 1)], vec![(4, uid, 2)], vec![]], &[], false);
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].dst, d[0].src), ([40.0, 0.0, 15.0, 30.0], [0.0, 0.4, 1.0, 1.0]));
    }

    #[test]
    fn alternate_screen_keeps_stream_order() {
        use rutty_term::{Event, Listener, Parser, Size, Term};
        #[derive(Clone)]
        struct L(Shared);
        impl Listener for L {
            fn event(&self, e: Event) {
                let mut g = self.0.lock().unwrap();
                match e {
                    Event::Copy { text, .. } => assert!(g.marker(&text)),
                    Event::Reply(s) => assert!(g.cursor_report(&s)),
                    _ => {}
                }
            }
        }
        let px = STANDARD.encode([255u8; 4]);
        let show = |body: &str| {
            let input = format!("\x1b[?1049h\x1b_Ga=t,i=1,s=1,v=1,q=2;{px}\x1b\\\x1b[?2026h\x1b[5;9H\x1b_Ga=p,i=1,p=3,C=1,q=2\x1b\\{body}\x1b[?2026l");
            let (out, _, g) = run(input.as_bytes(), 7);
            let mut term = Term::new(Default::default(), Size { cols: 20, lines: 10 }, L(g.clone()));
            let mut parser = Parser::new();
            parser.advance(&mut term, &out);
            let d = g.lock().unwrap().visible(&[], &[], true);
            d
        };
        assert_eq!(show("\x1b[1;1Htext").iter().map(|d| d.dst).collect::<Vec<_>>(), [[80.0, 80.0, 1.0, 1.0]]);
        assert_eq!(show("\x1b_Ga=d,d=i,i=1,p=3,q=2\x1b\\").len(), 0);
        assert_eq!(show("\x1b[2J").len(), 0);
        assert_eq!(show("\x1b[?1049l").len(), 0);
        // New frames replace old ones, with or without an id.
        for id in ["i=1,", ""] {
            let frame = format!("\x1b[2;1H\x1b_Ga=T,{id}s=1,v=1,C=1,q=2;{px}\x1b\\");
            assert_eq!(show(&frame.repeat(3)).iter().filter(|d| d.dst[1] == 20.0).count(), 1, "{id}");
        }
        // Same placement id moves it.
        assert_eq!(show("\x1b[2;1H\x1b_Ga=p,i=1,p=3,C=1,q=2\x1b\\").iter().map(|d| d.dst[1]).collect::<Vec<_>>(), [20.0]);
    }

    #[test]
    fn sixel_images_are_like_text() {
        for step in [1, 3, 7, 4096] {
            // 25 by 24 pixels, in cells of 10 by 20; and questions that only look similar.
            let input = b"a\x1bP$qm\x1b\\\x1bP+q544e\x1b\\b\x1bP0;1;0q\"1;1;25;24#1!25~\x1b\\c\x1bPq~~\x18d\x1bPq~\x1b[1me";
            let (out, replies, g) = run(input, step);
            let mut out = String::from_utf8(out).unwrap();
            let uid = out.split(TAG).nth(1).unwrap().split(':').next().unwrap().to_owned();
            out = out.replace(&format!(":{uid}:"), ":N:").replace('\x1b', "^");
            assert_eq!(out, "a^P$qm^\\^P+q544e^\\b^[3X^]8;;rutty-image:N:0^\\ ^]8;;^\\\x08^D^[3X^]8;;rutty-image:N:1^\\ ^]8;;^\\\x08cd^[1me");
            assert!(replies.is_empty());
            let uid = uid.parse().unwrap();
            let g = g.lock().unwrap();
            let see = |text: &[Vec<(u16, u16)>]| g.visible(&[vec![(4, uid, 0)], vec![(4, uid, 1)]], text, false).iter().map(|d| d.dst).collect::<Vec<_>>();
            assert_eq!(see(&[vec![(0, 4)], vec![(7, 9)]]), [[40.0, 0.0, 25.0, 24.0]], "text beside it is no matter");
            assert_eq!(see(&[vec![(5, 6)], vec![]]), [[40.0, 0.0, 10.0, 20.0], [60.0, 0.0, 5.0, 20.0], [40.0, 20.0, 25.0, 4.0]]);
            assert_eq!(see(&[vec![(0, 40)], vec![(6, 9)]]), [[40.0, 20.0, 20.0, 4.0]]);
        }
    }

    #[test]
    fn a_sixel_video_does_not_pile_up() {
        let (_, _, g) = run("\x1b[?1049h\x1b[H\x1bPq\"1;1;9;9~\x1b\\".repeat(50).as_bytes(), 4096);
        let mut g = g.lock().unwrap();
        let mut all: Vec<u64> = g.placements.keys().copied().collect();
        all.sort();
        assert_eq!(all.len(), 50);
        g.drop_unused([].into_iter());
        assert_eq!(g.images.len(), 50, "the terminal may not have come to any of them");
        g.drop_unused([&*format!("{TAG}{}:0", all[20]), "https://a.b"].into_iter());
        assert_eq!((g.images.len(), g.placements.len(), g.freed.len()), (30, 30, 20));
    }
}
