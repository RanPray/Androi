//! The panel: the frames iOS presents go to the Android app over a Unix socket, whose path
//! the app gives in ANDROI_PANEL (every androk process inherits it). After iDroid's hostlink
//! (GPL-3.0): a frame is u32 'IDFB', u32 width, u32 height, u32 sequence, all little-endian,
//! then width * height * 4 bytes of RGBA. 'IDSR', a motion sensor (hid.rs) and the microseconds between its samples that iOS
//! wants (0: none), and 0, comes when that changes; as sensor 4 the display itself: 1 on, 2 off; as 6 the brightness slider: 1 to 65537, 0 not known. The process that
//! presents (backboardd) serves it.

use std::io::Write;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Condvar, Mutex, OnceLock};

pub const MAGIC: u32 = u32::from_le_bytes(*b"IDFB");

/// The newest frame, and how often iOS wants each sensor's samples; last, the display.
struct Panel { news: Mutex<(Option<Vec<u8>>, [u32; 6])>, ready: Condvar }

/// Opens the socket. Touches need it even when the GPU host shows every frame and present never runs.
pub fn serve() { panel(); }

/// The panel, served from the first swap on; None without ANDROI_PANEL.
fn panel() -> Option<&'static Panel> {
    static P: OnceLock<Option<&'static Panel>> = OnceLock::new();
    *P.get_or_init(|| {
        let path = std::env::var_os("ANDROI_PANEL")?;
        let _ = std::fs::remove_file(&path);
        let l = UnixListener::bind(&path).map_err(|e| crate::ipc::log(&format!("androk: panel {path:?}: {e}"))).ok()?;
        let p: &'static Panel = Box::leak(Box::new(Panel { news: Mutex::new((None, [0, 0, 0, 1, 0, 0])), ready: Condvar::new() }));
        crate::ipc::log("androk: panel socket open");
        // locationd is another process than this one: what it wants of the sensors comes through the shared memory.
        #[cfg(target_arch = "aarch64")]
        std::thread::spawn(|| crate::hid::hear(|kind, us| rate(kind, us)));
        std::thread::spawn(move || {
            // Each viewer gets the frames from when it connects; one that left ends at its next write.
            for c in l.incoming().flatten() {
                if let Ok(r) = c.try_clone() { std::thread::spawn(move || touches(r)); }
                std::thread::spawn(move || send(p, c));
            }
        });
        Some(p)
    })
}

/// Writes each newest frame; a slow viewer skips frames, never part of one.
fn send(p: &Panel, mut c: UnixStream) {
    let mut told = [0; 6];
    loop {
        let (mut out, rates) = {
            let mut g = p.news.lock().unwrap();
            while g.0.is_none() && g.1 == told { g = p.ready.wait(g).unwrap(); }
            (g.0.take().unwrap_or_default(), g.1)
        };
        for (kind, _) in rates.iter().enumerate().filter(|(i, us)| told[*i] != **us) {
            for v in [u32::from_le_bytes(*b"IDSR"), kind as u32 + 1, rates[kind], 0] { out.extend(v.to_le_bytes()); }
        }
        told = rates;
        if c.write_all(&out).is_err() { return; }
    }
}

/// iOS turned its display on or off: the app hides the last frame, and lets the phone's screen go off.
pub fn power(on: bool) {
    crate::ipc::log(if on { "androk: the display is on" } else { "androk: the display is off" });
    rate(4, if on { 1 } else { 2 });
}

/// Tells the app how often iOS wants samples of a sensor (1 to 3 and 5, hid.rs; 6: the brightness). Only in the process with the panel.
fn rate(kind: usize, us: u32) {
    let Some(p) = panel() else { return };
    p.news.lock().unwrap().1[kind - 1] = us;
    p.ready.notify_all();
}

/// One frame from a 32-bit BGRA surface: `bpr` bytes a row at `px`.
pub fn present(w: u32, h: u32, bpr: usize, px: *const u8, seq: u32) {
    let Some(p) = panel() else { return };
    let f = encode(w, h, bpr, unsafe { std::slice::from_raw_parts(px, bpr * h as usize) }, seq);
    p.news.lock().unwrap().0 = Some(f);
    p.ready.notify_all();
}

/// The header, then the rows as RGBA with the padding at each row's end left out.
pub fn encode(w: u32, h: u32, bpr: usize, bgra: &[u8], seq: u32) -> Vec<u8> {
    let mut f = Vec::with_capacity(16 + (w * h * 4) as usize);
    for v in [MAGIC, w, h, seq] { f.extend(v.to_le_bytes()); }
    for row in bgra.chunks(bpr).take(h as usize) {
        for px in row[..w as usize * 4].chunks_exact(4) { f.extend([px[2], px[1], px[0], 255]); }
    }
    f
}

#[cfg(test)]
mod tests {
    /// The GPU host shows the frames itself: the socket must open without one.
    #[test]
    fn socket_opens_without_a_frame() {
        let path = std::env::temp_dir().join(format!("androk-panel-{}", std::process::id()));
        std::env::set_var("ANDROI_PANEL", &path);
        super::serve();
        assert!(std::os::unix::net::UnixStream::connect(&path).is_ok());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn frame_is_rgba_without_row_padding() {
        // 2x2, 12 bytes a row: blue, red, then padding.
        let bgra = [255, 0, 0, 255, 0, 0, 255, 255, 9, 9, 9, 9, 255, 0, 0, 255, 0, 0, 255, 255, 9, 9, 9, 9];
        let f = super::encode(2, 2, 12, &bgra, 7);
        assert_eq!(&f[..4], b"IDFB");
        assert_eq!(u32::from_le_bytes(f[12..16].try_into().unwrap()), 7);
        assert_eq!(f.len(), 16 + 16);
        assert_eq!(&f[16..24], &[0, 0, 255, 255, 255, 0, 0, 255]);
    }
}

/// Frames iOS gave the screen.
pub static SWAPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// A swipe ended and no frame came since it began: the screen hangs. Two seconds later, if still so, the
/// log gets every thread of the compositor, SpringBoard and the open apps (4 times at most).
fn watch(swaps: u32) {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static TOLD: AtomicU32 = AtomicU32::new(0);
    if SWAPS.load(Relaxed) != swaps || TOLD.load(Relaxed) >= 4 { return; }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(2));
        if SWAPS.load(Relaxed) != swaps || TOLD.fetch_add(1, Relaxed) >= 4 { return; }
        crate::ipc::log(&format!("androk: no frame since a swipe began, frame {swaps}: thread dump"));
        crate::display::tell_last();
        #[cfg(target_arch = "aarch64")]
        for (pid, _, _, exe) in crate::ipc::tasks() {
            let app = exe.contains(".app/") && !exe.contains(".appex/") && (exe.contains("/Applications/") || exe.contains("/Bundle/Application/"));
            if app || exe.ends_with("/backboardd") || exe.ends_with("/SpringBoard") { crate::run::dump_threads(pid); }
        }
    });
}

/// Input from the viewer, 5 words each: 'IDTC', finger, phase (0 down, 1 move, 2 up, 3 cancel), f32 x, y
/// (0..1); 'IDKY', usage page | usage << 16, down, 0, 0; 'IDSN', sensor, f32 x, y, z (hid.rs); 'IDDM', the
/// phone's attitude (a quaternion x, y, z, w), rotation rate and own acceleration as 10 f32, and 0; 'IDBT' and the 9 words
/// of a battery reading; or 'IDNT' and the network (net::Link).
fn touches(mut c: UnixStream) {
    use std::io::Read;
    let mut b = [0u8; 20];
    let mut first = true;
    let (mut swaps, mut moves) = (0, 0); // at the last finger down
    while c.read_exact(&mut b).is_ok() {
        let v = |i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
        match &b[..4] {
            b"IDTC" => {}
            b"IDKY" => { crate::hid::button(v(1), v(2) != 0); continue; }
            b"IDSN" => { crate::hid::sensor(v(1), f32::from_bits(v(2)), f32::from_bits(v(3)), f32::from_bits(v(4))); continue; }
            b"IDDM" => {
                let mut rest = [0u8; 28];
                if c.read_exact(&mut rest).is_err() { return; }
                crate::hid::device_motion(&[&b[4..], &rest[..24]].concat());
                continue;
            }
            b"IDBT" => {
                let mut rest = [0u8; 20];
                if c.read_exact(&mut rest).is_err() { return; }
                let all = [&b[4..], &rest[..]].concat();
                crate::ipc::battery_report(std::array::from_fn(|i| i32::from_le_bytes(all[i * 4..i * 4 + 4].try_into().unwrap())));
                continue;
            }
            b"IDNT" => {
                let mut l = [0u8; crate::net::LINK_BYTES];
                l[..16].copy_from_slice(&b[4..]);
                if c.read_exact(&mut l[16..]).is_err() { return; }
                let l = crate::net::Link::from_bytes(&l);
                if crate::ipc::set_link(l) {
                    crate::ipc::log(&format!("androk: network {} {} from the app", ["none", "", "cable", "Wi-Fi", "", "mobile"].get(l.kind as usize).unwrap_or(&""), std::net::Ipv4Addr::from(l.addr)));
                }
                continue;
            }
            _ => return,
        }
        if std::mem::take(&mut first) { crate::ipc::log("androk: first touch from the app"); }
        match v(2) {
            0 => (swaps, moves) = (SWAPS.load(std::sync::atomic::Ordering::Relaxed), 0),
            1 => moves += 1,
            _ => {}
        }
        if v(2) != 1 {
            let t = crate::ipc::monotonic();
            crate::ipc::log(&format!("androk: finger {} {} at {:.2} {:.3}, frame {}, {}.{:03} s", v(1), ["down", "", "up", "cancelled"][v(2).min(3) as usize],
                f32::from_bits(v(3)), f32::from_bits(v(4)), SWAPS.load(std::sync::atomic::Ordering::Relaxed), t.as_secs(), t.subsec_millis()));
        }
        crate::hid::touch(v(1), v(2), f32::from_bits(v(3)), f32::from_bits(v(4)));
        if v(2) == 2 && moves > 5 { watch(swaps); }
    }
}
