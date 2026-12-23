//! The camera: /dev/androi-camera (back) and /dev/androi-camera-front, which iOS's capture plug-in
//! (androcam/) opens for each lens it runs, /dev/androi-torch, the LED beside them, and /dev/androi-encoder and
//! /dev/androi-decoder, the phone's video encoder and decoders (androvideo/). Every open is a connection of its own to the app's Unix
//! socket, named in ANDROI_CAMERA (unset or empty: no camera), after one byte for which of them; the
//! plug-in and the app then talk without androk.

use std::io::Write;
use std::os::fd::IntoRawFd;
use std::os::unix::net::UnixStream;

/// Their place here is that byte.
const DEVICES: [&[u8]; 5] = [b"/dev/androi-camera", b"/dev/androi-camera-front", b"/dev/androi-torch", b"/dev/androi-encoder", b"/dev/androi-decoder"];

/// Which of them `path` is.
pub fn device(path: &[u8]) -> Option<u8> { DEVICES.iter().position(|&d| d == path).map(|i| i as u8) }

fn socket() -> Option<std::ffi::OsString> { std::env::var_os("ANDROI_CAMERA").filter(|p| !p.is_empty()) }

/// The app has a camera for iOS.
pub fn on() -> bool { socket().is_some() }

/// The guest's end of a new connection to the app. Err: the errno.
pub fn open(device: u8) -> Result<i32, i32> {
    let connect = || { let mut s = UnixStream::connect(socket()?).ok()?; s.write_all(&[device]).ok()?; Some(s) };
    connect().map(IntoRawFd::into_raw_fd).ok_or(crate::darwin::ENOENT)
}
