//! The speaker: /dev/androi-audio. The guest's audio driver (androaudio/, a CoreAudio server
//! plug-in that audiomxd loads) writes what iOS mixes there: 16 bytes that say what the
//! samples are (u32 'IDAU', u32 sample rate, u32 channels, u32 bits per sample), then
//! interleaved PCM, one write per IO cycle. /dev/androi-volume is iOS's volume, both ways: 8 bytes,
//! u32 'IDVL' and f32 (0 to 1), which the driver writes when iOS's changes and sets when it reads.
//! androk passes the records of both to the app over the Unix socket named in ANDROI_AUDIO, each
//! after its u32 length: a client gets the 16 bytes first; one that does not keep up loses whole
//! records. What the app sends is the phone's volume. After iDroid's kernel/hostlink.cpp (GPL-3.0).

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Mutex;

pub const DEVICE: &[u8] = b"/dev/androi-audio";
pub const VOLUME: &[u8] = b"/dev/androi-volume";

/// The phone's motor for the driver's second device, the actuator: its writes go to the app as they
/// come, a datagram an IO cycle, and nobody waits for them. Without the app the driver tries again later.
pub const HAPTIC: &[u8] = b"/dev/androi-haptic";
pub fn open_haptic() -> Result<i32, i32> {
    use std::os::fd::IntoRawFd;
    let s = std::os::unix::net::UnixDatagram::unbound().map_err(|_| crate::darwin::ENOENT)?;
    s.connect(std::env::var_os("ANDROI_HAPTIC").ok_or(crate::darwin::ENOENT)?).map_err(|_| crate::darwin::ENOENT)?;
    let _ = s.set_nonblocking(true);
    Ok(s.into_raw_fd())
}

/// The microphone: two pipes that the app makes, their names after ANDROI_MIC. The driver reads 16-bit samples, one channel, from the
/// one, and writes a byte to the other in each cycle in which iOS listens. Without them iOS has no microphone.
pub fn mic(path: &[u8]) -> Option<&'static str> {
    match path { b"/dev/androi-mic-pcm" => Some("pcm"), b"/dev/androi-mic-demand" => Some("demand"), _ => None }
}
pub fn open_mic(pipe: &str) -> Result<i32, i32> {
    use std::os::{fd::IntoRawFd, unix::fs::OpenOptionsExt};
    let name = std::env::var("ANDROI_MIC").map_err(|_| crate::darwin::ENOENT)?;
    let f = std::fs::OpenOptions::new().read(true).write(pipe == "demand").custom_flags(libc::O_NONBLOCK).open(format!("{name}-{pipe}"));
    f.map(IntoRawFd::into_raw_fd).map_err(|_| crate::darwin::ENOENT)
}

/// `volume`: the host's end of the guest's volume device.
struct Clients { header: Option<[u8; 16]>, out: Vec<UnixStream>, volume: Option<i32> }
static CLIENTS: Mutex<Clients> = Mutex::new(Clients { header: None, out: Vec::new(), volume: None });

/// Opens the speaker, or its volume, for the guest: its end of a record pair, whose records a host
/// thread hands to the app. Err: the errno.
pub fn open(volume: bool) -> Result<i32, i32> {
    let mut p = [0i32; 2];
    if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0, p.as_mut_ptr()) } != 0 { return Err(crate::darwin::ENOENT); }
    unsafe { libc::fcntl(p[1], libc::F_SETFL, libc::fcntl(p[1], libc::F_GETFL) | libc::O_NONBLOCK) };
    serve();
    let r = p[0];
    if volume { CLIENTS.lock().unwrap().volume = Some(r); }
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = unsafe { libc::read(r, buf.as_mut_ptr() as _, buf.len()) };
            if n <= 0 { break; }
            record(&buf[..n as usize]);
        }
        let mut c = CLIENTS.lock().unwrap();
        if c.volume == Some(r) { c.volume = None; }
        unsafe { libc::close(r) };
    });
    Ok(p[1])
}

/// A record from the driver: the format, one cycle of samples, or iOS's volume.
fn record(b: &[u8]) {
    let mut c = CLIENTS.lock().unwrap();
    if b.len() == 16 && &b[..4] == b"IDAU" { c.header = Some(b.try_into().unwrap()); }
    let f = framed(b);
    // A full socket skips the record; a closed one, or one that took part of it (what comes after
    // would be out of step), is dropped: the app connects again.
    c.out.retain(|s| match send(s.as_raw_fd(), &f) { -1 => std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock, n => n as usize == f.len() });
}

fn framed(b: &[u8]) -> Vec<u8> { [&(b.len() as u32).to_le_bytes(), b].concat() }

/// Never waits: the callers hold the clients' lock.
fn send(fd: i32, b: &[u8]) -> isize { unsafe { libc::send(fd, b.as_ptr() as _, b.len(), libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL) } }

/// The app's socket, from the first open on.
fn serve() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let Some(path) = std::env::var_os("ANDROI_AUDIO") else { return };
        let _ = std::fs::remove_file(&path);
        let Ok(l) = UnixListener::bind(&path) else { return };
        std::thread::spawn(move || for s in l.incoming().flatten() {
            let mut c = CLIENTS.lock().unwrap();
            // About 0.1 s of sound: what the app has not read yet is how late it plays.
            let size = 16384i32;
            unsafe { libc::setsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_SNDBUF, (&raw const size).cast(), 4) };
            if let Some(h) = c.header { if (&s).write_all(&framed(&h)).is_err() { continue; } }
            if let Ok(mut app) = s.try_clone() {
                std::thread::spawn(move || {
                    let mut r = [0u8; 8];
                    while app.read_exact(&mut r).is_ok() {
                        if let Some(v) = CLIENTS.lock().unwrap().volume { send(v, &r); }
                    }
                });
            }
            c.out.push(s);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_and_volume_reach_the_app_and_the_phones_volume_the_driver() {
        let path = std::env::temp_dir().join(format!("androk-audio-{}.sock", std::process::id()));
        unsafe { std::env::set_var("ANDROI_AUDIO", &path) };
        let (speaker, volume) = (open(false).unwrap(), open(true).unwrap());
        let put = |fd: i32, b: &[u8]| assert_eq!(unsafe { libc::write(fd, b.as_ptr() as _, b.len()) }, b.len() as isize);
        let format = [b"IDAU".as_slice(), &48000u32.to_le_bytes(), &2u32.to_le_bytes(), &16u32.to_le_bytes()].concat();
        put(speaker, &format);
        while CLIENTS.lock().unwrap().header.is_none() { std::thread::yield_now(); }
        let mut app = UnixStream::connect(&path).unwrap();
        let mut next = || { let mut n = [0; 4]; app.read_exact(&mut n).unwrap(); let mut b = vec![0; u32::from_le_bytes(n) as usize]; app.read_exact(&mut b).unwrap(); b };
        assert_eq!(next(), format);
        while CLIENTS.lock().unwrap().out.is_empty() { std::thread::yield_now(); }
        put(speaker, &[7; 2048]);
        assert_eq!(next(), [7; 2048]);
        let level = |v: f32| [b"IDVL".as_slice(), &v.to_le_bytes()].concat();
        put(volume, &level(0.5625));
        assert_eq!(next(), level(0.5625));
        app.write_all(&level(0.25)).unwrap();
        let mut p = libc::pollfd { fd: volume, events: libc::POLLIN, revents: 0 };
        assert_eq!(unsafe { libc::poll(&mut p, 1, 5000) }, 1);
        let mut b = [0u8; 8];
        assert_eq!(unsafe { libc::read(volume, b.as_mut_ptr() as _, 8) }, 8);
        assert_eq!(b, level(0.25)[..]);
        std::fs::remove_file(&path).unwrap();
    }
}
