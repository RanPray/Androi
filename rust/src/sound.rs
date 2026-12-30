//! iOS's speaker on the phone's: the records androk passes on from /dev/androi-audio and
//! /dev/androi-volume (androk/src/audio.rs), each after its u32 length. 16 bytes are the format
//! ('IDAU', sample rate, channels, bits per sample), 8 are iOS's volume ('IDVL', f32), the rest
//! are interleaved samples of 32 bits, played with AAudio. iOS's volume is the phone's media volume: a change
//! of either sets the other. iOS's microphone is the phone's, on only while iOS listens. After
//! iDroid's AudioLink, VolumeLink and MicLink (GPL-3.0).

use std::io::{ErrorKind, Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SECOND: Duration = Duration::from_secs(1);

/// What takes back iOS's own step down for its volume, which the phone's media volume makes again. Measured at five volumes with
/// ui_test.py's `tones`, once ios.rs, `plain_speaker` is done with iOS 18's settings.
pub fn undone(volume: f32) -> f32 { 10f32.powf(57.15 / 20.0 * (1.0 - volume.clamp(0.0, 1.0).powf(0.34))) }

/// The same for iOS 27: the points of its volume curve, in dB, as audiomxd logs them for the iPhone 18 Pro; all came 1 dB louder in the measurement.
pub fn undone_27(volume: f32) -> f32 {
    const CURVE: [f32; 17] = [-100.1, -81.136, -69.406, -58.937, -50.797, -43.305, -37.832, -33.03, -28.408, -24.076, -20.004, -16.488, -13.448, -9.689, -6.635, -3.141, 0.515];
    let at = volume.clamp(0.0, 1.0) * 16.0;
    let i = (at as usize).min(15);
    10f32.powf(-(CURVE[i] + (CURVE[i + 1] - CURVE[i]) * (at - i as f32) + 1.0) / 20.0)
}

/// The samples as floats, by `gain`, or by as much as fits: the volume's news can come after the first samples at that volume.
fn louder(pcm: &mut [u8], gain: f32) {
    let of = |b: &[u8]| i32::from_le_bytes(b.try_into().unwrap()) as f32 / (1u32 << 31) as f32;
    let peak = pcm.chunks_exact(4).map(|b| of(b).abs()).fold(f32::MIN_POSITIVE, f32::max);
    let gain = gain.min((1.0 / peak).max(1.0));
    for b in pcm.chunks_exact_mut(4) { let v = of(b) * gain; b.copy_from_slice(&v.to_le_bytes()); }
}

#[test]
fn the_volume_counts_once() {
    for (volume, down) in [(1.0, 0.0), (0.75, -5.3), (0.5, -12.0), (0.25, -21.5), (0.1, -31.1f32)] {
        assert!((20.0 * undone(volume).log10() + down).abs() < 0.1, "{volume}");
    }
    for (volume, down) in [(1.0, 1.5), (0.75, -12.5), (0.5, -27.4), (0.25, -49.8), (0.1, -73.1f32)] {
        assert!((20.0 * undone_27(volume).log10() + down).abs() < 0.1, "{volume}");
    }
    let of = |v: [f32; 3]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let by = |v: [f32; 3], gain| { let mut b: Vec<u8> = v.iter().flat_map(|v| ((v * (1u32 << 31) as f32) as i32).to_le_bytes()).collect(); louder(&mut b, gain); b };
    assert_eq!(by([0.125, -0.25, 0.0], 4.0), of([0.5, -1.0, 0.0]));
    assert_eq!(by([0.125, -0.5, 0.0], 4.0), of([0.25, -1.0, 0.0]));
    assert_eq!(by([0.0; 3], 700.0), of([0.0; 3]));
}

/// Plays while iOS runs, connecting again when the audio server restarts. `undo`: what takes back iOS's step down for its volume.
pub fn play(path: PathBuf, undo: Option<fn(f32) -> f32>) {
    while crate::ios::busy() {
        let Ok(mut c) = std::os::unix::net::UnixStream::connect(&path) else { std::thread::sleep(Duration::from_millis(500)); continue };
        // A record comes in one piece, so only the wait for the next one ends early.
        let _ = c.set_read_timeout(Some(SECOND));
        let (mut format, mut out, mut tried) = (None, None, None::<Instant>);
        let (mut asked, mut known, mut gain) = (None::<Instant>, -1, 1.0);
        let (mut n, mut buf) = ([0u8; 4], Vec::new());
        while crate::ios::busy() {
            if asked.is_none_or(|t| t.elapsed() >= SECOND) {
                asked = Some(Instant::now());
                if let Some((step, max)) = media_volume().filter(|v| v.0 != known && v.1 > 0) {
                    known = step;
                    gain = undo.map_or(1.0, |u| u(step as f32 / max as f32));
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
                (format, out) = (Some((v(1), v(2))).filter(|f| v(3) == 32 && (1..=8).contains(&f.1)), None);
                log::info!("audio: {} Hz, {} channels, {} bits", v(1), v(2), v(3));
            } else if buf.len() == 8 && buf.starts_with(b"IDVL") {
                gain = undo.map_or(1.0, |u| u(f32::from_bits(v(1))));
                log::info!("audio: iOS's volume {:.2}, the phone's {:?}", f32::from_bits(v(1)), media_volume());
                if let Some((step, max)) = media_volume() {
                    known = (f32::from_bits(v(1)).clamp(0.0, 1.0) * max as f32).round() as i32;
                    if known != step { set_media_volume(known); }
                }
            } else if let Some((rate, ch)) = format {
                if out.is_none() && tried.is_none_or(|t| t.elapsed() >= SECOND) {
                    tried = Some(Instant::now());
                    out = Out::open(rate, ch);
                }
                louder(&mut buf, gain);
                // Unplugged headphones end the stream: the next record opens the new route's.
                if out.as_ref().is_some_and(|o| !o.write(&buf, ch)) { (out, tried) = (None, None); }
            }
        }
    }
}

/// The phone's microphone for iOS's audio driver (androaudio/), over two pipes: a byte comes on `path`-demand for each
/// cycle in which iOS listens; one channel of 16 bits at 48 kHz goes out on `path`-pcm.
pub fn listen(path: &std::path::Path) {
    use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
    let pipe = |end: &str| {
        let p = format!("{}-{end}", path.display());
        let _ = std::fs::remove_file(&p);
        unsafe { libc::mkfifo(std::ffi::CString::new(p.as_str())?.as_ptr(), 0o600) };
        std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(p)
    };
    let (mut pcm, mut demand) = match (pipe("pcm"), pipe("demand")) { (Ok(p), Ok(d)) => (p, d), e => return log::warn!("microphone: {e:?}") };
    // What waits there is how late iOS hears: 85 ms at most.
    unsafe { libc::fcntl(pcm.as_raw_fd(), libc::F_SETPIPE_SZ, 8192) };
    let mut wanted = move || demand.read(&mut [0; 4096]).is_ok();
    std::thread::spawn(move || {
        let mut asked = false;
        while crate::ios::busy() {
            std::thread::sleep(Duration::from_millis(50));
            if !wanted() || !mic_allowed(!std::mem::replace(&mut asked, true)) { continue; }
            let Some(phone) = In::open() else { std::thread::sleep(SECOND); continue };
            log::info!("microphone: on");
            let (mut last, mut mono) = (Instant::now(), [0i16; 480]);
            while last.elapsed() < Duration::from_millis(500) {
                if wanted() { last = Instant::now(); }
                let Some(n) = phone.read(&mut mono) else { break };
                let samples: Vec<u8> = mono[..n].iter().flat_map(|s| s.to_le_bytes()).collect();
                let _ = pcm.write(&samples); // iOS stopped reading: these are lost
            }
            log::info!("microphone: off");
        }
    });
}

#[cfg(target_os = "android")]
use crate::android::{media_volume, mic_allowed, set_media_volume};
#[cfg(not(target_os = "android"))]
fn media_volume() -> Option<(i32, i32)> { None }
#[cfg(not(target_os = "android"))]
fn set_media_volume(_: i32) {}
#[cfg(not(target_os = "android"))]
fn mic_allowed(_: bool) -> bool { false }

#[cfg(target_os = "android")]
mod aaudio {
    use std::ffi::c_void;
    #[link(name = "aaudio")]
    unsafe extern "C" {
        pub fn AAudio_createStreamBuilder(b: *mut *mut c_void) -> i32;
        pub fn AAudioStreamBuilder_setDirection(b: *mut c_void, d: i32);
        pub fn AAudioStreamBuilder_setSampleRate(b: *mut c_void, r: i32);
        pub fn AAudioStreamBuilder_setChannelCount(b: *mut c_void, c: i32);
        pub fn AAudioStreamBuilder_setFormat(b: *mut c_void, f: i32);
        pub fn AAudioStreamBuilder_setPerformanceMode(b: *mut c_void, m: i32);
        pub fn AAudioStreamBuilder_setUsage(b: *mut c_void, u: i32);
        pub fn AAudioStreamBuilder_setContentType(b: *mut c_void, c: i32);
        pub fn AAudioStreamBuilder_openStream(b: *mut c_void, s: *mut *mut c_void) -> i32;
        pub fn AAudioStreamBuilder_delete(b: *mut c_void) -> i32;
        pub fn AAudioStream_requestStart(s: *mut c_void) -> i32;
        pub fn AAudioStream_write(s: *mut c_void, buf: *const c_void, frames: i32, timeout_ns: i64) -> i32;
        pub fn AAudioStream_read(s: *mut c_void, buf: *mut c_void, frames: i32, timeout_ns: i64) -> i32;
        pub fn AAudioStream_close(s: *mut c_void) -> i32;
    }
}

/// An AAudio stream, floats out or 16-bit samples in.
#[cfg(target_os = "android")]
struct Stream(*mut std::ffi::c_void);
#[cfg(target_os = "android")]
impl Drop for Stream { fn drop(&mut self) { unsafe { aaudio::AAudioStream_close(self.0) }; } }
#[cfg(target_os = "android")]
impl Stream {
    fn open(direction: i32, rate: u32, ch: u32) -> Option<Stream> {
        use aaudio::*;
        unsafe {
            let mut b = std::ptr::null_mut();
            if AAudio_createStreamBuilder(&mut b) != 0 { return None; }
            AAudioStreamBuilder_setDirection(b, direction);
            AAudioStreamBuilder_setSampleRate(b, rate as i32);
            AAudioStreamBuilder_setChannelCount(b, ch as i32);
            if direction == 0 {
                // As music apps play: low latency can pass by the phone's own sound effects (Dolby), and so may sound of no told use.
                AAudioStreamBuilder_setFormat(b, 2); // AAUDIO_FORMAT_PCM_FLOAT
                AAudioStreamBuilder_setUsage(b, 1); // AAUDIO_USAGE_MEDIA
                AAudioStreamBuilder_setContentType(b, 2); // AAUDIO_CONTENT_TYPE_MUSIC
            } else {
                AAudioStreamBuilder_setFormat(b, 1); // AAUDIO_FORMAT_PCM_I16
                AAudioStreamBuilder_setPerformanceMode(b, 12); // AAUDIO_PERFORMANCE_MODE_LOW_LATENCY
            }
            let mut s = std::ptr::null_mut();
            let r = AAudioStreamBuilder_openStream(b, &mut s);
            AAudioStreamBuilder_delete(b);
            if r != 0 { log::warn!("audio: AAudio {r}"); return None; }
            let s = Stream(s);
            (AAudioStream_requestStart(s.0) == 0).then_some(s)
        }
    }
}

struct Out(#[cfg(target_os = "android")] Stream);
#[cfg(target_os = "android")]
impl Out {
    fn open(rate: u32, ch: u32) -> Option<Out> { Stream::open(0, rate, ch).map(Out) }
    /// Blocks until the phone takes the samples (at most 100 ms), which paces the reads. False: the stream is over.
    fn write(&self, pcm: &[u8], ch: u32) -> bool {
        unsafe { aaudio::AAudioStream_write(self.0.0, pcm.as_ptr() as _, (pcm.len() / (4 * ch as usize)) as i32, 100_000_000) >= 0 }
    }
}

/// The phone's microphone, one channel at 48 kHz.
struct In(#[cfg(target_os = "android")] Stream);
#[cfg(target_os = "android")]
impl In {
    fn open() -> Option<In> { Stream::open(1, 48000, 1).map(In) }
    /// How many samples came, within 100 ms. None: the stream is over (another route).
    fn read(&self, to: &mut [i16]) -> Option<usize> {
        usize::try_from(unsafe { aaudio::AAudioStream_read(self.0.0, to.as_mut_ptr() as _, to.len() as i32, 100_000_000) }).ok()
    }
}
#[cfg(not(target_os = "android"))]
impl In {
    fn open() -> Option<In> { None }
    fn read(&self, _: &mut [i16]) -> Option<usize> { None }
}

// The desktop build has no speaker: the samples are read and dropped.
#[cfg(not(target_os = "android"))]
impl Out {
    fn open(_: u32, _: u32) -> Option<Out> { Some(Out()) }
    fn write(&self, _: &[u8], _: u32) -> bool { true }
}
