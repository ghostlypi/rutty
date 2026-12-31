//! Sixel images: six pixels in every character, in one color at a time.
//! https://vt100.net/docs/vt3xx-gp/chapter14.html

const MAX_SIDE: usize = 10_000;
/// Pixels of one image.
const MAX_AREA: usize = 48 << 20;
/// Columns painted for one image. A few bytes can ask for thousands, over and over.
const MAX_WORK: usize = 300 << 20;
pub const COLORS: usize = 1024;

/// The first sixteen colors of a VT340, in percent.
const FIRST: [[u32; 3]; 16] = [
    [0, 0, 0], [20, 20, 80], [80, 13, 13], [20, 80, 20], [80, 20, 80], [20, 80, 80], [80, 80, 20], [53, 53, 53],
    [26, 26, 26], [33, 33, 60], [60, 26, 26], [33, 60, 33], [60, 33, 60], [33, 60, 60], [60, 60, 33], [80, 80, 80],
];

type Pixel = [u8; 4];

fn percent(c: [u32; 3]) -> Pixel {
    let [r, g, b] = c.map(|v| ((v.min(100) * 255 + 50) / 100) as u8);
    [r, g, b, 255]
}

/// DEC's colors have blue at 0 degrees, red at 120 and green at 240.
fn hls(h: u32, l: u32, s: u32) -> Pixel {
    let (h, l, s) = (((h % 360 + 240) % 360) as f32, l.min(100) as f32 / 100.0, s.min(100) as f32 / 100.0);
    let a = s * l.min(1.0 - l);
    let part = |n: f32| {
        let k = (n + h / 30.0) % 12.0;
        ((l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0).round() as u8
    };
    [part(0.0), part(8.0), part(4.0), 255]
}

pub struct Image {
    pub w: u32,
    pub h: u32,
    /// How high it is drawn: the pixels need not be square.
    pub shown: u32,
    /// Premultiplied RGBA.
    pub data: Vec<u8>,
}

pub struct Decoder {
    colors: Vec<Pixel>,
    color: Pixel,
    /// Six rows each, column after column.
    bands: Vec<Vec<[Pixel; 6]>>,
    x: usize,
    size: (usize, usize),
    /// What pixels that were never set look like.
    empty: Pixel,
    /// Height and width of a pixel.
    aspect: (u32, u32),
    /// The command being read, and its numbers.
    command: u8,
    numbers: [u32; 5],
    n: usize,
    area: usize,
    work: usize,
    broken: bool,
}

impl Decoder {
    /// `params` come before the `q`.
    pub fn new(params: &[u8], background: [u8; 3]) -> Decoder {
        let mut p = params.split(|c| *c == b';').map(|p| std::str::from_utf8(p).ok().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0));
        let aspect = match p.next().unwrap_or(0) {
            0 | 1 | 5 | 6 => 2,
            2 => 5,
            3 | 4 => 3,
            _ => 1,
        };
        let [r, g, b] = background;
        let mut colors: Vec<Pixel> = FIRST.map(percent).to_vec();
        colors.resize(COLORS, [0, 0, 0, 255]);
        Decoder {
            color: colors[0],
            colors,
            bands: vec![vec![]],
            x: 0,
            size: (0, 0),
            empty: if p.next() == Some(1) { [0; 4] } else { [r, g, b, 255] },
            aspect: (aspect, 1),
            command: 0,
            numbers: [0; 5],
            n: 0,
            area: 0,
            work: 0,
            broken: false,
        }
    }

    pub fn push(&mut self, b: &[u8]) {
        for &c in b {
            if self.broken {
                return;
            }
            match c {
                b'0'..=b'9' if self.command != 0 => {
                    let n = &mut self.numbers[self.n.min(4)];
                    *n = (*n * 10 + (c - b'0') as u32).min(1 << 20);
                }
                b';' if self.command != 0 => self.n += 1,
                b'?'..=b'~' => {
                    let times = if self.command == b'!' { self.numbers[0].max(1) as usize } else { 1 };
                    if self.command != b'!' {
                        self.end();
                    }
                    self.command = 0;
                    self.paint(c - b'?', times);
                }
                b'"' | b'#' | b'!' => {
                    self.end();
                    (self.command, self.numbers, self.n) = (c, [0; 5], 0);
                }
                b'$' => {
                    self.end();
                    self.x = 0;
                }
                b'-' => {
                    self.end();
                    self.x = 0;
                    if self.bands.len() * 6 < MAX_SIDE { self.bands.push(vec![]) } else { self.broken = true }
                }
                _ => {}
            }
        }
    }

    /// Carries out a command whose numbers are complete.
    fn end(&mut self) {
        let [a, b, c, d, e] = self.numbers;
        match std::mem::take(&mut self.command) {
            b'#' => {
                let i = a as usize % COLORS;
                match (self.n, b) {
                    (4.., 1) => self.colors[i] = hls(c, d, e),
                    (4.., 2) => self.colors[i] = percent([c, d, e]),
                    _ => {}
                }
                self.color = self.colors[i];
            }
            b'"' => {
                if a > 0 && b > 0 {
                    self.aspect = (a.min(100), b.min(100));
                }
                let (w, h) = (c as usize, d as usize);
                if w > MAX_SIDE || h > MAX_SIDE || w * h > MAX_AREA {
                    self.broken = true;
                } else {
                    self.size = (self.size.0.max(w), self.size.1.max(h));
                }
            }
            _ => {}
        }
    }

    fn paint(&mut self, bits: u8, times: usize) {
        let from = self.x.min(MAX_SIDE);
        let to = (from + times).min(MAX_SIDE);
        self.x = to;
        if bits == 0 || from == to {
            return;
        }
        let top = (self.bands.len() - 1) * 6;
        let Some(band) = self.bands.last_mut() else { return };
        self.work += to - from;
        if to > band.len() {
            self.area += (to - band.len()) * 6;
            if self.area <= MAX_AREA {
                band.resize(to, [[0; 4]; 6]);
            }
        }
        if self.area > MAX_AREA || self.work > MAX_WORK {
            self.broken = true;
            return;
        }
        for column in &mut band[from..to] {
            for (i, p) in column.iter_mut().enumerate() {
                if bits >> i & 1 != 0 {
                    *p = self.color;
                }
            }
        }
        let last = top + 8 - bits.leading_zeros() as usize;
        self.size = (self.size.0.max(to), self.size.1.max(last));
    }

    /// None if nothing sensible came.
    pub fn finish(mut self) -> Option<Image> {
        self.end();
        let (w, h) = self.size;
        if self.broken || w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || w * h > MAX_AREA {
            return None;
        }
        let mut data = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let band = self.bands.get(y / 6).map_or(&[][..], |b| &b[..b.len().min(w)]);
            for column in band {
                let p = column[y % 6];
                data.extend_from_slice(&if p[3] == 0 { self.empty } else { p });
            }
            for _ in band.len()..w {
                data.extend_from_slice(&self.empty);
            }
        }
        let shown = (h as u64 * self.aspect.0 as u64 / self.aspect.1 as u64).clamp(1, 1 << 15) as u32;
        Some(Image { w: w as u32, h: h as u32, shown, data })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(params: &str, body: &str) -> Option<Image> {
        // One byte at a time: nothing may depend on how it is cut.
        let mut d = Decoder::new(params.as_bytes(), [9, 9, 9]);
        body.bytes().for_each(|b| d.push(&[b]));
        d.finish()
    }

    #[test]
    fn paints_what_the_manual_says() {
        // The letters "HI" of the VT330/340 manual, in three colors.
        let i = read("7;1", "#0;2;0;0;0#1;2;100;100;0#2;2;0;100;0#1~~@@vv@@~~@@~~$#2??}}GG}}??}}??-#1!14@").unwrap();
        assert_eq!((i.w, i.h, i.shown), (14, 7, 7));
        let at = |x: usize, y: usize| <[u8; 4]>::try_from(&i.data[(y * 14 + x) * 4..][..4]).unwrap();
        let (yellow, green) = ([255, 255, 0, 255], [0, 255, 0, 255]);
        assert_eq!([at(0, 0), at(2, 0), at(2, 1), at(4, 3), at(13, 6)], [yellow, yellow, green, green, yellow]);
        assert_eq!(read("7;1", "#1@A").unwrap().data[4..8], [0; 4], "nothing there, and nothing behind it");
    }

    #[test]
    fn sizes_and_shapes() {
        let i = read("", "\"1;1;3;8#5~").unwrap();
        assert_eq!((i.w, i.h, i.shown), (3, 8, 8));
        assert_eq!(&i.data[4..8], [9, 9, 9, 255], "what is not painted is background");
        assert_eq!(read("", "~").unwrap().shown, 12, "pixels are twice as high unless told otherwise");
        assert_eq!(read("9", "~").unwrap().shown, 6);
        assert_eq!(read("", "\"1;2~").unwrap().shown, 3);
        assert!(read("", "").is_none() && read("", "???").is_none());
    }

    #[test]
    fn colors() {
        let c = |s: &str| read("7", &format!("{s}~")).unwrap().data[..3].to_vec();
        assert_eq!(c("#1;1;0;50;100"), [0, 0, 255]);
        assert_eq!(c("#1;1;120;50;100"), [255, 0, 0]);
        assert_eq!(c("#1;1;240;50;100"), [0, 255, 0]);
        assert_eq!(c("#1;2;50;0;100#2;2;1;1;1#1"), [128, 0, 255]);
        assert_eq!(c("#2"), [204, 33, 33]);
    }

    #[test]
    fn nonsense_ends_soon() {
        let start = std::time::Instant::now();
        assert!(read("", &"!99999999~$".repeat(200_000)).is_none());
        assert!(read("", &"!10000~-".repeat(3000)).is_none());
        assert!(read("", "\"1;1;999999;999999~").is_none());
        assert!(read("", &"-".repeat(1 << 20)).is_none());
        assert!(read("99999999999;;;;;;", "#;;;;;;;;;!;!!\"\"#99999;2;999;999;999~").is_some());
        assert!(start.elapsed().as_secs() < 20, "took {:?}", start.elapsed());
    }
}
