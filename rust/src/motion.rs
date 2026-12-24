//! The phone's motion for iOS (androk/src/hid.rs): the accelerometer and the gyroscope while iOS asks for them, and which
//! way up the phone is, which turns iOS's screen. After iDroid's MotionSensors and MotionAxes (GPL-3.0).

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// How often iOS wants a sample, in microseconds (0: not): the accelerometer, the gyroscope, the way up, (the display), the
/// device motion.
static WANTED: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];
const MOTION: usize = 4;

pub fn want(sensor: u32, us: u32) {
    if let Some(w) = WANTED.get((sensor as usize).wrapping_sub(1)) { w.store(us, Relaxed); }
}

/// UIDeviceOrientation (1 portrait, 2 upside down, 3 its left side down, 4 its right side down, 5 face up, 6 face down) from
/// gravity as iOS has it, in g. Near the edge between two it stays `was`; and while the phone is moved about.
pub fn way_up(x: f32, y: f32, z: f32, was: u32) -> u32 {
    let g = (x * x + y * y + z * z).sqrt();
    if !(0.7..1.3).contains(&g) { return was; }
    let flat = if z < 0.0 { 5 } else { 6 };
    if z.abs() / g > if was == flat { 0.85 } else { 0.93 } { return flat; }
    let turned = x.atan2(-y).to_degrees();
    let from = |to: f32| ((turned - to + 540.0) % 360.0 - 180.0).abs();
    let at = [0.0, 180.0, -90.0, 90.0];
    if (1..=4).contains(&was) && from(at[was as usize - 1]) < 60.0 { return was; }
    (1..=4).min_by(|a, b| from(at[*a as usize - 1]).total_cmp(&from(at[*b as usize - 1]))).unwrap()
}

/// A sample on the screen's axes: Android's are those of the screen as `turns` quarters of a turn left it.
pub fn on_screen(v: [f32; 3], turns: u32) -> [f32; 3] {
    let [x, y, z] = v;
    match turns { 1 => [-y, x, z], 2 => [-x, -y, z], 3 => [y, -x, z], _ => v }
}

/// The phone's attitude on the screen's axes (a quaternion x, y, z, w; on_screen has the turns).
pub fn attitude(q: [f32; 4], turns: u32) -> [f32; 4] {
    let ([x, y, z, w], h) = (q, std::f32::consts::FRAC_1_SQRT_2);
    match turns {
        1 => [(x - y) * h, (y + x) * h, (z - w) * h, (w + z) * h],
        2 => [y, -x, w, -z],
        3 => [(x + y) * h, (y - x) * h, (z + w) * h, (w - z) * h],
        _ => q,
    }
}

#[cfg(target_os = "android")]
mod ndk {
    use std::ffi::{c_char, c_void};
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Event { pub version: i32, pub sensor: i32, pub kind: i32, pub r0: i32, pub time: i64, pub data: [f32; 16], pub flags: u32, pub r1: [i32; 3] }
    #[link(name = "android")]
    unsafe extern "C" {
        pub fn ASensorManager_getInstanceForPackage(p: *const c_char) -> *mut c_void;
        pub fn ASensorManager_getDefaultSensor(m: *mut c_void, kind: i32) -> *const c_void;
        pub fn ASensorManager_createEventQueue(m: *mut c_void, looper: *mut c_void, ident: i32, call: *const c_void, data: *mut c_void) -> *mut c_void;
        pub fn ASensorManager_destroyEventQueue(m: *mut c_void, q: *mut c_void) -> i32;
        pub fn ASensorEventQueue_enableSensor(q: *mut c_void, s: *const c_void) -> i32;
        pub fn ASensorEventQueue_disableSensor(q: *mut c_void, s: *const c_void) -> i32;
        pub fn ASensorEventQueue_setEventRate(q: *mut c_void, s: *const c_void, us: i32) -> i32;
        pub fn ASensorEventQueue_getEvents(q: *mut c_void, e: *mut Event, n: usize) -> isize;
        pub fn ALooper_prepare(opts: i32) -> *mut c_void;
        pub fn ALooper_pollOnce(ms: i32, fd: *mut i32, events: *mut i32, data: *mut *mut c_void) -> i32;
    }
}

/// Runs while iOS does: the sensors are on only while the app is in front.
#[cfg(target_os = "android")]
pub fn run() {
    use ndk::*;
    const ACCEL: i32 = 1;
    const GYRO: i32 = 4;
    const PUSH: i32 = 10; // TYPE_LINEAR_ACCELERATION
    const TURN: i32 = 15; // TYPE_GAME_ROTATION_VECTOR
    let turns = crate::android::screen_turns();
    unsafe {
        let m = ASensorManager_getInstanceForPackage(c"com.androi".as_ptr());
        if m.is_null() { return; }
        let q = ASensorManager_createEventQueue(m, ALooper_prepare(0), 1, std::ptr::null(), std::ptr::null_mut());
        if q.is_null() { return; }
        let phone = [ASensorManager_getDefaultSensor(m, ACCEL), ASensorManager_getDefaultSensor(m, GYRO),
            ASensorManager_getDefaultSensor(m, PUSH), ASensorManager_getDefaultSensor(m, TURN)];
        let (mut on, mut up, mut told) = ([0; 4], 1, 0);
        let (mut spin, mut push) = ([0.0; 3], [0.0; 3]);
        while crate::ios::busy() {
            // 200 a second at most: Android wants a permission for more. The way up needs 5.
            let us = |i: usize| match WANTED[i].load(Relaxed) { 0 => u32::MAX, us => us.clamp(5_000, 200_000) };
            let ask = |i: usize| match i { 0 => us(0).min(200_000), 1 => us(1).min(us(MOTION)), _ => us(MOTION) };
            for (i, s) in phone.iter().enumerate().filter(|(_, s)| !s.is_null()) {
                let us = if crate::ios::IN_FRONT.load(Relaxed) && ask(i) != u32::MAX { ask(i) } else { 0 };
                if us == on[i] { continue; }
                if us == 0 { ASensorEventQueue_disableSensor(q, *s); }
                else { if on[i] == 0 { ASensorEventQueue_enableSensor(q, *s); } ASensorEventQueue_setEventRate(q, *s, us as i32); }
                on[i] = us;
            }
            ALooper_pollOnce(500, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
            let mut e = [std::mem::zeroed::<Event>(); 16];
            let n = ASensorEventQueue_getEvents(q, e.as_mut_ptr(), e.len()).max(0) as usize;
            for e in &e[..n] {
                let v = on_screen([e.data[0], e.data[1], e.data[2]], turns);
                match e.kind {
                    GYRO => { spin = v; if WANTED[1].load(Relaxed) != 0 { crate::ios::sensor(2, v.map(f32::to_degrees)); } continue; }
                    PUSH => { push = v.map(|a| -a / 9.80665); continue; }
                    TURN => {
                        // Some phones begin with "not turned at all" before they know.
                        if e.data[..3] == [0.0; 3] { continue; }
                        let [x, y, z, w] = attitude([e.data[0], e.data[1], e.data[2], e.data[3]], turns);
                        crate::ios::device_motion([x, y, z, w, spin[0], spin[1], spin[2], push[0], push[1], push[2]]);
                        continue;
                    }
                    _ => {}
                }
                // Android tells what holds the phone up, iOS where it is pulled.
                let v = v.map(|a| -a / 9.80665);
                if WANTED[0].load(Relaxed) != 0 { crate::ios::sensor(1, v); }
                up = way_up(v[0], v[1], v[2], up);
                if up != told && crate::ios::sensor(3, [up as f32, 0.0, 0.0]) { told = up; }
            }
        }
        ASensorManager_destroyEventQueue(m, q);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_way_up_follows_the_phone() {
        assert_eq!([(0.0, -1.0, 0.0), (0.0, 1.0, 0.0), (-1.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 0.0, -1.0), (0.0, 0.0, 1.0)].map(|(x, y, z)| way_up(x, y, z, 0)), [1, 2, 3, 4, 5, 6]);
        // Half way to its left side it stays portrait, a little further it does not; then the way back is as long.
        let left = |deg: f32| (-deg.to_radians().sin(), -deg.to_radians().cos());
        let at = |deg, was| { let (x, y) = left(deg); way_up(x, y, 0.0, was) };
        assert_eq!((at(50.0, 1), at(70.0, 1), at(40.0, 3), at(20.0, 3)), (1, 3, 3, 1));
        assert_eq!(way_up(0.0, -2.0, 0.0, 4), 4); // shaken
        // A tablet whose own upright is landscape: its gravity on the screen's axes.
        assert_eq!(on_screen([1.0, 0.0, 0.0], 1), [0.0, 1.0, 0.0]);
        // The attitude agrees with it: what an axis of the screen is in the room does not depend on the phone's own axes.
        let turn = |[x, y, z, w]: [f32; 4], [a, b, c]: [f32; 3]| {
            let t = [2.0 * (y * c - z * b), 2.0 * (z * a - x * c), 2.0 * (x * b - y * a)];
            [a + w * t[0] + y * t[2] - z * t[1], b + w * t[1] + z * t[0] - x * t[2], c + w * t[2] + x * t[1] - y * t[0]]
        };
        let (q, v) = ([0.5, 0.1, 0.7, 0.5f32], [0.3, -0.8, 0.2]);
        for turns in 0..4 {
            let (a, b) = (turn(q, v), turn(attitude(q, turns), on_screen(v, turns)));
            assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5), "{turns}: {a:?} {b:?}");
        }
    }
}
