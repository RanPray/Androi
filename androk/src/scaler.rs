//! The picture scaler (AppleM2ScalerCSCDriver), which VideoToolbox's pixel transfer, CoreMedia and apps' video players
//! drive through IOSurfaceAccelerator: it copies a rectangle of one surface into a rectangle of another, scaled, mirrored,
//! turned, and between YCbCr and RGB. The CPU does it here, before the call returns. After iDroid's kernel/scaler.cpp
//! (GPL-3.0); the request is the same in iOS 18.7.2 and 27.3.
use crate::iosurface::{self, Props, BAD_ARGUMENT, NOT_FOUND, UNSUPPORTED};

/// The request of selector 1: both surfaces' ids at 0, the transform at 0x20, the source's rectangle at 0x28 (16.16 in 64
/// bits: x, y, width, height), the destination's at 0x60 (32 bits each, pixels). A width of 0 is the whole surface.
pub const REQUEST: usize = 0x1b0;
/// The transform: mirrored left to right, top to bottom, then a quarter turn clockwise.
const MIRROR_X: u32 = 1;
const MIRROR_Y: u32 = 2;
const TURN: u32 = 4;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind { Rgb([usize; 4]), Yuv { ten: bool, full: bool } } // the byte of r, g, b, a in a pixel
fn kind(fmt: u32) -> Option<Kind> {
    Some(match &fmt.to_be_bytes() {
        b"BGRA" => Kind::Rgb([2, 1, 0, 3]),
        b"RGBA" => Kind::Rgb([0, 1, 2, 3]),
        [0, 0, 0, 0x20] => Kind::Rgb([1, 2, 3, 0]), // kCVPixelFormatType_32ARGB
        b"420v" => Kind::Yuv { ten: false, full: false },
        b"420f" => Kind::Yuv { ten: false, full: true },
        b"x420" => Kind::Yuv { ten: true, full: false },
        b"xf20" => Kind::Yuv { ten: true, full: true },
        _ => return None,
    })
}

#[derive(Clone, Copy, Default)]
struct Plane { at: u64, bpr: usize, w: usize, h: usize, bpe: usize }
struct Image { kind: Kind, w: f64, h: f64, pl: [Plane; 2] }
impl Image {
    fn yuv(&self) -> bool { matches!(self.kind, Kind::Yuv { .. }) }
    fn planes(&self) -> usize { if self.yuv() { 2 } else { 1 } }
}

/// A surface the scaler reads and writes: linear, of a format above, each row inside its allocation.
fn image(p: &Props, at: u64) -> Option<Image> {
    let kind = kind(p.fmt)?;
    if p.w == 0 || p.h == 0 || p.w > 16384 || p.h > 16384 { return None; }
    let mut pl = [Plane::default(); 2];
    let mut plane = |i: usize, w: u64, h: u64, bpe: u64, bpr: u64, offset: u64| {
        let end = (h - 1).checked_mul(bpr)?.checked_add(w * bpe)?.checked_add(offset)?;
        if bpr < w * bpe || end > p.alloc { return None; }
        pl[i] = Plane { at: at + offset, bpr: bpr as usize, w: w as usize, h: h as usize, bpe: bpe as usize };
        Some(())
    };
    match kind {
        Kind::Rgb(_) => {
            if p.nplanes != 0 || (p.bpe, p.ew, p.eh) != (4, 1, 1) { return None; }
            plane(0, p.w, p.h, 4, p.bpr, p.offset)?;
        }
        Kind::Yuv { ten, .. } => {
            if p.nplanes != 2 { return None; }
            for i in 0..2 {
                let s = &p.planes[i];
                let (w, h) = (p.w.div_ceil(1 + i as u64), p.h.div_ceil(1 + i as u64));
                let bpe = (1 + i as u64) << ten as u32;
                if (s.bpe as u64, s.ew, s.eh) != (bpe, 1, 1) || s.w < w || s.h < h { return None; }
                plane(i, w, h, bpe, s.bpr, s.offset)?;
            }
        }
    }
    Some(Image { kind, w: p.w as f64, h: p.h as f64, pl })
}

/// Luma's shares of red and blue: BT.709 for high definition, BT.601 below, as CoreVideo takes a buffer without a matrix.
fn shares(m: &Image) -> (f64, f64) { if m.h >= 720.0 || m.w >= 1280.0 { (0.2126, 0.0722) } else { (0.299, 0.114) } }
/// Black, Y's span, the centre and the span of Cb and Cr, as parts of the largest code.
fn levels(m: &Image) -> [f64; 4] {
    let Kind::Yuv { ten, full } = m.kind else { return [0.0, 1.0, 0.0, 1.0] };
    let u = if ten { 4.0 / 1023.0 } else { 1.0 / 255.0 };
    if full { [0.0, 1.0, 128.0 * u, 1.0] } else { [16.0 * u, 219.0 * u, 128.0 * u, 224.0 * u] }
}
/// One colour, 0 to 1 a component, from the source's to the destination's.
fn convert(s: &Image, d: &Image, mut c: [f64; 3]) -> [f64; 3] {
    if s.yuv() {
        let l = levels(s);
        c = [(c[0] - l[0]) / l[1], (c[1] - l[2]) / l[3], (c[2] - l[2]) / l[3]];
    }
    if s.yuv() && !d.yuv() {
        let (kr, kb) = shares(s);
        let (r, b) = (c[0] + 2.0 * (1.0 - kr) * c[2], c[0] + 2.0 * (1.0 - kb) * c[1]);
        c = [r, (c[0] - kr * r - kb * b) / (1.0 - kr - kb), b];
    } else if !s.yuv() && d.yuv() {
        let (kr, kb) = shares(d);
        let y = kr * c[0] + (1.0 - kr - kb) * c[1] + kb * c[2];
        c = [y, (c[2] - y) / (2.0 * (1.0 - kb)), (c[0] - y) / (2.0 * (1.0 - kr))];
    }
    if d.yuv() {
        let l = levels(d);
        c = [c[0] * l[1] + l[0], c[1] * l[3] + l[2], c[2] * l[3] + l[2]];
    }
    c
}

/// Between which two texels of a source line an output lies, and how far to the second.
#[derive(Clone, Copy)]
struct Tap { lo: usize, hi: usize, by: f32 }
fn taps(n: usize, first: f64, step: f64, size: usize) -> Vec<Tap> {
    (0..n).map(|i| {
        let p = ((first + i as f64 * step) * 256.0).round() as i64;
        let at = |v: i64| v.clamp(0, size as i64 - 1) as usize;
        Tap { lo: at(p >> 8), hi: at((p >> 8) + 1), by: (p & 255) as f32 / 256.0 }
    }).collect()
}

/// A row of a plane; the planes were checked to lie in their surfaces, which the caller holds.
fn row(p: &Plane, y: usize) -> &'static [u8] { unsafe { std::slice::from_raw_parts((p.at + (y * p.bpr) as u64) as *const u8, p.w * p.bpe) } }
#[allow(clippy::mut_from_ref)]
fn row_mut(p: &Plane, y: usize) -> &'static mut [u8] { unsafe { std::slice::from_raw_parts_mut((p.at + (y * p.bpr) as u64) as *mut u8, p.w * p.bpe) } }

/// One source row, filtered along x: a component's values in 0 to 1. `at` is its byte (or 10-bit word) in the texel.
fn filter(src: &[u8], bpe: usize, at: usize, ten: bool, xs: &[Tap], out: &mut [f32]) {
    if ten {
        let v = |x: usize| (u16::from_le_bytes([src[x * bpe + 2 * at], src[x * bpe + 2 * at + 1]]) >> 6) as f32;
        for (o, t) in out.iter_mut().zip(xs) { let a = v(t.lo); *o = (a + (v(t.hi) - a) * t.by) * (1.0 / 1023.0); }
    } else {
        let v = |x: usize| src[x * bpe + at] as f32;
        for (o, t) in out.iter_mut().zip(xs) { let a = v(t.lo); *o = (a + (v(t.hi) - a) * t.by) * (1.0 / 255.0); }
    }
}

/// `part` over the rows from..to: on several threads where there is much to do.
fn in_parts(from: usize, to: usize, pixels: usize, part: impl Fn(usize, usize) + Sync) {
    let n = if pixels < 200_000 { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4) };
    let each = (to - from).div_ceil(n);
    std::thread::scope(|s| {
        for i in 1..n {
            let (a, b, part) = (from + i * each, (from + (i + 1) * each).min(to), &part);
            // One that cannot start: this thread does its rows.
            if a < b && std::thread::Builder::new().stack_size(128 << 10).spawn_scoped(s, move || part(a, b)).is_err() { part(a, b); }
        }
        part(from, (from + each).min(to));
    });
}

/// Rows for columns, for a quarter turn.
fn turned(m: &Image) -> (Image, Vec<Vec<u8>>) {
    let mut t = Image { kind: m.kind, w: m.h, h: m.w, pl: m.pl };
    let mem = (0..m.planes()).map(|i| {
        let p = m.pl[i];
        let mut v = vec![0u8; p.w * p.h * p.bpe];
        for y in 0..p.h {
            for (x, texel) in row(&p, y).chunks_exact(p.bpe).enumerate() { v[(x * p.h + y) * p.bpe..][..p.bpe].copy_from_slice(texel); }
        }
        t.pl[i] = Plane { at: v.as_ptr() as u64, bpr: p.h * p.bpe, w: p.h, h: p.w, bpe: p.bpe };
        v
    }).collect();
    (t, mem)
}

/// `from` (x, y, width, height) of `s` into `to` of `d`; both rectangles lie in their images.
fn copy(s: &Image, from: [f64; 4], d: &Image, to: [usize; 4], transform: u32) {
    if transform & TURN != 0 {
        // The turn takes the picture's left edge to the top: rows for columns, then what was its height runs from the right.
        let (t, _mem) = turned(s);
        let m = if transform & MIRROR_Y != 0 { 0 } else { MIRROR_X } | if transform & MIRROR_X != 0 { MIRROR_Y } else { 0 };
        return copy(&t, [from[1], from[0], from[3], from[2]], d, to, m);
    }
    let base = convert(s, d, [0.0; 3]);
    let m: [[f32; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| {
        let mut one = [0.0; 3];
        one[j] = 1.0;
        (convert(s, d, one)[i] - base[i]) as f32
    }));
    let base = base.map(|v| v as f32);
    for (di, out) in d.pl.iter().enumerate().take(d.planes()) {
        // The destination's pixels one texel of this plane stands for, and the texels the rectangle covers.
        let (ex, ey) = (d.w / out.w as f64, d.h / out.h as f64);
        let span = |at: usize, len: usize, e: f64, size: usize| ((at as f64 / e) as usize, (((at + len) as f64 / e).ceil() as usize).min(size));
        let ((x0, x1), (y0, y1)) = (span(to[0], to[2], ex, out.w), span(to[1], to[3], ey, out.h));
        if x0 >= x1 || y0 >= y1 { continue; }
        // Where in a source plane an output's centre lies, along one axis.
        let along = |first: usize, n: usize, e: f64, at: usize, len: usize, mirror: bool, src: (f64, f64), r: f64, size: usize| {
            let (mut u, mut du) = (((first as f64 + 0.5) * e - at as f64) / len as f64, e / len as f64);
            if mirror { (u, du) = (1.0 - u, -du); }
            taps(n, (src.0 + u * src.1) * r - 0.5, du * src.1 * r, size)
        };
        let axes: Vec<(Vec<Tap>, Vec<Tap>)> = s.pl[..s.planes()].iter().map(|p| (
            along(x0, x1 - x0, ex, to[0], to[2], transform & MIRROR_X != 0, (from[0], from[2]), p.w as f64 / s.w, p.w),
            along(y0, y1 - y0, ey, to[1], to[3], transform & MIRROR_Y != 0, (from[1], from[3]), p.h as f64 / s.h, p.h),
        )).collect();
        let (wide, pixels) = (x1 - x0, (x1 - x0) * (y1 - y0));
        // As it is: the rows' bytes.
        if s.kind == d.kind {
            let (xs, ys) = &axes[di];
            if xs.iter().enumerate().all(|(i, t)| t.by == 0.0 && t.lo == xs[0].lo + i) && ys.iter().all(|t| t.by == 0.0) {
                in_parts(y0, y1, pixels / 4, |a, b| for y in a..b {
                    row_mut(out, y)[x0 * out.bpe..x1 * out.bpe].copy_from_slice(&row(&s.pl[di], ys[y - y0].lo)[xs[0].lo * out.bpe..][..wide * out.bpe]);
                });
                continue;
            }
        }
        // The components this plane is made of: each one's source plane and place in the texel.
        let ten = matches!(s.kind, Kind::Yuv { ten: true, .. });
        let parts: Vec<Option<(usize, usize)>> = match s.kind {
            Kind::Rgb(b) => b.iter().map(|&b| Some((0, b))).collect(),
            // From YCbCr to YCbCr a plane takes from its own kind only.
            Kind::Yuv { .. } => vec![(!d.yuv() || di == 0).then_some((0, 0)), (!d.yuv() || di == 1).then_some((1, 0)), (!d.yuv() || di == 1).then_some((1, 1)), None],
        };
        in_parts(y0, y1, pixels, |a, b| {
            // A component's last two source rows, filtered along x: an enlarged picture takes each more than once.
            let mut kept: Vec<[(usize, Vec<f32>); 2]> = parts.iter().map(|_| [(usize::MAX, vec![0.0; wide]), (usize::MAX, vec![0.0; wide])]).collect();
            let mut v: [Vec<f32>; 4] = std::array::from_fn(|i| vec![if i == 3 { 1.0 } else { 0.0 }; wide]);
            for y in a..b {
                for (c, part) in parts.iter().enumerate() {
                    let Some((pi, at)) = *part else { continue };
                    let (p, (xs, ys)) = (&s.pl[pi], &axes[pi]);
                    let t = ys[y - y0];
                    for sy in [t.lo, t.hi] {
                        let k = &mut kept[c][sy & 1];
                        if k.0 != sy { filter(row(p, sy), p.bpe, at, ten, xs, &mut k.1); k.0 = sy; }
                    }
                    let (lo, hi) = (&kept[c][t.lo & 1].1, &kept[c][t.hi & 1].1);
                    for ((o, l), h) in v[c].iter_mut().zip(lo).zip(hi) { *o = l + (h - l) * t.by; }
                }
                let line = &mut row_mut(out, y)[x0 * out.bpe..x1 * out.bpe];
                let mixed = |i: usize, x: usize| m[i][0] * v[0][x] + m[i][1] * v[1][x] + m[i][2] * v[2][x] + base[i];
                // A cast holds to the type's range.
                match d.kind {
                    Kind::Rgb(at) => for (x, q) in line.chunks_exact_mut(4).enumerate() {
                        for i in 0..3 { q[at[i]] = (mixed(i, x) * 255.0 + 0.5) as u8; }
                        q[at[3]] = (v[3][x] * 255.0 + 0.5) as u8;
                    },
                    Kind::Yuv { ten: false, .. } => for (x, q) in line.chunks_exact_mut(1 + di).enumerate() {
                        for (i, q) in q.iter_mut().enumerate() { *q = (mixed(di + i, x) * 255.0 + 0.5) as u8; }
                    },
                    Kind::Yuv { ten: true, .. } => for (x, q) in line.chunks_exact_mut(2 + 2 * di).enumerate() {
                        for (i, q) in q.chunks_exact_mut(2).enumerate() { q.copy_from_slice(&(((mixed(di + i, x) * 1023.0 + 0.5) as u16).min(1023) << 6).to_le_bytes()); }
                    },
                }
            }
        });
    }
}

fn name(fmt: u32) -> String { fmt.to_be_bytes().iter().map(|&b| if b.is_ascii_graphic() { b as char } else { '.' }).collect() }

/// A transfer. What it cannot do it refuses, and the caller takes its own way (the CPU's, or Metal's).
pub fn transfer(b: &[u8], log: &dyn Fn(&str)) -> Result<(), i32> {
    if b.len() < REQUEST { return Err(BAD_ARGUMENT); }
    let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let u64_at = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    let ids = [u32_at(0), u32_at(4)];
    // Held for the copy: another thread may let go of them.
    if !iosurface::retain(ids[0]) { return Err(NOT_FOUND); }
    let r = if iosurface::retain(ids[1]) {
        let r = between(ids, u64_at(0x20) as u32 & 0x1f, std::array::from_fn(|i| u64_at(0x28 + 8 * i) as f64 / 65536.0), std::array::from_fn(|i| u32_at(0x60 + 4 * i) as usize), log);
        iosurface::release(ids[1]);
        r
    } else { Err(NOT_FOUND) };
    iosurface::release(ids[0]);
    r
}
fn between(ids: [u32; 2], transform: u32, mut from: [f64; 4], mut to: [usize; 4], log: &dyn Fn(&str)) -> Result<(), i32> {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static SAID: AtomicU32 = AtomicU32::new(0);
    let ((sp, sat), (dp, dat)) = (iosurface::pixels(ids[0]).ok_or(NOT_FOUND)?, iosurface::pixels_mut(ids[1]).ok_or(NOT_FOUND)?);
    let told = format!("{}x{} {} to {}x{} {}, transform {transform:#x}", sp.w, sp.h, name(sp.fmt), dp.w, dp.h, name(dp.fmt));
    let say = |what: &str| if SAID.fetch_add(1, Relaxed) < 8 { log(&format!("androk: the scaler: {told}{what}")); };
    let (Some(s), Some(d), true) = (image(&sp, sat), image(&dp, dat), transform & !(MIRROR_X | MIRROR_Y | TURN) == 0) else {
        say(": not one it does");
        return Err(UNSUPPORTED);
    };
    if from[2] <= 0.0 || from[3] <= 0.0 { from = [0.0, 0.0, s.w, s.h]; }
    if to[2] == 0 || to[3] == 0 { to = [0, 0, dp.w as usize, dp.h as usize]; }
    if from[0] + from[2] > s.w + 0.5 || from[1] + from[3] > s.h + 0.5 || to[0] >= dp.w as usize || to[1] >= dp.h as usize {
        say(": a rectangle outside its surface");
        return Err(BAD_ARGUMENT);
    }
    to[2] = to[2].min(dp.w as usize - to[0]);
    to[3] = to[3].min(dp.h as usize - to[1]);
    let t0 = std::time::Instant::now();
    copy(&s, from, &d, to, transform);
    iosurface::written(ids[1]);
    say(&format!(": {} us", t0.elapsed().as_micros()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of its own memory, whose pixels `f` gives (r, g, b), as BGRA.
    fn bgra(w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> (Props, Vec<u8>) {
        let mut p = Props { w: w as u64, h: h as u64, fmt: u32::from_be_bytes(*b"BGRA"), ..Props::default() };
        assert!(iosurface::layout(&mut p));
        let mut v = vec![0u8; p.alloc as usize];
        for y in 0..h { for x in 0..w { let [r, g, b] = f(x, y); v[y * p.bpr as usize + 4 * x..][..4].copy_from_slice(&[b, g, r, 255]); } }
        (p, v)
    }
    fn empty(w: usize, h: usize, fmt: &[u8; 4]) -> (Props, Vec<u8>) {
        let mut p = Props { w: w as u64, h: h as u64, fmt: u32::from_be_bytes(*fmt), ..Props::default() };
        assert!(iosurface::layout(&mut p));
        (p, vec![0; p.alloc as usize])
    }
    fn run(s: &(Props, Vec<u8>), d: &mut (Props, Vec<u8>), transform: u32) {
        let (si, di) = (image(&s.0, s.1.as_ptr() as u64).unwrap(), image(&d.0, d.1.as_mut_ptr() as u64).unwrap());
        copy(&si, [0.0, 0.0, si.w, si.h], &di, [0, 0, d.0.w as usize, d.0.h as usize], transform);
    }
    fn pixel(p: &(Props, Vec<u8>), x: usize, y: usize) -> [u8; 3] { let q = &p.1[y * p.0.bpr as usize + 4 * x..]; [q[2], q[1], q[0]] }

    /// Red, green, blue and grey quarters come back through every YCbCr format, and at another size.
    #[test]
    fn colours_survive_a_video_format() {
        let quarter = |x: usize, y: usize, w: usize, h: usize| [[220, 30, 30], [30, 200, 30], [30, 30, 210], [128, 128, 128]][(x >= w / 2) as usize + 2 * (y >= h / 2) as usize];
        for (w, h) in [(64, 48), (1280, 720)] {
            let s = bgra(w, h, |x, y| quarter(x, y, w, h));
            for fmt in [b"420v", b"420f", b"x420", b"xf20"] {
                let (mut yuv, mut half) = (empty(w, h, fmt), empty(w / 2, h / 2, fmt));
                run(&s, &mut yuv, 0);
                run(&yuv, &mut half, 0);
                for (from, big) in [(&yuv, 1), (&half, 2)] {
                    // As high as the source of the picture, or the matrix would change with the size.
                    if h == 720 && big == 2 { continue; }
                    let mut back = empty(w, h, b"BGRA");
                    run(from, &mut back, 0);
                    for (x, y) in [(w / 4, h / 4), (3 * w / 4, h / 4), (w / 4, 3 * h / 4), (3 * w / 4, 3 * h / 4)] {
                        let (a, b) = (pixel(&back, x, y), quarter(x, y, w, h));
                        assert!((0..3).all(|i| a[i].abs_diff(b[i]) <= 3), "{} {w}x{h}: {a:?} for {b:?}", name(yuv.0.fmt));
                    }
                }
            }
        }
    }

    #[test]
    fn mirrors_turns_and_copies() {
        let s = bgra(4, 2, |x, y| [10 * x as u8, 100 * y as u8, 7]);
        let at = |t: u32, w: usize, h: usize| { let mut d = empty(w, h, b"BGRA"); run(&s, &mut d, t); d };
        let p = |x: u8, y: u8| [10 * x, 100 * y, 7];
        let same = at(0, 4, 2);
        assert!((0..2).all(|y| (0..4).all(|x| pixel(&same, x, y) == p(x as u8, y as u8))));
        assert_eq!((pixel(&at(MIRROR_X, 4, 2), 0, 0), pixel(&at(MIRROR_Y, 4, 2), 0, 0)), (p(3, 0), p(0, 1)));
        // A quarter turn clockwise: the bottom left corner comes to the top left, the top left to the top right.
        let t = at(TURN, 2, 4);
        assert_eq!([pixel(&t, 0, 0), pixel(&t, 1, 0), pixel(&t, 0, 3), pixel(&t, 1, 3)], [p(0, 1), p(0, 0), p(3, 1), p(3, 0)]);
        let t = at(TURN | MIRROR_X, 2, 4);
        assert_eq!([pixel(&t, 0, 0), pixel(&t, 1, 0)], [p(3, 1), p(3, 0)]);
        let t = at(TURN | MIRROR_Y, 2, 4);
        assert_eq!([pixel(&t, 0, 0), pixel(&t, 1, 0)], [p(0, 0), p(0, 1)]);
        // A surface it does not know, and one whose rows leave it.
        assert!(kind(u32::from_be_bytes(*b"&8v0")).is_none());
        let mut p = s.0;
        p.alloc = 16;
        assert!(image(&p, 0x1000).is_none());
    }

    /// How long a video's picture takes: cargo test --release scaler -- --ignored --nocapture
    #[test]
    #[ignore]
    fn time() {
        let s = { let mut y = empty(1080, 1920, b"420v"); run(&bgra(1080, 1920, |x, y| [x as u8, y as u8, 9]), &mut y, 0); y };
        for (w, h, f) in [(1080, 1920, b"BGRA"), (720, 1280, b"BGRA"), (720, 1280, b"420v"), (1080, 1920, b"420v")] {
            let mut d = empty(w, h, f);
            let t = std::time::Instant::now();
            for _ in 0..10 { run(&s, &mut d, 0); }
            println!("1080x1920 420v to {w}x{h} {}: {:?}", name(d.0.fmt), t.elapsed() / 10);
        }
    }
}
