//! Pictures: a canvas of anti-aliased lines and fills, painted as RGBA, sent
//! with the Kitty graphics protocol and placed by Unicode placeholders. A placeholder
//! is a character, so a picture sits among text and moves with it. First
//! drawn for rex-acp, whose charts these are.

use std::hash::{DefaultHasher, Hash, Hasher};

/// What a placeholder cell is.
const PLACEHOLDER: char = '\u{10EEEE}';

pub type Rgb = (u8, u8, u8);
pub type Point = (f64, f64);

/// How a line is drawn: its width, colour and opacity.
#[derive(Clone, Copy, Debug)]
pub struct Pen {
    pub width: f64,
    pub rgb: Rgb,
    pub a: f64,
}

/// Whether the terminal draws Kitty images placed by placeholders: Rex,
/// Ghostty and Kitty do. `TALLY_GRAPHICS=0` turns pictures off, `=1` on.
pub fn supported() -> bool {
    match std::env::var("TALLY_GRAPHICS").ok().as_deref() {
        Some("0" | "off" | "no") => return false,
        Some("1" | "on" | "yes") => return true,
        _ => {}
    }
    std::env::var("TERM_PROGRAM")
        .is_ok_and(|p| matches!(p.to_lowercase().as_str(), "rex" | "ghostty" | "kitty"))
}

/// One shape on a canvas.
#[derive(Clone, Debug)]
enum Shape {
    Block {
        from: Point,
        to: Point,
        r: f64,
        rgb: Rgb,
        a: f64,
    },
    Stroke {
        segments: Vec<(Point, Point)>,
        pen: Pen,
    },
    Area {
        points: Vec<Point>,
        base: f64,
        rgb: Rgb,
        a: f64,
    },
}

/// A drawing, kept as its shapes: whether it changed is known without
/// painting it, and painting is most of the work.
#[derive(Clone, Debug)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    shapes: Vec<Shape>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            shapes: Vec::new(),
        }
    }

    /// Fills the rectangle from (x0, y0) to (x1, y1), its edges anti-aliased.
    pub fn rect(&mut self, from: Point, to: Point, rgb: Rgb, a: f64) {
        self.block(from, to, 0.0, rgb, a);
    }

    /// The same with its top corners rounded by `r`.
    pub fn block(&mut self, from: Point, to: Point, r: f64, rgb: Rgb, a: f64) {
        self.shapes.push(Shape::Block {
            from,
            to,
            r,
            rgb,
            a,
        });
    }

    /// Strokes the segments with round ends, as one shape, so where they meet
    /// isn't painted twice.
    pub fn stroke(&mut self, segments: Vec<(Point, Point)>, pen: Pen) {
        self.shapes.push(Shape::Stroke { segments, pen });
    }

    /// A line through `points`.
    pub fn line(&mut self, points: &[Point], pen: Pen) {
        let segments: Vec<_> = match points {
            [] => return,
            [p] => vec![(*p, *p)],
            _ => points.windows(2).map(|p| (p[0], p[1])).collect(),
        };
        self.stroke(segments, pen);
    }

    pub fn dot(&mut self, at: Point, width: f64, rgb: Rgb, a: f64) {
        self.stroke(vec![(at, at)], Pen { width, rgb, a });
    }

    /// A dashed line from `p0` to `p1`: `dash` on, `gap` off.
    pub fn dashed(&mut self, p0: Point, p1: Point, (dash, gap): (f64, f64), pen: Pen) {
        let len = (p1.0 - p0.0).hypot(p1.1 - p0.1);
        if len <= 0.0 || dash + gap <= 0.0 {
            return;
        }
        let at = |d: f64| {
            (
                p0.0 + (p1.0 - p0.0) * d / len,
                p0.1 + (p1.1 - p0.1) * d / len,
            )
        };
        let mut segments = Vec::new();
        let mut d = 0.0;
        while d < len {
            segments.push((at(d), at((d + dash).min(len))));
            d += dash + gap;
        }
        self.stroke(segments, pen);
    }

    /// Fills from the line through `points` (left to right) down to `base`.
    pub fn area(&mut self, points: &[Point], base: f64, rgb: Rgb, a: f64) {
        self.shapes.push(Shape::Area {
            points: points.to_vec(),
            base,
            rgb,
            a,
        });
    }

    /// A pill from `x0` to `x1` with its middle at `y`.
    pub fn pill(&mut self, (x0, x1): (f64, f64), y: f64, thick: f64, rgb: Rgb, a: f64) {
        let half = thick / 2.0;
        let (l, r) = (x0 + half, (x1 - half).max(x0 + half));
        let pen = Pen {
            width: thick,
            rgb,
            a,
        };
        self.stroke(vec![((l, y), (r, y))], pen);
    }

    /// The same for two canvases that paint the same shapes.
    pub fn digest(&self) -> u64 {
        fn numbers(h: &mut DefaultHasher, all: &[f64]) {
            for v in all {
                v.to_bits().hash(h);
            }
        }
        let mut h = DefaultHasher::new();
        (self.w, self.h, self.shapes.len()).hash(&mut h);
        for shape in &self.shapes {
            std::mem::discriminant(shape).hash(&mut h);
            match shape {
                Shape::Block {
                    from,
                    to,
                    r,
                    rgb,
                    a,
                } => {
                    rgb.hash(&mut h);
                    numbers(&mut h, &[from.0, from.1, to.0, to.1, *r, *a]);
                }
                Shape::Stroke { segments, pen } => {
                    (segments.len(), pen.rgb).hash(&mut h);
                    numbers(&mut h, &[pen.width, pen.a]);
                    for (p, q) in segments {
                        numbers(&mut h, &[p.0, p.1, q.0, q.1]);
                    }
                }
                Shape::Area {
                    points,
                    base,
                    rgb,
                    a,
                } => {
                    (points.len(), rgb).hash(&mut h);
                    numbers(&mut h, &[*base, *a]);
                    for p in points {
                        numbers(&mut h, &[p.0, p.1]);
                    }
                }
            }
        }
        h.finish()
    }

    /// The same drawing at half the size: a quarter of the pixels to paint,
    /// send and show.
    pub fn half(&self) -> Self {
        let p = |p: Point| (p.0 / 2.0, p.1 / 2.0);
        let mut to = Self::new(self.w.div_ceil(2), self.h.div_ceil(2));
        to.shapes
            .extend(self.shapes.iter().map(|shape| match shape {
                Shape::Block {
                    from,
                    to,
                    r,
                    rgb,
                    a,
                } => Shape::Block {
                    from: p(*from),
                    to: p(*to),
                    r: r / 2.0,
                    rgb: *rgb,
                    a: *a,
                },
                Shape::Stroke { segments, pen } => Shape::Stroke {
                    segments: segments.iter().map(|s| (p(s.0), p(s.1))).collect(),
                    pen: Pen {
                        width: pen.width / 2.0,
                        ..*pen
                    },
                },
                Shape::Area {
                    points,
                    base,
                    rgb,
                    a,
                } => Shape::Area {
                    points: points.iter().map(|q| p(*q)).collect(),
                    base: base / 2.0,
                    rgb: *rgb,
                    a: *a,
                },
            }));
        to
    }

    pub fn paint(&self) -> Pixels {
        let mut px = Pixels::new(self.w, self.h);
        for shape in &self.shapes {
            match shape {
                Shape::Block {
                    from,
                    to,
                    r,
                    rgb,
                    a,
                } => px.block(*from, *to, *r, *rgb, *a),
                Shape::Stroke { segments, pen } => px.stroke(segments, *pen),
                Shape::Area {
                    points,
                    base,
                    rgb,
                    a,
                } => px.area(points, *base, *rgb, *a),
            }
        }
        px
    }
}

/// Pixels, straight (not premultiplied) RGBA, row by row from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Pixels {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Pixels {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            px: vec![0; w * h * 4],
        }
    }

    pub fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.w + x) * 4;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }

    /// Paints `rgb` over the pixel at (x, y) with opacity `a`.
    fn blend(&mut self, x: i64, y: i64, rgb: Rgb, a: f64) {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h || a <= 0.0 {
            return;
        }
        let a = a.min(1.0);
        let i = (y as usize * self.w + x as usize) * 4;
        // Most pixels are painted once or painted over whole: nothing to mix.
        if a >= 1.0 || self.px[i + 3] == 0 {
            self.px[i..i + 4].copy_from_slice(&[rgb.0, rgb.1, rgb.2, (a * 255.0).round() as u8]);
            return;
        }
        let below = f64::from(self.px[i + 3]) / 255.0;
        let out = a + below * (1.0 - a);
        for (k, c) in [rgb.0, rgb.1, rgb.2].into_iter().enumerate() {
            let d = f64::from(self.px[i + k]);
            self.px[i + k] = ((f64::from(c) * a + d * below * (1.0 - a)) / out).round() as u8;
        }
        self.px[i + 3] = (out * 255.0).round() as u8;
    }

    /// Fills the rectangle from (x0, y0) to (x1, y1), its edges anti-aliased
    /// and its top corners rounded by `r`.
    fn block(&mut self, (x0, y0): Point, (x1, y1): Point, r: f64, rgb: Rgb, a: f64) {
        let r = r.min((x1 - x0) / 2.0).min(y1 - y0).max(0.0);
        let (left, right, top) = (x0, x1, y0);
        let (x0, x1) = (x0.max(0.0), x1.min(self.w as f64));
        let (y0, y1) = (y0.max(0.0), y1.min(self.h as f64));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        for y in y0.floor() as i64..y1.ceil() as i64 {
            let cy = (y1.min(y as f64 + 1.0) - y0.max(y as f64)).clamp(0.0, 1.0);
            for x in x0.floor() as i64..x1.ceil() as i64 {
                let cx = (x1.min(x as f64 + 1.0) - x0.max(x as f64)).clamp(0.0, 1.0);
                let mut cover = cx * cy;
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                if r > 0.0 && py < top + r {
                    let mid = px.clamp(left + r, right - r);
                    let d = (px - mid).hypot(py - (top + r));
                    if px != mid {
                        cover *= (r + 0.5 - d).clamp(0.0, 1.0);
                    }
                }
                self.blend(x, y, rgb, a * cover);
            }
        }
    }

    /// Strokes the segments with round ends, as one shape, so where they meet
    /// isn't painted twice.
    fn stroke(&mut self, segments: &[(Point, Point)], pen: Pen) {
        let half = pen.width / 2.0;
        let pad = half + 1.0;
        let ends = || segments.iter().flat_map(|s| [s.0, s.1]);
        let low = |v: f64| (v - pad).floor().max(0.0) as usize;
        let high = |v: f64, max: usize| ((v + pad).ceil().max(0.0) as usize).min(max);
        let (left, right) = (
            low(ends().map(|p| p.0).fold(f64::MAX, f64::min)),
            high(ends().map(|p| p.0).fold(f64::MIN, f64::max), self.w),
        );
        let (top, bottom) = (
            low(ends().map(|p| p.1).fold(f64::MAX, f64::min)),
            high(ends().map(|p| p.1).fold(f64::MIN, f64::max), self.h),
        );
        if right <= left || bottom <= top {
            return;
        }
        let wide = right - left;
        let mut cover = vec![0f32; wide * (bottom - top)];
        for &((x0, y0), (x1, y1)) in segments {
            let (dx, dy) = (x1 - x0, y1 - y0);
            let len2 = dx * dx + dy * dy;
            for y in low(y0.min(y1))..high(y0.max(y1), self.h) {
                for x in low(x0.min(x1))..high(x0.max(x1), self.w) {
                    let (cx, cy) = (x as f64 + 0.5, y as f64 + 0.5);
                    let t = if len2 > 0.0 {
                        (((cx - x0) * dx + (cy - y0) * dy) / len2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let d = (cx - (x0 + t * dx)).hypot(cy - (y0 + t * dy));
                    let c = (half + 0.5 - d).clamp(0.0, 1.0) as f32;
                    let i = (y - top) * wide + x - left;
                    cover[i] = cover[i].max(c);
                }
            }
        }
        for (i, c) in cover.into_iter().enumerate() {
            if c > 0.0 {
                let (x, y) = (left + i % wide, top + i / wide);
                self.blend(x as i64, y as i64, pen.rgb, pen.a * f64::from(c));
            }
        }
    }

    /// Fills from the line through `points` (left to right) down to `base`.
    fn area(&mut self, points: &[Point], base: f64, rgb: Rgb, a: f64) {
        let (Some(first), Some(last)) = (points.first(), points.last()) else {
            return;
        };
        for x in first.0.floor().max(0.0) as i64..last.0.ceil() as i64 {
            let (l, r) = ((x as f64).max(first.0), (x as f64 + 1.0).min(last.0));
            if r > l {
                let top = interpolate(points, (l + r) / 2.0);
                self.block((l, top), (r, base), 0.0, rgb, a);
            }
        }
    }
}

/// The line through `points` (sorted by x) at `x`, flat past either end.
pub fn interpolate(points: &[Point], x: f64) -> f64 {
    let i = points.partition_point(|p| p.0 < x);
    let Some(&(x1, y1)) = points.get(i) else {
        return points.last().map_or(0.0, |p| p.1);
    };
    let Some(&(x0, y0)) = i.checked_sub(1).and_then(|i| points.get(i)) else {
        return y1;
    };
    if x1 <= x0 {
        y1
    } else {
        y0 + (y1 - y0) * (x - x0) / (x1 - x0)
    }
}

/// The escapes that send `px` as image `id`, to fill `cols` by `rows`
/// cells wherever its placeholders are. Compressed, since a drawing of flat
/// colours shrinks some fiftyfold and is sent again whenever it changes.
pub fn transmit(id: u8, px: &Pixels, cols: usize, rows: usize) -> String {
    let data = base64(&miniz_oxide::deflate::compress_to_vec_zlib(&px.px, 3));
    let mut out = String::new();
    let chunks: Vec<&[u8]> = data.as_bytes().chunks(4096).collect();
    for (n, chunk) in chunks.iter().enumerate() {
        let more = u8::from(n + 1 < chunks.len());
        let head = if n == 0 {
            let (w, h) = (px.w, px.h);
            format!("a=T,U=1,f=32,o=z,s={w},v={h},i={id},c={cols},r={rows},q=2,m={more}")
        } else {
            format!("m={more}")
        };
        out.push_str("\x1b_G");
        out.push_str(&head);
        out.push(';');
        out.extend(chunk.iter().map(|b| char::from(*b)));
        out.push_str("\x1b\\");
    }
    out
}

/// The escape that deletes image `id` and frees its pixels.
pub fn delete(id: u8) -> String {
    format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\")
}

/// The most rows and columns a picture may have: a placeholder names its
/// own with one of these many marks.
pub const MOST: usize = DIACRITICS.len();

/// The cell that shows the part of an image at `row` and `col`. Its colour
/// says which image.
pub fn placeholder(row: usize, col: usize) -> [char; 3] {
    [
        PLACEHOLDER,
        DIACRITICS[row.min(MOST - 1)],
        DIACRITICS[col.min(MOST - 1)],
    ]
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let byte = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
        let n = byte(0) << 16 | byte(1) << 8 | byte(2);
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                char::from(ABC[(n >> (18 - 6 * i) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

/// The combining marks that number a placeholder's row and column, from
/// Kitty's `gen/rowcolumn-diacritics.txt`.
#[rustfmt::skip]
const DIACRITICS: [char; 297] = [
    '\u{0305}', '\u{030D}', '\u{030E}', '\u{0310}', '\u{0312}', '\u{033D}', '\u{033E}', '\u{033F}', 
    '\u{0346}', '\u{034A}', '\u{034B}', '\u{034C}', '\u{0350}', '\u{0351}', '\u{0352}', '\u{0357}', 
    '\u{035B}', '\u{0363}', '\u{0364}', '\u{0365}', '\u{0366}', '\u{0367}', '\u{0368}', '\u{0369}', 
    '\u{036A}', '\u{036B}', '\u{036C}', '\u{036D}', '\u{036E}', '\u{036F}', '\u{0483}', '\u{0484}', 
    '\u{0485}', '\u{0486}', '\u{0487}', '\u{0592}', '\u{0593}', '\u{0594}', '\u{0595}', '\u{0597}', 
    '\u{0598}', '\u{0599}', '\u{059C}', '\u{059D}', '\u{059E}', '\u{059F}', '\u{05A0}', '\u{05A1}', 
    '\u{05A8}', '\u{05A9}', '\u{05AB}', '\u{05AC}', '\u{05AF}', '\u{05C4}', '\u{0610}', '\u{0611}', 
    '\u{0612}', '\u{0613}', '\u{0614}', '\u{0615}', '\u{0616}', '\u{0617}', '\u{0657}', '\u{0658}', 
    '\u{0659}', '\u{065A}', '\u{065B}', '\u{065D}', '\u{065E}', '\u{06D6}', '\u{06D7}', '\u{06D8}', 
    '\u{06D9}', '\u{06DA}', '\u{06DB}', '\u{06DC}', '\u{06DF}', '\u{06E0}', '\u{06E1}', '\u{06E2}', 
    '\u{06E4}', '\u{06E7}', '\u{06E8}', '\u{06EB}', '\u{06EC}', '\u{0730}', '\u{0732}', '\u{0733}', 
    '\u{0735}', '\u{0736}', '\u{073A}', '\u{073D}', '\u{073F}', '\u{0740}', '\u{0741}', '\u{0743}', 
    '\u{0745}', '\u{0747}', '\u{0749}', '\u{074A}', '\u{07EB}', '\u{07EC}', '\u{07ED}', '\u{07EE}', 
    '\u{07EF}', '\u{07F0}', '\u{07F1}', '\u{07F3}', '\u{0816}', '\u{0817}', '\u{0818}', '\u{0819}', 
    '\u{081B}', '\u{081C}', '\u{081D}', '\u{081E}', '\u{081F}', '\u{0820}', '\u{0821}', '\u{0822}', 
    '\u{0823}', '\u{0825}', '\u{0826}', '\u{0827}', '\u{0829}', '\u{082A}', '\u{082B}', '\u{082C}', 
    '\u{082D}', '\u{0951}', '\u{0953}', '\u{0954}', '\u{0F82}', '\u{0F83}', '\u{0F86}', '\u{0F87}', 
    '\u{135D}', '\u{135E}', '\u{135F}', '\u{17DD}', '\u{193A}', '\u{1A17}', '\u{1A75}', '\u{1A76}', 
    '\u{1A77}', '\u{1A78}', '\u{1A79}', '\u{1A7A}', '\u{1A7B}', '\u{1A7C}', '\u{1B6B}', '\u{1B6D}', 
    '\u{1B6E}', '\u{1B6F}', '\u{1B70}', '\u{1B71}', '\u{1B72}', '\u{1B73}', '\u{1CD0}', '\u{1CD1}', 
    '\u{1CD2}', '\u{1CDA}', '\u{1CDB}', '\u{1CE0}', '\u{1DC0}', '\u{1DC1}', '\u{1DC3}', '\u{1DC4}', 
    '\u{1DC5}', '\u{1DC6}', '\u{1DC7}', '\u{1DC8}', '\u{1DC9}', '\u{1DCB}', '\u{1DCC}', '\u{1DD1}', 
    '\u{1DD2}', '\u{1DD3}', '\u{1DD4}', '\u{1DD5}', '\u{1DD6}', '\u{1DD7}', '\u{1DD8}', '\u{1DD9}', 
    '\u{1DDA}', '\u{1DDB}', '\u{1DDC}', '\u{1DDD}', '\u{1DDE}', '\u{1DDF}', '\u{1DE0}', '\u{1DE1}', 
    '\u{1DE2}', '\u{1DE3}', '\u{1DE4}', '\u{1DE5}', '\u{1DE6}', '\u{1DFE}', '\u{20D0}', '\u{20D1}', 
    '\u{20D4}', '\u{20D5}', '\u{20D6}', '\u{20D7}', '\u{20DB}', '\u{20DC}', '\u{20E1}', '\u{20E7}', 
    '\u{20E9}', '\u{20F0}', '\u{2CEF}', '\u{2CF0}', '\u{2CF1}', '\u{2DE0}', '\u{2DE1}', '\u{2DE2}', 
    '\u{2DE3}', '\u{2DE4}', '\u{2DE5}', '\u{2DE6}', '\u{2DE7}', '\u{2DE8}', '\u{2DE9}', '\u{2DEA}', 
    '\u{2DEB}', '\u{2DEC}', '\u{2DED}', '\u{2DEE}', '\u{2DEF}', '\u{2DF0}', '\u{2DF1}', '\u{2DF2}', 
    '\u{2DF3}', '\u{2DF4}', '\u{2DF5}', '\u{2DF6}', '\u{2DF7}', '\u{2DF8}', '\u{2DF9}', '\u{2DFA}', 
    '\u{2DFB}', '\u{2DFC}', '\u{2DFD}', '\u{2DFE}', '\u{2DFF}', '\u{A66F}', '\u{A67C}', '\u{A67D}', 
    '\u{A6F0}', '\u{A6F1}', '\u{A8E0}', '\u{A8E1}', '\u{A8E2}', '\u{A8E3}', '\u{A8E4}', '\u{A8E5}', 
    '\u{A8E6}', '\u{A8E7}', '\u{A8E8}', '\u{A8E9}', '\u{A8EA}', '\u{A8EB}', '\u{A8EC}', '\u{A8ED}', 
    '\u{A8EE}', '\u{A8EF}', '\u{A8F0}', '\u{A8F1}', '\u{AAB0}', '\u{AAB2}', '\u{AAB3}', '\u{AAB7}', 
    '\u{AAB8}', '\u{AABE}', '\u{AABF}', '\u{AAC1}', '\u{FE20}', '\u{FE21}', '\u{FE22}', '\u{FE23}', 
    '\u{FE24}', '\u{FE25}', '\u{FE26}', '\u{10A0F}', '\u{10A38}', '\u{1D185}', '\u{1D186}', '\u{1D187}', 
    '\u{1D188}', '\u{1D189}', '\u{1D1AA}', '\u{1D1AB}', '\u{1D1AC}', '\u{1D1AD}', '\u{1D242}', '\u{1D243}', 
    '\u{1D244}',
];

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Rgb = (255, 255, 255);

    #[test]
    fn a_line_covers_its_pixels_and_not_its_neighbours() {
        let mut c = Canvas::new(20, 10);
        let pen = Pen {
            width: 2.0,
            rgb: WHITE,
            a: 1.0,
        };
        c.line(&[(0.0, 5.0), (20.0, 5.0)], pen);
        let c = c.paint();
        assert_eq!((c.pixel(10, 4)[3], c.pixel(10, 5)[3]), (255, 255));
        assert_eq!(c.pixel(10, 1)[3], 0);
    }

    #[test]
    fn an_area_fills_under_its_line_only() {
        let mut c = Canvas::new(10, 10);
        c.area(&[(0.0, 8.0), (10.0, 2.0)], 10.0, WHITE, 1.0);
        let c = c.paint();
        assert_eq!(c.pixel(9, 9)[3], 255);
        assert_eq!(c.pixel(1, 3)[3], 0);
        // At x 5.5 the line is at y 4.7: the pixel from 4 to 5 is 30% under it.
        assert!((1..255).contains(&c.pixel(5, 4)[3]), "anti-aliased");
    }

    #[test]
    fn a_block_has_round_shoulders_and_square_feet() {
        let mut c = Canvas::new(20, 20);
        c.block((0.0, 0.0), (20.0, 20.0), 6.0, WHITE, 1.0);
        let c = c.paint();
        assert_eq!(c.pixel(0, 0)[3], 0);
        assert_eq!((c.pixel(10, 0)[3], c.pixel(0, 19)[3]), (255, 255));
    }

    #[test]
    fn blending_mixes_colour_by_opacity() {
        let mut c = Pixels::new(1, 1);
        c.blend(0, 0, (0, 0, 0), 1.0);
        c.blend(0, 0, (200, 100, 0), 0.5);
        assert_eq!(c.pixel(0, 0), [100, 50, 0, 255]);
    }

    #[test]
    fn a_canvas_tells_a_change_without_being_painted() {
        let pen = Pen {
            width: 2.0,
            rgb: WHITE,
            a: 1.0,
        };
        let canvas = |x: f64, a: f64| {
            let mut c = Canvas::new(20, 20);
            c.block((x, 0.0), (20.0, 20.0), 2.0, WHITE, a);
            c.line(&[(0.0, x), (9.0, 9.0)], pen);
            c.area(&[(0.0, x), (9.0, 9.0)], 20.0, WHITE, a);
            c
        };
        let first = canvas(1.0, 0.5).digest();
        assert_eq!(first, canvas(1.0, 0.5).digest());
        for other in [canvas(1.5, 0.5), canvas(1.0, 0.6), Canvas::new(20, 20)] {
            assert_ne!(first, other.digest());
        }
    }

    #[test]
    fn bytes_go_as_base64() {
        assert_eq!(base64(b"any carnal pleas"), "YW55IGNhcm5hbCBwbGVhcw==");
        assert_eq!(base64(b"sure"), "c3VyZQ==");
        assert_eq!(base64(b"sur"), "c3Vy");
    }

    #[test]
    fn a_picture_goes_in_chunks_that_say_whether_more_come() {
        // Noise, so it stays large when compressed.
        let mut c = Pixels::new(80, 40);
        let mut n = 1u32;
        for b in &mut c.px {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *b = (n >> 24) as u8;
        }
        let out = transmit(7, &c, 8, 2);
        assert!(out.starts_with("\x1b_Ga=T,U=1,f=32,o=z,s=80,v=40,i=7,c=8,r=2,q=2,m=1;"));
        assert!(out.contains("\x1b_Gm=0;") && out.ends_with("\x1b\\"));
    }
}
