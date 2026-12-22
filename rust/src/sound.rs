//! iOS's speaker on the phone's: the records androk passes on from /dev/androi-audio and
//! /dev/androi-volume (androk/src/audio.rs), each after its u32 length. 16 bytes are the format
//! ('IDAU', sample rate, channels, bits per sample), 8 are iOS's volume ('IDVL', f32), the rest
//! are interleaved samples, played with AAudio. iOS's volume is the phone's media volume: a change
//! of either sets the other. After iDroid's AudioLink and VolumeLink (GPL-3.0).

use std::io::{ErrorKind, Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SECOND: Duration = Duration::from_secs(1);

/// Plays while iOS runs, connecting again when the audio server restarts.
pub fn play(path: PathBuf) {
    while crate::ios::busy() {
        let Ok(mut c) = std::os::unix::net::UnixStream::connect(&path) else { std::thread::sleep(Duration::from_millis(500)); continue };
        // A record comes in one piece, so only the wait for the next one ends early.
        let _ = c.set_read_timeout(Some(SECOND));
        let (mut format, mut out, mut tried) = (None, None, None::<Instant>);
        let (mut asked, mut known) = (None::<Instant>, -1);
        let (mut n, mut buf) = ([0u8; 4], Vec::new());
        while crate::ios::busy() {
            if asked.is_none_or(|t| t.elapsed() >= SECOND) {
                asked = Some(Instant::now());
                if let Some((step, max)) = media_volume().filter(|v| v.0 != known && v.1 > 0) {
                    known = step;
                    if c.write_all(&[b"IDVL".as_slice(), &(step as f32 / max as f32).to_le_bytes()].concat()).is_err() { break; }
                }
            }
            match c.read_exact(&mut n) {
                Ok(()) => {}
                // No sound for a second: the phone's speaker can sleep.
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => { out = None; continue; }
                Err(_) => break,
            }
            buf.resize(u32::from_le_bytes(n) as usize, 0);
            if c.read_exact(&mut buf).is_err() { break; }
            let v = |i: usize| u32::from_le_bytes(buf[i * 4..i * 4 + 4].try_into().unwrap());
            if buf.len() == 16 && buf.starts_with(b"IDAU") {
                (format, out) = (Some((v(1), v(2))).filter(|f| v(3) == 16 && (1..=8).contains(&f.1)), None);
                log::info!("audio: {} Hz, {} channels, {} bits", v(1), v(2), v(3));
            } else if buf.len() == 8 && buf.starts_with(b"IDVL") {
                if let Some((step, max)) = media_volume() {
                    known = (f32::from_bits(v(1)).clamp(0.0, 1.0) * max as f32).round() as i32;
                    if known != step { set_media_volume(known); }
                }
            } else if let Some((rate, ch)) = format {
                if out.is_none() && tried.is_none_or(|t| t.elapsed() >= SECOND) {
                    tried = Some(Instant::now());
                    out = Out::open(rate, ch);
                }
                // Unplugged headphones end the stream: the next record opens the new route's.
                if out.as_ref().is_some_and(|o| !o.write(&buf, ch)) { (out, tried) = (None, None); }
            }
        }
    }
}

#[cfg(target_os = "android")]
use crate::android::{media_volume, set_media_volume};
#[cfg(not(target_os = "android"))]
fn media_volume() -> Option<(i32, i32)> { None }
#[cfg(not(target_os = "android"))]
fn set_media_volume(_: i32) {}

#[cfg(target_os = "android")]
mod aaudio {
    use std::ffi::c_void;
    #[link(name = "aaudio")]
    unsafe extern "C" {
        pub fn AAudio_createStreamBuilder(b: *mut *mut c_void) -> i32;
        pub fn AAudioStreamBuilder_setSampleRate(b: *mut c_void, r: i32);
        pub fn AAudioStreamBuilder_setChannelCount(b: *mut c_void, c: i32);
        pub fn AAudioStreamBuilder_setFormat(b: *mut c_void, f: i32);
        pub fn AAudioStreamBuilder_setPerformanceMode(b: *mut c_void, m: i32);
        pub fn AAudioStreamBuilder_openStream(b: *mut c_void, s: *mut *mut c_void) -> i32;
        pub fn AAudioStreamBuilder_delete(b: *mut c_void) -> i32;
        pub fn AAudioStream_requestStart(s: *mut c_void) -> i32;
        pub fn AAudioStream_write(s: *mut c_void, buf: *const c_void, frames: i32, timeout_ns: i64) -> i32;
        pub fn AAudioStream_close(s: *mut c_void) -> i32;
    }
}

/// An AAudio output stream of 16-bit samples.
struct Out(#[cfg(target_os = "android")] *mut std::ffi::c_void);

#[cfg(target_os = "android")]
impl Out {
    fn open(rate: u32, ch: u32) -> Option<Out> {
        use aaudio::*;
        unsafe {
            let mut b = std::ptr::null_mut();
            if AAudio_createStreamBuilder(&mut b) != 0 { return None; }
            AAudioStreamBuilder_setSampleRate(b, rate as i32);
            AAudioStreamBuilder_setChannelCount(b, ch as i32);
            AAudioStreamBuilder_setFormat(b, 1); // AAUDIO_FORMAT_PCM_I16
            AAudioStreamBuilder_setPerformanceMode(b, 12); // AAUDIO_PERFORMANCE_MODE_LOW_LATENCY
            let mut s = std::ptr::null_mut();
            let r = AAudioStreamBuilder_openStream(b, &mut s);
            AAudioStreamBuilder_delete(b);
            if r != 0 || AAudioStream_requestStart(s) != 0 { log::warn!("audio: AAudio {r}"); return None; }
            Some(Out(s))
        }
    }
    /// Blocks until the phone takes the samples (at most 100 ms), which paces the reads. False: the stream is over.
    fn write(&self, pcm: &[u8], ch: u32) -> bool {
        unsafe { aaudio::AAudioStream_write(self.0, pcm.as_ptr() as _, (pcm.len() / (2 * ch as usize)) as i32, 100_000_000) >= 0 }
    }
}

#[cfg(target_os = "android")]
impl Drop for Out { fn drop(&mut self) { unsafe { aaudio::AAudioStream_close(self.0) }; } }

// The desktop build has no speaker: the samples are read and dropped.
#[cfg(not(target_os = "android"))]
impl Out {
    fn open(_: u32, _: u32) -> Option<Out> { Some(Out()) }
    fn write(&self, _: &[u8], _: u32) -> bool { true }
}
