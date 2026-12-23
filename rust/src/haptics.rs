//! iOS's taps on the phone's motor. iOS renders its haptics as sound for an actuator (androaudio/):
//! 48000 samples a second, 16 bits, one channel, which androk passes on as they come, a datagram a
//! cycle. `Detector` finds the taps and the longer vibrations in that waveform and Android plays
//! them. After iDroid's HapticDetector, HapticLink and Haptics (GPL-3.0).

use std::io::ErrorKind;
use std::time::Duration;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Event {
    /// Its strength, 0 to 1, and its pitch in Hz.
    Tap(f32, f32),
    /// A vibration starts or goes on, told again within AGAIN_MS until `Rest`.
    Hold(f32),
    Rest,
}

const FLOOR: i32 = 250; // of 32768: below, silence
const FULL: f32 = 24000.0; // a tap of intensity 1
const FAINT: i32 = 1500; // a first half-wave below may only lead in to the tap
const LEAD_MS: u64 = 12; // for this long
const RATTLE_MS: u64 = 4; // a click of fast swings (the time picker's) has had its top
const QUIET_MS: u64 = 8; // silence that ends an event
const STEADY_MS: u64 = 24; // a tap has lost much of its strength by then
const ATTACK_MS: u64 = 15; // between two taps' starts, at least
const UPDATE_MS: u64 = 30; // between two strengths of a vibration
const AGAIN_MS: u64 = 1000;
const STEADY: f32 = 0.7; // of its highest in UPDATE_MS: less, and it is dying away
const SWING_MS: u64 = 2; // without a sample above the floor: between two half-waves

const fn ms(n: u64) -> u64 { n * 48 }

/// A tap is told at the end of its first half-wave, 2 to 8 ms in, which has both its strength and
/// its pitch: waiting for its end would be felt. What goes on and does not die away is a vibration.
#[derive(Default)]
pub struct Detector {
    now: u64,
    started: Option<u64>, // the event's first sample
    last_loud: u64,
    last_tap: u64,                               // when the last tap of this event began
    lobe: (u64, u64, i32, i32),                  // the half-wave under way: its start, its top's time, its peak, its sign
    previous: i32,                               // the half-wave before
    tap: i32,                                    // the first of the last tap
    held: bool,
    window: (i32, u64),                          // the highest since the last strength told, and since when
    told: (f32, u64),
    pitch: f32,
    out: Vec<Event>,
}

impl Detector {
    /// 16-bit little-endian samples: what they say.
    pub fn feed(&mut self, pcm: &[u8]) -> Vec<Event> {
        for s in pcm.chunks_exact(2) { self.sample(i16::from_le_bytes([s[0], s[1]]) as i32); }
        std::mem::take(&mut self.out)
    }
    pub fn active(&self) -> bool { self.started.is_some() }
    /// No more samples come, and none said that the event is over.
    pub fn end(&mut self) -> Vec<Event> {
        if self.started.take().is_some() {
            if self.tap == 0 && self.previous > FAINT / 2 { self.tap(self.previous, self.pitch); }
            if self.held { self.out.push(Event::Rest); }
        }
        std::mem::take(&mut self.out)
    }

    fn sample(&mut self, v: i32) {
        let t = self.now;
        self.now += 1;
        let level = v.abs();
        if level >= FLOOR { self.last_loud = t; }
        let Some(started) = self.started else {
            if level < FLOOR { return; }
            *self = Detector { now: self.now, started: Some(t), last_loud: t, last_tap: t, lobe: (t, t, 0, v.signum()), window: (0, t), told: self.told, out: std::mem::take(&mut self.out), ..Default::default() };
            return self.sample_in(t, t, v);
        };
        if t - self.last_loud > ms(QUIET_MS) { let e = self.end(); self.out = e; return; }
        self.sample_in(started, t, v)
    }

    fn sample_in(&mut self, started: u64, t: u64, v: i32) {
        let level = v.abs();
        if self.tap == 0 && self.previous >= FAINT && t - started >= ms(RATTLE_MS) { self.tap(self.previous, self.pitch); }
        let sign = if level < FLOOR { 0 } else { v.signum() };
        if sign != self.lobe.3 {
            if self.lobe.3 != 0 { self.end_lobe(started, t); }
            self.lobe = (t, t, 0, sign);
        }
        if level > self.lobe.2 { (self.lobe.1, self.lobe.2) = (t, level); }
        self.window.0 = self.window.0.max(level);
        if self.tap != 0 && t - self.window.1 >= ms(UPDATE_MS) {
            let latest = self.previous.max(self.lobe.2);
            if self.held { self.hold(t, self.window.0); }
            else if t - self.last_loud <= ms(SWING_MS) && latest as f32 >= STEADY * self.window.0 as f32 { self.hold(t, latest); }
            else { self.window = (0, t); }
        }
    }

    fn tap(&mut self, peak: i32, hz: f32) {
        self.out.push(Event::Tap((peak as f32 / FULL).min(1.0), hz));
        self.last_tap = self.lobe.0;
        self.tap = peak;
        self.window = (0, self.now - 1); // what follows is judged without it
    }

    fn hold(&mut self, t: u64, peak: i32) {
        let strength = (peak as f32 / FULL).min(1.0);
        if !self.held || (strength - self.told.0).abs() > 0.08 || t - self.told.1 >= ms(AGAIN_MS) {
            self.out.push(Event::Hold(strength));
            self.told = (strength, t);
        }
        self.held = true;
        self.window = (0, t);
    }

    /// A half-wave is over: the first of an event that is not faint is a tap, and so is one that jumps out of it.
    fn end_lobe(&mut self, started: u64, t: u64) {
        let (_, top, peak, _) = self.lobe;
        // From its top down: the way up is the attack's too, and longer.
        let hz = (12000.0 / (t - top).max(1) as f32).clamp(60.0, 400.0);
        self.pitch = if self.pitch == 0.0 { hz } else { self.pitch + (hz - self.pitch) / 8.0 };
        let first = self.tap == 0;
        let highest = if first { peak.max(self.previous) } else { peak };
        if first && (highest < FAINT && t - started < ms(LEAD_MS) || hz >= 400.0 && t - started < ms(RATTLE_MS)) { self.previous = highest; return; }
        if first || t - self.last_tap >= ms(ATTACK_MS) && peak > 2 * self.previous && !self.held { self.tap(highest, hz); }
        else if !self.held && t - self.last_tap >= ms(STEADY_MS) && peak as f32 >= 0.75 * self.tap.max(self.previous) as f32 { self.hold(t, peak); }
        self.previous = peak;
    }
}

/// Plays iOS's haptics while it runs. `path`: where androk sends them.
pub fn play(path: std::path::PathBuf) {
    let Ok(s) = std::os::unix::net::UnixDatagram::bind(&path) else { return };
    let (mut d, mut buf) = (Detector::default(), vec![0u8; 1 << 15]);
    while crate::ios::busy() {
        // iOS stops its actuator without a word: an event ends with the samples.
        let _ = s.set_read_timeout(Some(Duration::from_millis(if d.active() { 60 } else { 1000 })));
        let events = match s.recv(&mut buf) {
            Ok(n) => d.feed(&buf[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => d.end(),
            Err(_) => break,
        };
        for e in events { vibrate(e); }
    }
    vibrate(Event::Rest);
}

fn vibrate(_e: Event) {
    #[cfg(target_os = "android")]
    crate::android::vibrate(&match _e {
        Event::Tap(strength, hz) => format!("tap {strength} {hz}"),
        Event::Hold(strength) => format!("hold {strength}"),
        Event::Rest => "rest".into(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` ms of a sine at `hz`, its strength given by the time (ms).
    fn wave(n: usize, hz: f32, level: impl Fn(f32) -> f32) -> Vec<u8> {
        (0..n * 48).flat_map(|i| { let t = i as f32 / 48000.0; ((level(t * 1000.0) * (t * hz * std::f32::consts::TAU).sin()) as i16).to_le_bytes() }).collect()
    }

    #[test]
    fn a_tap_is_one_and_a_vibration_holds() {
        let mut d = Detector::default();
        // A cycle and a half of 150 Hz, then silence.
        let e = d.feed(&[wave(10, 150.0, |_| 12000.0), vec![0; 48 * 2 * 40]].concat());
        assert!(matches!(e[..], [Event::Tap(s, hz)] if (0.45..0.55).contains(&s) && (120.0..180.0).contains(&hz)), "{e:?}");
        assert!(!d.active());
        // One that dies away stays a tap; one that goes on is a vibration, until it ends.
        let e = d.feed(&[wave(60, 150.0, |t| 12000.0 * (-t / 10.0).exp()), vec![0; 48 * 2 * 40]].concat());
        assert!(matches!(e[..], [Event::Tap(..)]), "{e:?}");
        let e = d.feed(&[wave(400, 150.0, |_| 12000.0), vec![0; 48 * 2 * 40]].concat());
        assert!(matches!(e[..], [Event::Tap(..), Event::Hold(_), Event::Rest]), "{e:?}");
        // The samples stop in the middle of one.
        assert!(d.feed(&wave(400, 150.0, |_| 12000.0)).ends_with(&[Event::Hold(0.5)]) && d.end() == [Event::Rest]);
    }
}
