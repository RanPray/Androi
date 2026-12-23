//! The phone's H.264 encoder for iOS's plug-in (androvideo/AndroiVideo.m has the protocol). After iDroid's
//! VideoEncoderLink.java (GPL-3.0).

use std::io::{Error, ErrorKind, Read, Result, Write};

/// The units of a stream in which each follows a start code: 0 0 1, or 0 0 0 1.
fn units(b: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> = (0..b.len().saturating_sub(2)).filter(|&i| b[i..i + 3] == [0, 0, 1]).map(|i| i + 3).collect();
    let end = |i: usize| starts.get(i + 1).map_or(b.len(), |&next| if next >= 4 && b[next - 4] == 0 { next - 4 } else { next - 3 });
    starts.iter().enumerate().map(|(i, &at)| &b[at..end(i).max(at)]).filter(|u| !u.is_empty()).collect()
}
fn kind(unit: &[u8]) -> u8 { unit[0] & 31 }

/// The stream's SPS and PPS, as the plug-in reads them.
fn sets(b: &[u8]) -> Option<Vec<u8>> {
    let all = units(b);
    let [sps, pps] = [7, 8].map(|k| all.iter().find(|u| kind(u) == k));
    let (sps, pps) = (sps?, pps?);
    Some([&(sps.len() as u32).to_le_bytes(), &(pps.len() as u32).to_le_bytes(), *sps, *pps].concat())
}

/// A picture as a movie file has it: each unit after its size, without the sets, which the file has once.
fn sample(b: &[u8]) -> Vec<u8> {
    units(b).into_iter().filter(|u| !matches!(kind(u), 7..=9)).flat_map(|u| [&(u.len() as u32).to_be_bytes(), u].concat()).collect()
}

/// An encoder: pictures go in, and come out in the same order, each before the next one is needed.
trait Codec: Sync {
    fn put(&self, nv12: &[u8], number: u64, key: bool) -> Result<()>;
    /// The next picture and whether it is a key frame.
    fn take(&self) -> Result<(Vec<u8>, bool)>;
    fn sets(&self) -> Option<Vec<u8>>;
}

/// Serves one recording: `open` makes the encoder for its size.
fn serve<C: Codec>(mut from: impl Read, mut to: impl Write + Send, open: impl Fn(u32, u32) -> Result<C>) -> Result<u64> {
    let bad = |what: &str| Error::new(ErrorKind::InvalidData, what);
    let mut head = [0u8; 8];
    from.read_exact(&mut head)?;
    let [w, h] = [0, 4].map(|i| u32::from_le_bytes(head[i..i + 4].try_into().unwrap()));
    if !(16..=4096).contains(&w) || !(16..=4096).contains(&h) || (w | h) & 1 != 0 { return Err(bad("size")); }
    let codec = open(w, h)?;
    // A black picture first: the encoder tells its sets with it, and shows that it answers without the next one.
    let mut nv12 = vec![16u8; (w * h) as usize];
    nv12.resize((w * h * 3 / 2) as usize, 128);
    codec.put(&nv12, 0, true)?;
    codec.take()?;
    to.write_all(&codec.sets().ok_or_else(|| bad("no SPS and PPS"))?)?;
    let (sent, pictures) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|s| {
        let codec = &codec;
        let out = s.spawn(move || -> Result<()> {
            for () in pictures {
                let (b, key) = codec.take()?;
                let b = sample(&b);
                let n = b.len() as i32;
                to.write_all(&(if key { n } else { -n }).to_le_bytes())?;
                to.write_all(&b)?;
            }
            Ok(())
        });
        let mut n = 0;
        let mut key = [0u8];
        // iOS closes at the end of the recording, once it has every sample.
        while from.read_exact(&mut key).is_ok() && from.read_exact(&mut nv12).is_ok() {
            n += 1;
            codec.put(&nv12, n, key[0] != 0 || n == 1)?;
            if sent.send(()).is_err() { break; }
        }
        drop(sent);
        out.join().unwrap_or_else(|_| Err(bad("the encoder's thread ended")))?;
        Ok(n)
    })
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
        fn AMediaCodec_createEncoderByType(mime: *const c_char) -> P;
        fn AMediaCodec_delete(c: P) -> i32;
        fn AMediaCodec_configure(c: P, f: P, window: P, crypto: P, flags: u32) -> i32;
        fn AMediaCodec_start(c: P) -> i32;
        fn AMediaCodec_stop(c: P) -> i32;
        fn AMediaCodec_dequeueInputBuffer(c: P, us: i64) -> isize;
        fn AMediaCodec_getInputBuffer(c: P, i: usize, size: *mut usize) -> *mut u8;
        fn AMediaCodec_queueInputBuffer(c: P, i: usize, at: i64, size: usize, us: u64, flags: u32) -> i32;
        fn AMediaCodec_dequeueOutputBuffer(c: P, info: *mut Info, us: i64) -> isize;
        fn AMediaCodec_getOutputBuffer(c: P, i: usize, size: *mut usize) -> *mut u8;
        fn AMediaCodec_releaseOutputBuffer(c: P, i: usize, render: bool) -> i32;
        fn AMediaCodec_getInputFormat(c: P) -> P;
        fn AMediaCodec_getOutputFormat(c: P) -> P;
        fn AMediaCodec_setParameters(c: P, f: P) -> i32;
        fn AMediaFormat_new() -> P;
        fn AMediaFormat_delete(f: P) -> i32;
        fn AMediaFormat_setInt32(f: P, k: *const c_char, v: i32);
        fn AMediaFormat_setString(f: P, k: *const c_char, v: *const c_char);
        fn AMediaFormat_getInt32(f: P, k: *const c_char, v: *mut i32) -> bool;
        fn AMediaFormat_getBuffer(f: P, k: *const c_char, b: *mut *mut c_void, n: *mut usize) -> bool;
    }

    struct Format(P);
    impl Drop for Format { fn drop(&mut self) { if !self.0.is_null() { unsafe { AMediaFormat_delete(self.0) }; } } }
    impl Format {
        fn with(ints: &[(&CStr, i32)]) -> Format {
            let f = Format(unsafe { AMediaFormat_new() });
            for (k, v) in ints { unsafe { AMediaFormat_setInt32(f.0, k.as_ptr(), *v) }; }
            f
        }
        fn int(&self, k: &CStr) -> Option<i32> { let mut v = 0; (!self.0.is_null() && unsafe { AMediaFormat_getInt32(self.0, k.as_ptr(), &mut v) }).then_some(v) }
        fn bytes(&self, k: &CStr) -> Vec<u8> {
            let (mut b, mut n) = (std::ptr::null_mut(), 0);
            if self.0.is_null() || !unsafe { AMediaFormat_getBuffer(self.0, k.as_ptr(), &mut b, &mut n) } || b.is_null() { return vec![]; }
            unsafe { std::slice::from_raw_parts(b as *const u8, n) }.to_vec()
        }
    }

    const AVC: &CStr = c"video/avc";
    const RATE: u64 = 30; // iOS's lenses give no more (camera.rs)
    const WAIT_US: i64 = 1_000_000;

    struct Phone { codec: P, w: usize, h: usize, row: usize, rows: usize, config: std::sync::Mutex<Vec<u8>> }
    // MediaCodec takes its input and its output on threads of their own.
    unsafe impl Sync for Phone {}
    impl Drop for Phone { fn drop(&mut self) { unsafe { AMediaCodec_stop(self.codec); AMediaCodec_delete(self.codec); } } }

    fn bad(what: &str) -> Error { Error::other(what.to_owned()) }

    impl Phone {
        fn open(w: u32, h: u32) -> Result<Phone> {
            let (iw, ih) = (w as i32, h as i32);
            let f = Format::with(&[(c"width", iw), (c"height", ih), (c"color-format", 21 /* NV12 */), (c"frame-rate", RATE as i32), (c"bitrate", iw * ih * 9),
                (c"i-frame-interval", 1), (c"max-bframes", 0), (c"latency", 0), (c"priority", 0),
                (c"color-standard", 4 /* BT.601 */), (c"color-range", 2), (c"color-transfer", 3)]);
            unsafe { AMediaFormat_setString(f.0, c"mime".as_ptr(), AVC.as_ptr()) };
            let codec = unsafe { AMediaCodec_createEncoderByType(AVC.as_ptr()) };
            if codec.is_null() { return Err(bad("the phone has no H.264 encoder")); }
            let mut me = Phone { codec, w: w as usize, h: h as usize, row: w as usize, rows: h as usize, config: Default::default() };
            let e = unsafe { AMediaCodec_configure(codec, f.0, std::ptr::null_mut(), std::ptr::null_mut(), 1 /* encode */) };
            if e != 0 { return Err(bad(&format!("the encoder refuses {w}x{h}: {e}"))); }
            let e = unsafe { AMediaCodec_start(codec) };
            if e != 0 { return Err(bad(&format!("the encoder does not start: {e}"))); }
            let input = Format(unsafe { AMediaCodec_getInputFormat(codec) });
            let at_least = |k, n: usize| input.int(k).map_or(n, |v| (v.max(0) as usize).max(n));
            (me.row, me.rows) = (at_least(c"stride", me.w), at_least(c"slice-height", me.h));
            Ok(me)
        }
    }

    impl Codec for Phone {
        fn put(&self, nv12: &[u8], number: u64, key: bool) -> Result<()> {
            if key { let f = Format::with(&[(c"request-sync", 0)]); unsafe { AMediaCodec_setParameters(self.codec, f.0) }; }
            let i = unsafe { AMediaCodec_dequeueInputBuffer(self.codec, WAIT_US) };
            if i < 0 { return Err(bad(&format!("the encoder takes no picture: {i}"))); }
            let mut size = 0;
            let p = unsafe { AMediaCodec_getInputBuffer(self.codec, i as usize, &mut size) };
            let (w, h, row) = (self.w, self.h, self.row);
            let used = row * (self.rows + h / 2 - 1) + w;
            if p.is_null() || size < used { return Err(bad(&format!("the encoder's buffer has {size} bytes of {used}"))); }
            let to = unsafe { std::slice::from_raw_parts_mut(p, used) };
            for (y, line) in nv12.chunks_exact(w).enumerate() {
                let at = row * if y < h { y } else { self.rows + y - h };
                to[at..at + w].copy_from_slice(line);
            }
            let e = unsafe { AMediaCodec_queueInputBuffer(self.codec, i as usize, 0, used, number * 1_000_000 / RATE, 0) };
            if e != 0 { return Err(bad(&format!("the encoder refuses a picture: {e}"))); }
            Ok(())
        }

        fn take(&self) -> Result<(Vec<u8>, bool)> {
            loop {
                let mut info = Info::default();
                let i = unsafe { AMediaCodec_dequeueOutputBuffer(self.codec, &mut info, WAIT_US) };
                if i == -2 || i == -3 { continue; } // the format or the buffers changed
                if i < 0 { return Err(bad(&format!("the encoder gives no picture: {i}"))); }
                let mut size = 0;
                let p = unsafe { AMediaCodec_getOutputBuffer(self.codec, i as usize, &mut size) };
                let b = if p.is_null() || info.offset < 0 || info.size < 0 || (info.offset + info.size) as usize > size { vec![] }
                    else { unsafe { std::slice::from_raw_parts(p.add(info.offset as usize), info.size as usize) }.to_vec() };
                unsafe { AMediaCodec_releaseOutputBuffer(self.codec, i as usize, false) };
                if info.flags & 2 != 0 { self.config.lock().unwrap().extend(b); continue; } // the sets
                if b.is_empty() { return Err(bad("the encoder gives an empty picture")); }
                return Ok((b, info.flags & 1 != 0));
            }
        }

        fn sets(&self) -> Option<Vec<u8>> {
            let f = Format(unsafe { AMediaCodec_getOutputFormat(self.codec) });
            super::sets(&[f.bytes(c"csd-0"), f.bytes(c"csd-1"), self.config.lock().unwrap().clone()].concat())
        }
    }

    /// One recording of iOS's.
    pub fn run(s: UnixStream) {
        let size = std::cell::Cell::new((0, 0));
        let r = serve(&s, &s, |w, h| { size.set((w, h)); Phone::open(w, h) });
        let (w, h) = size.get();
        match r { Ok(n) => log::info!("encoder: {n} pictures of {w}x{h}"), Err(e) => log::warn!("encoder: {w}x{h}: {e}") }
        // iOS waits for the samples of what it sent: this tells it that none come.
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn units_follow_their_size() {
        let b = [0, 0, 0, 1, 0x67, 9, 9, 0, 0, 0, 1, 0x68, 7, 0, 0, 1, 0x65, 1, 0, 2, 0, 0, 1, 0x41];
        assert_eq!(units(&b), [&[0x67u8, 9, 9][..], &[0x68, 7], &[0x65, 1, 0, 2], &[0x41]]);
        assert_eq!(sets(&b).unwrap(), [3, 0, 0, 0, 2, 0, 0, 0, 0x67, 9, 9, 0x68, 7]);
        assert_eq!(sample(&b), [0, 0, 0, 4, 0x65, 1, 0, 2, 0, 0, 0, 1, 0x41]);
        assert!(units(&[]).is_empty() && units(&[0, 0, 1]).is_empty() && sets(&b[..7]).is_none());
    }

    struct Fake(Mutex<std::collections::VecDeque<(Vec<u8>, bool)>>);
    impl Codec for Fake {
        fn put(&self, nv12: &[u8], n: u64, key: bool) -> Result<()> {
            self.0.lock().unwrap().push_back((vec![0, 0, 1, if key { 0x65 } else { 0x41 }, nv12[0], n as u8], key));
            Ok(())
        }
        fn take(&self) -> Result<(Vec<u8>, bool)> { self.0.lock().unwrap().pop_front().ok_or_else(|| Error::other("empty")) }
        fn sets(&self) -> Option<Vec<u8>> { sets(&[0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2]) }
    }

    #[test]
    fn a_recording() {
        let picture = |key: u8, luma: u8| [vec![key], vec![luma; 16 * 16 * 3 / 2]].concat();
        let sent = [vec![16, 0, 0, 0, 16, 0, 0, 0], picture(0, 5), picture(0, 6), picture(1, 7)].concat();
        let mut got = Vec::new();
        assert_eq!(serve(&sent[..], &mut got, |_, _| Ok(Fake(Default::default()))).unwrap(), 3);
        let mut expected = vec![2, 0, 0, 0, 2, 0, 0, 0, 0x67, 1, 0x68, 2];
        for (size, unit) in [(7i32, [0x65, 5, 1]), (-7, [0x41, 6, 2]), (7, [0x65, 7, 3])] { expected.extend(size.to_le_bytes()); expected.extend([0, 0, 0, 3]); expected.extend(unit); }
        assert_eq!(got, expected);
        // An odd size, and none at all.
        assert!(serve(&[17u8, 0, 0, 0, 16, 0, 0, 0][..], &mut Vec::new(), |_, _| Ok(Fake(Default::default()))).is_err());
        assert!(serve(&[][..], &mut Vec::new(), |_, _| Ok(Fake(Default::default()))).is_err());
    }
}
