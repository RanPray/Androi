//! iOS's speaker on the phone's: the PCM androk passes on from /dev/androi-audio (16 bytes:
//! 'IDAU', sample rate, channels, bits per sample; then interleaved samples), played with
//! AAudio. After iDroid's AudioLink (GPL-3.0).

use std::io::Read;
use std::path::PathBuf;

/// Plays while iOS runs, connecting again when the audio server restarts.
pub fn play(path: PathBuf) {
    while crate::ios::busy() {
        let Ok(mut c) = std::os::unix::net::UnixStream::connect(&path) else { std::thread::sleep(std::time::Duration::from_millis(500)); continue };
        let mut h = [0u8; 16];
        if c.read_exact(&mut h).is_err() { continue; }
        let v = |i: usize| u32::from_le_bytes(h[i * 4..i * 4 + 4].try_into().unwrap());
        if &h[..4] != b"IDAU" || v(3) != 16 || !(1..=8).contains(&v(2)) { log::warn!("audio: unknown format"); continue; }
        let (rate, ch) = (v(1), v(2));
        log::info!("audio: {rate} Hz, {ch} channels");
        let Some(out) = Out::open(rate, ch) else { continue };
        let mut buf = vec![0u8; 16384];
        while let Ok(n) = c.read(&mut buf) {
            if n == 0 || !crate::ios::busy() { break; }
            out.write(&buf[..n - n % (2 * ch as usize)], ch);
        }
    }
}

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
    /// Blocks until the phone takes the samples (at most 100 ms), which paces the reads.
    fn write(&self, pcm: &[u8], ch: u32) {
        unsafe { aaudio::AAudioStream_write(self.0, pcm.as_ptr() as _, (pcm.len() / (2 * ch as usize)) as i32, 100_000_000) };
    }
}

#[cfg(target_os = "android")]
impl Drop for Out { fn drop(&mut self) { unsafe { aaudio::AAudioStream_close(self.0) }; } }

// The desktop build has no speaker: the samples are read and dropped.
#[cfg(not(target_os = "android"))]
impl Out {
    fn open(_: u32, _: u32) -> Option<Out> { Some(Out()) }
    fn write(&self, _: &[u8], _: u32) {}
}
