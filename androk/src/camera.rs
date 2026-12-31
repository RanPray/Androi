//! The camera: /dev/androi-camera (back), /dev/androi-camera-front and /dev/androi-camera-wide (back, ultra wide), which iOS's
//! capture plug-in (androcam/) opens for each lens it runs, /dev/androi-torch, the LED beside them, and /dev/androi-encoder and
//! /dev/androi-decoder, the phone's video encoder and decoders (androvideo/). Every open is a connection of its own to the app's Unix
//! socket, named in ANDROI_CAMERA (unset or empty: none of them), after one byte for which of them; the
//! plug-in and the app then talk without androk. ANDROI_LENSES=0 leaves only the encoder and the decoders:
//! videos play with the cameras switched off.

use std::io::Write;
use std::os::fd::IntoRawFd;
use std::os::unix::net::UnixStream;

/// Their place here is that byte.
const DEVICES: [&[u8]; 6] = [b"/dev/androi-camera", b"/dev/androi-camera-front", b"/dev/androi-torch", b"/dev/androi-encoder", b"/dev/androi-decoder", b"/dev/androi-camera-wide"];

/// Which of them `path` is.
pub fn device(path: &[u8]) -> Option<u8> { DEVICES.iter().position(|&d| d == path).map(|i| i as u8) }

fn socket() -> Option<std::ffi::OsString> { std::env::var_os("ANDROI_CAMERA").filter(|p| !p.is_empty()) }

/// The app has a camera for iOS.
pub fn on() -> bool { socket().is_some() && std::env::var_os("ANDROI_LENSES").is_none_or(|v| v != "0") }

/// Whether the device needs the cameras: the lenses and the LED.
fn of_the_cameras(device: u8) -> bool { device < 3 || device == 5 }

/// The guest's end of a new connection to the app. Err: the errno.
pub fn open(device: u8) -> Result<i32, i32> {
    if of_the_cameras(device) && !on() { return Err(crate::darwin::ENOENT); }
    let connect = || { let mut s = UnixStream::connect(socket()?).ok()?; s.write_all(&[device]).ok()?; Some(s) };
    connect().map(IntoRawFd::into_raw_fd).ok_or(crate::darwin::ENOENT)
}
