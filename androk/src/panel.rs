//! The panel: the frames iOS presents go to the Android app over a Unix socket, whose path
//! the app gives in ANDROI_PANEL (every androk process inherits it). After iDroid's hostlink
//! (GPL-3.0): a frame is u32 'IDFB', u32 width, u32 height, u32 sequence, all little-endian,
//! then width * height * 4 bytes of RGBA. The process that presents (backboardd) serves it.

use std::io::Write;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Condvar, Mutex, OnceLock};

pub const MAGIC: u32 = u32::from_le_bytes(*b"IDFB");

struct Panel { frame: Mutex<Option<Vec<u8>>>, ready: Condvar }

/// Opens the socket. Touches need it even when the GPU host shows every frame and present never runs.
pub fn serve() { panel(); }

/// The panel, served from the first swap on; None without ANDROI_PANEL.
fn panel() -> Option<&'static Panel> {
    static P: OnceLock<Option<&'static Panel>> = OnceLock::new();
    *P.get_or_init(|| {
        let path = std::env::var_os("ANDROI_PANEL")?;
        let _ = std::fs::remove_file(&path);
        let l = UnixListener::bind(&path).map_err(|e| crate::ipc::log(&format!("androk: panel {path:?}: {e}"))).ok()?;
        let p: &'static Panel = Box::leak(Box::new(Panel { frame: Mutex::new(None), ready: Condvar::new() }));
        crate::ipc::log("androk: panel socket open");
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
    loop {
        let f = {
            let mut g = p.frame.lock().unwrap();
            while g.is_none() { g = p.ready.wait(g).unwrap(); }
            g.take().unwrap()
        };
        if c.write_all(&f).is_err() { return; }
    }
}

/// One frame from a 32-bit BGRA surface: `bpr` bytes a row at `px`.
pub fn present(w: u32, h: u32, bpr: usize, px: *const u8, seq: u32) {
    let Some(p) = panel() else { return };
    let f = encode(w, h, bpr, unsafe { std::slice::from_raw_parts(px, bpr * h as usize) }, seq);
    *p.frame.lock().unwrap() = Some(f);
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

/// Input from the viewer, 5 words each: 'IDTC', finger, phase (0 down, 1 move, 2 up, 3 cancel), f32 x, y
/// (0..1); 'IDKY', consumer usage, down, 0, 0; or 'IDBT' and the 9 words of a battery reading.
fn touches(mut c: UnixStream) {
    use std::io::Read;
    let mut b = [0u8; 20];
    let mut first = true;
    while c.read_exact(&mut b).is_ok() {
        let v = |i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
        match &b[..4] {
            b"IDTC" => {}
            b"IDKY" => { crate::hid::button(v(1) & 0xffff, v(2) != 0); continue; }
            b"IDBT" => {
                let mut rest = [0u8; 20];
                if c.read_exact(&mut rest).is_err() { return; }
                let all = [&b[4..], &rest[..]].concat();
                crate::ipc::battery_report(std::array::from_fn(|i| i32::from_le_bytes(all[i * 4..i * 4 + 4].try_into().unwrap())));
                continue;
            }
            _ => return,
        }
        if std::mem::take(&mut first) { crate::ipc::log("androk: first touch from the app"); }
        crate::hid::touch(v(1), v(2), f32::from_bits(v(3)), f32::from_bits(v(4)));
    }
}
