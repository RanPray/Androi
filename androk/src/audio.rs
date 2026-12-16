//! The speaker: /dev/androi-audio. The guest's audio driver (androaudio/, a CoreAudio server
//! plug-in that audiomxd loads) writes what iOS mixes there: 16 bytes that say what the
//! samples are (u32 'IDAU', u32 sample rate, u32 channels, u32 bits per sample), then
//! interleaved PCM, one write per IO cycle. androk passes it to the app over the Unix socket
//! named in ANDROI_AUDIO: a client gets the 16 bytes, then the samples as they are played; one
//! that does not keep up loses whole cycles. After iDroid's kernel/hostlink.cpp (GPL-3.0).

use std::io::Write;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Mutex;

pub const DEVICE: &[u8] = b"/dev/androi-audio";

struct Clients { header: Option<[u8; 16]>, out: Vec<UnixStream> }
static CLIENTS: Mutex<Clients> = Mutex::new(Clients { header: None, out: Vec::new() });

/// Opens the speaker for the guest: the write end of a record pair, whose records a host
/// thread hands to the app. Err: the errno.
pub fn open() -> Result<i32, i32> {
    let mut p = [0i32; 2];
    if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0, p.as_mut_ptr()) } != 0 { return Err(crate::darwin::ENOENT); }
    unsafe { libc::fcntl(p[1], libc::F_SETFL, libc::fcntl(p[1], libc::F_GETFL) | libc::O_NONBLOCK) };
    serve();
    let r = p[0];
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = unsafe { libc::read(r, buf.as_mut_ptr() as _, buf.len()) };
            if n <= 0 { unsafe { libc::close(r) }; return; }
            record(&buf[..n as usize]);
        }
    });
    Ok(p[1])
}

/// A record from the driver: the format, or one cycle of samples.
fn record(b: &[u8]) {
    let mut c = CLIENTS.lock().unwrap();
    if b.len() == 16 && &b[..4] == b"IDAU" { c.header = Some(b.try_into().unwrap()); }
    // A full socket skips the cycle; a closed one, or one that took part of a cycle (the samples
    // after it would be out of step), is dropped: the app connects again.
    c.out.retain_mut(|s| match s.write(b) { Ok(n) => n == b.len(), Err(e) => e.kind() == std::io::ErrorKind::WouldBlock });
}

/// The app's socket, from the first open on.
fn serve() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let Some(path) = std::env::var_os("ANDROI_AUDIO") else { return };
        let _ = std::fs::remove_file(&path);
        let Ok(l) = UnixListener::bind(&path) else { return };
        std::thread::spawn(move || for s in l.incoming().flatten() {
            let mut c = CLIENTS.lock().unwrap();
            if let Some(h) = c.header { if (&s).write_all(&h).is_err() { continue; } }
            let _ = s.set_nonblocking(true);
            c.out.push(s);
        });
    });
}
