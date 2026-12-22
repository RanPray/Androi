//! The camera: /dev/androi-camera (back) and /dev/androi-camera-front, which iOS's capture plug-in
//! (androcam/) opens for each lens it runs. Every open is a connection of its own to the app's Unix
//! socket, named in ANDROI_CAMERA (unset or empty: no camera), after one byte for the lens; the
//! plug-in and the app then talk without androk.

use std::io::Write;
use std::os::fd::IntoRawFd;
use std::os::unix::net::UnixStream;

pub const BACK: &[u8] = b"/dev/androi-camera";
pub const FRONT: &[u8] = b"/dev/androi-camera-front";

fn socket() -> Option<std::ffi::OsString> { std::env::var_os("ANDROI_CAMERA").filter(|p| !p.is_empty()) }

/// The app has a camera for iOS.
pub fn on() -> bool { socket().is_some() }

/// The guest's end of a new connection to the app. Err: the errno.
pub fn open(front: bool) -> Result<i32, i32> {
    let connect = || { let mut s = UnixStream::connect(socket()?).ok()?; s.write_all(&[front as u8]).ok()?; Some(s) };
    connect().map(IntoRawFd::into_raw_fd).ok_or(crate::darwin::ENOENT)
}
