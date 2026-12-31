//! The phone's H.264 and HEVC decoders for iOS's plug-in (androvideo/AndroiDecoder.m has the protocol). After
//! iDroid's VideoDecoderLink.java (GPL-3.0).

use std::io::{Error, ErrorKind, Read, Result, Write};
use std::time::{Duration, Instant};

const MOST_BYTES: u32 = 4 << 20;

fn bad(what: &str) -> Error { Error::new(ErrorKind::InvalidData, what) }

/// What a stream is, as its movie says: `sets` are the units with its parameters.
struct Stream { hevc: bool, w: usize, h: usize, sets: Vec<Vec<u8>> }

impl Stream {
    fn read(from: &mut impl Read) -> Result<Stream> {
        let codec = word(from)?;
        let [w, h, n] = [word(from)?, word(from)?, word(from)?];
        if !(1..=2).contains(&codec) || !(16..=4096).contains(&w) || !(16..=4096).contains(&h) || (w | h) & 1 != 0 || n > 16 { return Err(bad("stream")); }
        let sets = (0..n).map(|_| bytes(from, 65535)).collect::<Result<_>>()?;
        Ok(Stream { hevc: codec == 2, w: w as usize, h: h as usize, sets })
    }
    /// 8 bits and 4:2:0, by the profile in the SPS: iOS decodes the others itself.
    fn plain(&self) -> bool {
        self.sets.iter().any(|s| if self.hevc { s[0] >> 1 & 63 == 33 && s.len() > 3 && matches!(s[3] & 31, 1 | 3) } else { s[0] & 31 == 7 && matches!(s[1], 66 | 77 | 88 | 100) })
    }
    /// The sets with a start code before each.
    fn started(&self) -> Vec<u8> { self.sets.iter().flat_map(|s| [&[0, 0, 0, 1], &s[..]].concat()).collect() }
}

fn word(from: &mut impl Read) -> Result<u32> { let mut b = [0; 4]; from.read_exact(&mut b)?; Ok(u32::from_le_bytes(b)) }
fn bytes(from: &mut impl Read, most: u32) -> Result<Vec<u8>> {
    let n = word(from)?;
    if n < 2 || n > most { return Err(bad("size")); }
    let mut b = vec![0; n as usize];
    from.read_exact(&mut b)?;
    Ok(b)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// Decoding can begin here.
    Start,
    /// It can, but the pictures that follow it and are shown before it may need earlier ones (HEVC's CRA).
    Open,
    /// One of those.
    Leading,
    Other,
}

/// Gives each unit a start code for its size, and says what the picture is. SEI, delimiters and filler after an H.264
/// picture go: in a stream they begin the next one, for which some decoders then wait. YouTube's movies have them.
fn started(b: &mut Vec<u8>, hevc: bool) -> Result<Kind> {
    let (mut at, mut kind, mut keep) = (0, None, 0);
    while at < b.len() {
        let Some(size) = b.get(at..at + 4).map(|s| u32::from_be_bytes(s.try_into().unwrap()) as usize) else { return Err(bad("unit")) };
        if size == 0 || size > b.len() - at - 4 { return Err(bad("unit")); }
        b[at..at + 4].copy_from_slice(&[0, 0, 0, 1]);
        let unit = b[at + 4];
        let is = if hevc { match unit >> 1 & 63 { 19 | 20 => Some(Kind::Start), 21 => Some(Kind::Open), 8 | 9 => Some(Kind::Leading), 0..=31 => Some(Kind::Other), _ => None } }
            else { match unit & 31 { 5 => Some(Kind::Start), 1..=4 => Some(Kind::Other), _ => None } };
        kind = kind.or(is);
        at += 4 + size;
        if hevc || kind.is_none() || !matches!(unit & 31, 6 | 9 | 12) { keep = at; }
    }
    b.truncate(keep);
    Ok(kind.unwrap_or(Kind::Other))
}

/// A decoder. `number` comes back with the sample's picture.
trait Codec {
    /// false: no room now.
    fn put(&mut self, sample: &[u8], number: u64) -> Result<bool>;
    /// No more samples come before `restart`. false: no room now.
    fn end(&mut self) -> Result<bool>;
    /// The next picture of those that are ready within `wait`: `show` gets its number and NV12. None after the last.
    fn take(&mut self, wait: Duration, show: &mut dyn FnMut(u64, &[&[u8]]) -> Result<()>) -> Result<Option<bool>>;
    fn restart(&mut self) -> Result<()>;
}

/// What is on its way to iOS.
struct Answer<W: Write> { to: W, waiting: std::collections::BTreeSet<u32>, pictures: u64, without: u64 }

impl<W: Write> Answer<W> {
    fn none(&mut self, number: u32) -> Result<()> {
        self.without += 1;
        self.waiting.remove(&number);
        self.to.write_all(&[number.to_le_bytes(), [0; 4]].concat())
    }
    /// Whether a picture came; None after the last.
    fn take(&mut self, codec: &mut impl Codec, wait: Duration) -> Result<Option<bool>> {
        codec.take(wait, &mut |number, planes| {
            // The number 0 is a sample sent again after `restart`, whose picture iOS has.
            if !self.waiting.remove(&(number as u32)) { return Ok(()); }
            self.pictures += 1;
            self.to.write_all(&[(number as u32).to_le_bytes(), 1u32.to_le_bytes()].concat())?;
            planes.iter().try_for_each(|p| self.to.write_all(p))
        })
    }
    fn until(&mut self, codec: &mut impl Codec, what: &str, mut done: impl FnMut(&mut dyn CodecPut) -> Result<bool>) -> Result<()>
    where Self: Sized {
        let end = Instant::now() + Duration::from_secs(2);
        while !done(codec)? {
            // It may need a picture taken before it has room.
            self.take(codec, Duration::from_millis(5))?;
            if Instant::now() > end { return Err(Error::other(format!("the decoder takes no {what}"))); }
        }
        Ok(())
    }
}
trait CodecPut { fn put(&mut self, sample: &[u8], number: u64) -> Result<bool>; fn end(&mut self) -> Result<bool>; }
impl<C: Codec> CodecPut for C {
    fn put(&mut self, sample: &[u8], number: u64) -> Result<bool> { Codec::put(self, sample, number) }
    fn end(&mut self) -> Result<bool> { Codec::end(self) }
}

/// Serves one session of iOS's: `open` makes the decoder for its stream.
fn serve<C: Codec>(mut from: impl Read, mut to: impl Write, open: impl Fn(&Stream) -> Result<C>) -> Result<u64> {
    let stream = Stream::read(&mut from)?;
    let codec = if stream.plain() { open(&stream) } else { Err(bad("the profile is not for the phone")) };
    to.write_all(&(codec.is_ok() as u32).to_le_bytes())?;
    let mut codec = codec?;
    let mut answer = Answer { to, waiting: Default::default(), pictures: 0, without: 0 };
    // The last sample decoding can begin at, with the sets before it.
    let mut last: Option<Vec<u8>> = None;
    let (mut number, mut fresh, mut skips) = (0u32, true, false);
    loop {
        let size = match word(&mut from) {
            Ok(n) => n,
            Err(_) => { // iOS closes at the end
                log::info!("decoder: {number} samples came, {} got no picture, {} still wait", answer.without, answer.waiting.len());
                return Ok(answer.pictures);
            }
        };
        if size > MOST_BYTES { return Err(bad("size")); }
        if size == 0 {
            answer.until(&mut codec, "end", |c| c.end())?;
            let end = Instant::now() + Duration::from_secs(3);
            while answer.take(&mut codec, Duration::from_millis(100))?.is_some() && Instant::now() < end {}
            for n in std::mem::take(&mut answer.waiting) { answer.none(n)?; }
            codec.restart()?;
            fresh = true;
        } else {
            let mut sample = vec![0; size as usize];
            from.read_exact(&mut sample)?;
            number += 1;
            let kind = started(&mut sample, stream.hevc)?;
            if matches!(kind, Kind::Start | Kind::Open) {
                sample = [stream.started(), sample].concat();
                last = Some(sample.clone());
                skips = kind == Kind::Open && fresh;
            } else if let (true, Some(start)) = (fresh, &last) {
                // A player shows a movie's first picture, waits for all of it, and goes on with the next sample.
                answer.until(&mut codec, "sample again", |c| c.put(start, 0))?;
            }
            if skips && kind == Kind::Leading { answer.none(number)?; answer.to.write_all(&[0; 4])?; continue; }
            answer.waiting.insert(number);
            answer.until(&mut codec, "sample", |c| c.put(&sample, number as u64))?;
            // The one picture that this one makes ready, if the decoder has it soon; the first takes its time.
            let before = answer.pictures;
            let end = Instant::now() + Duration::from_millis(if std::mem::take(&mut fresh) { 250 } else { 18 });
            loop {
                let wait = if answer.pictures > before { Duration::ZERO } else { end.saturating_duration_since(Instant::now()) };
                if answer.take(&mut codec, wait)? != Some(true) && (wait.is_zero() || Instant::now() >= end) { break; }
            }
            // One the decoder left out must not wait for ever.
            while let Some(&old) = answer.waiting.first().filter(|&&old| old + 32 < number) { answer.none(old)?; }
        }
        answer.to.write_all(&[0; 4])?;
    }
}

#[cfg(target_os = "android")]
pub use phone::run;
#[cfg(target_os = "android")]
mod phone {
    use super::*;
    use std::ffi::{c_char, c_void, CStr};
    use std::os::unix::net::UnixStream;

    type P = *mut c_void;
    #[repr(C)]
    #[derive(Default)]
    struct Info { offset: i32, size: i32, us: i64, flags: u32 }

    #[link(name = "mediandk")]
    unsafe extern "C" {
        fn AMediaCodec_createDecoderByType(mime: *const c_char) -> P;
        fn AMediaCodec_delete(c: P) -> i32;
        fn AMediaCodec_configure(c: P, f: P, window: P, crypto: P, flags: u32) -> i32;
        fn AMediaCodec_start(c: P) -> i32;
        fn AMediaCodec_stop(c: P) -> i32;
        fn AMediaCodec_flush(c: P) -> i32;
        fn AMediaCodec_dequeueInputBuffer(c: P, us: i64) -> isize;
        fn AMediaCodec_getInputBuffer(c: P, i: usize, size: *mut usize) -> *mut u8;
        fn AMediaCodec_queueInputBuffer(c: P, i: usize, at: i64, size: usize, us: u64, flags: u32) -> i32;
        fn AMediaCodec_dequeueOutputBuffer(c: P, info: *mut Info, us: i64) -> isize;
        fn AMediaCodec_getOutputBuffer(c: P, i: usize, size: *mut usize) -> *mut u8;
        fn AMediaCodec_releaseOutputBuffer(c: P, i: usize, render: bool) -> i32;
        fn AMediaCodec_getOutputFormat(c: P) -> P;
        fn AMediaFormat_new() -> P;
        fn AMediaFormat_delete(f: P) -> i32;
        fn AMediaFormat_setInt32(f: P, k: *const c_char, v: i32);
        fn AMediaFormat_setString(f: P, k: *const c_char, v: *const c_char);
        fn AMediaFormat_setBuffer(f: P, k: *const c_char, b: *const c_void, n: usize);
        fn AMediaFormat_getInt32(f: P, k: *const c_char, v: *mut i32) -> bool;
        fn AMediaFormat_getRect(f: P, k: *const c_char, l: *mut i32, t: *mut i32, r: *mut i32, b: *mut i32) -> bool;
    }

    const END: u32 = 4;
    const NV12: i32 = 21;
    const I420: i32 = 19;

    /// How the decoder lays out its pictures.
    #[derive(Clone, Copy, Debug)]
    struct Layout { planar: bool, row: usize, rows: usize, x: usize, y: usize }

    struct Phone { codec: P, w: usize, h: usize, layout: Option<Layout>, packed: Vec<u8> }
    impl Drop for Phone { fn drop(&mut self) { unsafe { AMediaCodec_stop(self.codec); AMediaCodec_delete(self.codec); } } }

    impl Phone {
        fn open(s: &Stream, quick: bool) -> Result<Phone> {
            let mime = if s.hevc { c"video/hevc" } else { c"video/avc" };
            let codec = unsafe { AMediaCodec_createDecoderByType(mime.as_ptr()) };
            if codec.is_null() { return Err(bad("the phone has no decoder")); }
            let me = Phone { codec, w: s.w, h: s.h, layout: None, packed: vec![] };
            let f = unsafe { AMediaFormat_new() };
            let int = |k: &CStr, v: i32| unsafe { AMediaFormat_setInt32(f, k.as_ptr(), v) };
            let buffer = |k: &CStr, b: &[u8]| unsafe { AMediaFormat_setBuffer(f, k.as_ptr(), b.as_ptr() as _, b.len()) };
            unsafe { AMediaFormat_setString(f, c"mime".as_ptr(), mime.as_ptr()) };
            for (k, v) in [(c"width", s.w as i32), (c"height", s.h as i32), (c"color-format", NV12), (c"priority", 0), (c"max-input-size", MOST_BYTES as i32)] { int(k, v); }
            // Each picture as soon as it is decoded; Qualcomm's name for it is its own. iOS puts them in order.
            if quick { int(c"low-latency", 1); int(c"vendor.qti-ext-dec-picture-order.enable", 1); }
            let (first, second) = s.sets.split_at(if s.hevc { s.sets.len() } else { 1 });
            let all = |sets: &[Vec<u8>]| sets.iter().flat_map(|s| [&[0, 0, 0, 1], &s[..]].concat()).collect::<Vec<u8>>();
            buffer(c"csd-0", &all(first));
            if !second.is_empty() { buffer(c"csd-1", &all(second)); }
            let e = unsafe { AMediaCodec_configure(codec, f, std::ptr::null_mut(), std::ptr::null_mut(), 0) };
            unsafe { AMediaFormat_delete(f) };
            if e != 0 { return Err(Error::other(format!("the decoder refuses {}x{}: {e}", s.w, s.h))); }
            let e = unsafe { AMediaCodec_start(codec) };
            if e != 0 { return Err(Error::other(format!("the decoder does not start: {e}"))); }
            Ok(me)
        }

        fn queue(&mut self, data: &[u8], us: u64, flags: u32) -> Result<bool> {
            let i = unsafe { AMediaCodec_dequeueInputBuffer(self.codec, 2000) };
            if i < 0 { return if i == -1 { Ok(false) } else { Err(Error::other(format!("the decoder's input: {i}"))) }; }
            let mut size = 0;
            let p = unsafe { AMediaCodec_getInputBuffer(self.codec, i as usize, &mut size) };
            if p.is_null() || size < data.len() { return Err(Error::other(format!("a sample of {} bytes for {size}", data.len()))); }
            unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len()) };
            let e = unsafe { AMediaCodec_queueInputBuffer(self.codec, i as usize, 0, data.len(), us, flags) };
            if e == 0 { Ok(true) } else { Err(Error::other(format!("the decoder refuses a sample: {e}"))) }
        }

        fn look(&mut self) -> Result<()> {
            let f = unsafe { AMediaCodec_getOutputFormat(self.codec) };
            if f.is_null() { return Err(Error::other("the decoder's format")); }
            let int = |k: &CStr| { let mut v = 0; unsafe { AMediaFormat_getInt32(f, k.as_ptr(), &mut v) }.then_some(v.max(0) as usize) };
            let (mut l, mut t, mut r, mut b) = (0, 0, 0, 0);
            let crop = unsafe { AMediaFormat_getRect(f, c"crop".as_ptr(), &mut l, &mut t, &mut r, &mut b) };
            let colour = int(c"color-format").unwrap_or(NV12 as usize) as i32;
            let (row, rows) = (int(c"stride").unwrap_or(0).max(self.w), int(c"slice-height").unwrap_or(0).max(self.h));
            let layout = Layout { planar: colour == I420, row, rows, x: if crop { l.max(0) as usize & !1 } else { 0 }, y: if crop { t.max(0) as usize & !1 } else { 0 } };
            unsafe { AMediaFormat_delete(f) };
            log::info!("decoder: {}x{}, colours {colour:#x}, {layout:?}, crop {:?}", self.w, self.h, crop.then_some((l, t, r, b)));
            self.layout = Some(layout);
            Ok(())
        }

        fn show(&mut self, b: &[u8], number: u64, show: &mut dyn FnMut(u64, &[&[u8]]) -> Result<()>) -> Result<()> {
            if self.layout.is_none() { self.look()?; }
            let (w, h, l) = (self.w, self.h, self.layout.unwrap());
            let chroma = l.row * l.rows;
            let need = if l.planar { chroma + l.row / 2 * (l.rows / 2 + (l.y + h) / 2) } else { chroma + l.row * ((l.y + h) / 2 - 1) + l.x + w };
            if b.len() < need || l.row < l.x + w { return Err(Error::other(format!("a picture of {} bytes of {need}", b.len()))); }
            if !l.planar && l.row == w && l.x == 0 {
                return show(number, &[&b[l.y * w..][..w * h], &b[chroma + l.y / 2 * w..][..w * h / 2]]);
            }
            self.packed.clear();
            for y in 0..h { self.packed.extend_from_slice(&b[(l.y + y) * l.row + l.x..][..w]); }
            for y in l.y / 2..(l.y + h) / 2 {
                if l.planar {
                    let half = l.row / 2;
                    let (u, v) = (&b[chroma + y * half + l.x / 2..][..w / 2], &b[chroma + half * (l.rows / 2) + y * half + l.x / 2..][..w / 2]);
                    self.packed.extend(u.iter().zip(v).flat_map(|(u, v)| [*u, *v]));
                } else { self.packed.extend_from_slice(&b[chroma + y * l.row + l.x..][..w]); }
            }
            show(number, &[&self.packed])
        }
    }

    impl Codec for Phone {
        fn put(&mut self, sample: &[u8], number: u64) -> Result<bool> { self.queue(sample, number, 0) }
        fn end(&mut self) -> Result<bool> { self.queue(&[], 0, END) }
        fn take(&mut self, wait: Duration, show: &mut dyn FnMut(u64, &[&[u8]]) -> Result<()>) -> Result<Option<bool>> {
            let mut info = Info::default();
            let i = unsafe { AMediaCodec_dequeueOutputBuffer(self.codec, &mut info, wait.as_micros() as i64) };
            match i {
                -1 => return Ok(Some(false)),
                -2 => { self.look()?; return Ok(Some(false)); }
                -3 => return Ok(Some(false)),
                i if i < 0 => return Err(Error::other(format!("the decoder's output: {i}"))),
                _ => {}
            }
            let mut size = 0;
            let p = unsafe { AMediaCodec_getOutputBuffer(self.codec, i as usize, &mut size) };
            let there = !p.is_null() && info.size > 0 && info.offset >= 0 && (info.offset + info.size) as usize <= size;
            let r = if there { self.show(unsafe { std::slice::from_raw_parts(p.add(info.offset as usize), info.size as usize) }, info.us as u64, show) } else { Ok(()) };
            unsafe { AMediaCodec_releaseOutputBuffer(self.codec, i as usize, false) };
            r?;
            Ok(if info.flags & END != 0 { None } else { Some(there) })
        }
        fn restart(&mut self) -> Result<()> {
            let e = unsafe { AMediaCodec_flush(self.codec) };
            if e == 0 { Ok(()) } else { Err(Error::other(format!("the decoder does not go on: {e}"))) }
        }
    }

    /// One session of iOS's.
    pub fn run(s: UnixStream) {
        let what = std::cell::Cell::new((false, 0, 0));
        let r = serve(std::io::BufReader::with_capacity(256 << 10, &s), &s, |st| {
            what.set((st.hevc, st.w, st.h));
            Phone::open(st, true).or_else(|e| { log::warn!("decoder: {e}; again without its quick way"); Phone::open(st, false) })
        });
        let (hevc, w, h) = what.get();
        // An app that only asked whether there is a decoder hangs up at once; a stream refused is told.
        if w == 0 && r.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof) { return; }
        let name = if hevc { "HEVC" } else { "H.264" };
        match r { Ok(n) => log::info!("decoder: {n} pictures of {name} {w}x{h}"), Err(e) => log::warn!("decoder: {name} {w}x{h}: {e}") }
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Holds `delay` pictures back, and gives them by the order in their second byte, as with B frames.
    struct Fake { held: Vec<(u8, u64)>, ready: VecDeque<u64>, delay: usize, ended: bool, log: std::rc::Rc<std::cell::RefCell<Vec<(u64, usize)>>> }
    impl Fake {
        fn give(&mut self, keep: usize) { self.held.sort(); while self.held.len() > keep { self.ready.push_back(self.held.remove(0).1); } }
    }
    impl Codec for Fake {
        fn put(&mut self, sample: &[u8], number: u64) -> Result<bool> {
            assert!(!self.ended && sample[..4] == [0, 0, 0, 1]);
            self.log.borrow_mut().push((number, sample.len()));
            self.held.push((*sample.last().unwrap(), number));
            self.give(self.delay);
            Ok(true)
        }
        fn end(&mut self) -> Result<bool> { self.ended = true; self.give(0); Ok(true) }
        fn take(&mut self, _: Duration, show: &mut dyn FnMut(u64, &[&[u8]]) -> Result<()>) -> Result<Option<bool>> {
            match self.ready.pop_front() { Some(n) => { show(n, &[&[n as u8; 2], &[9]])?; Ok(Some(true)) } None if self.ended => Ok(None), None => Ok(Some(false)) }
        }
        fn restart(&mut self) -> Result<()> { self.ended = false; self.ready.clear(); self.held.clear(); Ok(()) }
    }

    fn words(w: &[u32]) -> Vec<u8> { w.iter().flat_map(|w| w.to_le_bytes()).collect() }
    fn unit(b: &[u8]) -> Vec<u8> { [&(b.len() as u32).to_be_bytes(), b].concat() }
    fn sample(b: &[u8]) -> Vec<u8> { let u = unit(b); [&words(&[u.len() as u32])[..], &u].concat() }
    fn head(codec: u32, sets: &[&[u8]]) -> Vec<u8> { sets.iter().fold(words(&[codec, 16, 16, sets.len() as u32]), |mut a, s| { a.extend(words(&[s.len() as u32])); a.extend(*s); a }) }
    /// iOS's view: the numbers of the pictures (negative: none) that came with each answer.
    fn told(mut b: &[u8]) -> Vec<Vec<i32>> {
        assert_eq!(word(&mut b).unwrap(), 1);
        let mut all = vec![vec![]];
        while let Ok(n) = word(&mut b) {
            if n == 0 { all.push(vec![]); continue; }
            if word(&mut b).unwrap() == 0 { all.last_mut().unwrap().push(-(n as i32)); continue; }
            assert_eq!(b[..3], [n as u8, n as u8, 9]);
            b = &b[3..];
            all.last_mut().unwrap().push(n as i32);
        }
        all.pop();
        all
    }
    fn play(sent: &[Vec<u8>], delay: usize) -> (Result<u64>, Vec<u8>, Vec<(u64, usize)>) {
        let (mut got, log) = (vec![], std::rc::Rc::default());
        let r = serve(&sent.concat()[..], &mut got, |_| Ok(Fake { held: vec![], ready: VecDeque::new(), delay, ended: false, log: std::rc::Rc::clone(&log) }));
        let log = log.borrow().clone();
        (r, got, log)
    }

    #[test]
    fn units_become_a_stream() {
        let mut b = [unit(&[6, 1]), unit(&[0x65, 1, 2])].concat();
        assert_eq!(started(&mut b, false).unwrap(), Kind::Start);
        assert_eq!(b, [0, 0, 0, 1, 6, 1, 0, 0, 0, 1, 0x65, 1, 2]);
        // Behind the picture: an SEI, then filler.
        let mut b = [unit(&[0x41, 1]), unit(&[6, 1]), unit(&[0x41, 2]), unit(&[6, 1]), unit(&[12, 255])].concat();
        assert_eq!(started(&mut b, false).unwrap(), Kind::Other);
        assert_eq!(b, [0, 0, 0, 1, 0x41, 1, 0, 0, 0, 1, 6, 1, 0, 0, 0, 1, 0x41, 2]);
        for (first, kind) in [(19 << 1, Kind::Start), (21 << 1, Kind::Open), (9 << 1, Kind::Leading), (1 << 1, Kind::Other)] {
            assert_eq!(started(&mut [unit(&[39 << 1, 1]), unit(&[first, 1])].concat(), true).unwrap(), kind);
        }
        assert!([vec![0, 0, 0, 9, 1], vec![0; 3], vec![0; 4]].into_iter().all(|mut b| started(&mut b, false).is_err()));
    }

    #[test]
    fn a_movie_with_pictures_out_of_order() {
        let sps: &[&[u8]] = &[&[0x67, 100, 0, 30], &[0x68, 1]];
        // The first picture alone, then the rest: 1 3 2 4 by order.
        let mut sent = vec![head(1, sps), sample(&[0x65, 0]), words(&[0])];
        sent.extend([3u8, 2, 4].map(|o| sample(&[0x41, o])));
        sent.push(words(&[0]));
        let (r, got, log) = play(&sent, 1);
        assert_eq!(r.unwrap(), 4);
        // After the end the decoder gets the first sample again, and iOS no picture of it.
        assert_eq!(told(&got), [vec![], vec![1], vec![], vec![3], vec![2], vec![4]]);
        assert_eq!(log, [(1, 20), (0, 20), (2, 6), (3, 6), (4, 6)]);
    }

    #[test]
    fn what_the_phone_does_not_decode_is_left_to_ios() {
        for sent in [head(1, &[&[0x67, 110, 0, 30], &[0x68, 1]]), head(2, &[&[33 << 1, 1, 1, 2]])] {
            let (r, got, _) = play(&[sent], 0);
            assert!(r.is_err() && got == [0; 4]);
        }
        // After a CRA it begins at, the pictures before it are left out; later ones are not.
        let hevc = |k: u8| sample(&[k << 1, 1]);
        let (_, got, _) = play(&[head(2, &[&[32 << 1, 1], &[33 << 1, 1, 1, 1], &[34 << 1, 1]]), hevc(21), hevc(9), hevc(1), hevc(21), hevc(9)], 0);
        assert_eq!(told(&got), [vec![1], vec![-2], vec![3], vec![4], vec![5]]);
        assert!(play(&[words(&[7, 16, 16, 0])], 0).0.is_err());
    }
}
