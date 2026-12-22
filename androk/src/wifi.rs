//! The Wi-Fi iOS sees: en0 as a card that is joined to one access point, which stands for whatever network
//! Android uses. IO80211.framework (wifid) asks about it with two ioctls; PF_SYSTEM sockets carry the kernel
//! events that say when it changed (wifid, configd). After iDroid's kernel/wifi.cpp (GPL-3.0).

use crate::darwin::EINVAL;
use crate::net::{self, Link};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};

const EIO: i32 = 5;
const ENXIO: i32 = 6;
const EOPNOTSUPP: i32 = 102;
const NOISE: i32 = -95; // dBm

/// In the shared arena: iOS turned its Wi-Fi off, and how often it asked for a scan and to join.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Radio { pub off: u32, pub scans: u32, pub joins: u32 }

/// The radio and its network now.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Air { radio: Radio, link: Link }

fn words(w: &[u32]) -> Vec<u8> { w.iter().flat_map(|v| v.to_le_bytes()).collect() }

/// struct apple80211_channel: version, number, flags (the band, 20 or 80 MHz, active).
fn channel(mhz: u32) -> [u32; 3] {
    let n = match mhz { 2484 => 14, 2412..=2472 => (mhz - 2407) / 5, 5180..=5885 => (mhz - 5000) / 5, 5955..=7115 => (mhz - 5950) / 5, _ => 36 };
    [1, n, if mhz / 1000 == 2 { 0x8a } else { 0x490 }]
}
const CHANNELS: [u32; 37] = [2412, 2417, 2422, 2427, 2432, 2437, 2442, 2447, 2452, 2457, 2462, 2467, 2472, 5180, 5200, 5220, 5240, 5260, 5280, 5300, 5320,
    5500, 5520, 5540, 5560, 5580, 5600, 5620, 5640, 5660, 5680, 5700, 5745, 5765, 5785, 5805, 5825];

impl Air {
    pub fn now() -> Air { Air { radio: crate::ipc::radio(), link: net::now().1 } }
    fn on(&self) -> bool { self.radio.off == 0 }
    fn joined(&self) -> bool { self.on() && self.link.up() }
    /// Android may not say (another kind of network, no permission): a good signal at 5 GHz.
    fn rssi(&self) -> i32 { if self.link.rssi == 0 { -50 } else { self.link.rssi.clamp(-100, -20) } }
    fn mhz(&self) -> u32 { if self.link.mhz == 0 { 5180 } else { self.link.mhz } }
    fn mbps(&self) -> u32 { if self.link.mbps == 0 { 433 } else { self.link.mbps } }
    fn name(&self) -> &[u8] { match &self.link.name[..self.link.name_len.min(32) as usize] { [] => b"Android", n => n } }
    /// The access point's address, one of its own for every name.
    fn bssid(&self) -> [u8; 6] {
        let h = self.name().iter().fold(0x811c_9dc5u32, |h, &c| (h ^ c as u32).wrapping_mul(0x0100_0193)).to_le_bytes();
        [0x02, 0x41, h[0], h[1], h[2], h[3]]
    }

    /// The beacon's elements: name, rates, and WPA2 with a password unless the network has none.
    fn elements(&self) -> Vec<u8> {
        let mut out = vec![];
        let mut add = |id: u8, b: &[u8]| { out.extend([id, b.len() as u8]); out.extend(b); };
        add(0, self.name());
        add(1, &[0x82, 0x84, 0x8b, 0x96, 0x0c, 0x12, 0x18, 0x24]);
        add(50, &[0x30, 0x48, 0x60, 0x6c]);
        if !self.link.open() { add(48, &[1, 0, 0, 0x0f, 0xac, 4, 1, 0, 0, 0x0f, 0xac, 4, 1, 0, 0, 0x0f, 0xac, 2, 0, 0]); } // CCMP, CCMP, PSK
        out
    }
    /// struct apple80211_scan_result, for the `len` bytes there are; `room` is for the elements (0: not said).
    fn found(&self, len: usize, room: usize) -> Vec<u8> {
        let mut m = vec![0u8; len];
        let mut put = |at: usize, b: &[u8]| m[at..at + b.len()].copy_from_slice(b);
        put(0, &words(&[1])); // version
        put(4, &words(&channel(self.mhz())));
        for (at, v) in [(0x10, 1), (0x12, NOISE), (0x14, self.rssi() - NOISE), (0x16, self.rssi()), (0x18, 100), (0x1a, if self.link.open() { 0x421 } else { 0x431 })] { put(at, &(v as i16).to_le_bytes()); }
        put(0x1c, &self.bssid());
        put(0x22, &[12]);
        put(0x24, &words(&[1, 2, 5, 11, 6, 9, 12, 18, 24, 36, 48, 54]));
        put(0x60, &[self.name().len() as u8]);
        put(0x61, self.name());
        let e = self.elements();
        let n = e.len().min(len - 0x8c).min(if room == 0 { usize::MAX } else { room });
        put(0x8a, &(n as u16).to_le_bytes());
        put(0x8c, &e[..n]);
        m
    }
    /// apple80211_link_changed_event_data.
    fn link_data(&self) -> Vec<u8> {
        let mut m = words(&[!self.joined() as u32, self.rssi() as u32, 0, 0, 0, 0, 0, 0]);
        m[8..10].copy_from_slice(&((self.rssi() - NOISE) as u16).to_le_bytes());
        m[10..12].copy_from_slice(&(NOISE as u16).to_le_bytes());
        m
    }
}

// ---- The ioctls ----

/// The scan's results are read one by one until EIO: whether the one there is was read.
static READ: AtomicBool = AtomicBool::new(false);

enum Answer { Data(Vec<u8>), Value(i32) }

fn get(a: &Air, what: u32, data: &[u8]) -> Result<Answer, i32> {
    use Answer::*;
    let len = data.len();
    let joined = a.joined();
    Ok(match what {
        5 | 18 | 57 | 96 => Value(0), // POWERSAVE, INT_MIT, WOW_PARAMETERS, VIRTUAL_IF_ROLE
        7 => Value(20), // TXPOWER, dBm
        8 => Value(if joined { a.mbps() as i32 } else { 0 }), // RATE
        12 => { // CARD_CAPABILITIES: AES, CCM, power management, short preamble and slot, WPA2, WME, SGI
            let mut bits = vec![0u8; 32];
            for b in [2, 3, 6, 9, 10, 14, 17, 19, 20] { bits[b / 8] |= 1 << (b % 8); }
            Data(bits)
        }
        15 | 28 => Value(1), // OP_MODE: a station; LOCALE
        19 => Data(words(&[1, 1, a.on() as u32, 0, 0, 0])), // POWER, for up to four radios
        21 => Value(if joined { 1 } else { 2 }), // ASSOCIATE_RESULT: success, failure
        39 => Value(2), // TX_NSS
        43 | 44 => Data([&b"Androi"[..], &[0; 250]].concat()), // DRIVER_VERSION, HARDWARE_VERSION
        50 | 51 => Data(b"US\0".to_vec()), // COUNTRY_CODE
        97 => Data([&b"en0"[..], &[0; 13]].concat()), // VIRTUAL_IF_PARENT
        106 => Data(words(&[1, -100i32 as u32, -20i32 as u32, -80i32 as u32])), // RSSI_BOUNDS
        27 | 254 => Data([words(&[1, CHANNELS.len() as u32]), CHANNELS.iter().flat_map(|&f| words(&channel(f))).collect()].concat()), // SUPPORTED_CHANNELS
        207 if len >= 10016 => { // CHANNELS_INFO
            let mut m = vec![0u8; 10016];
            m[12..14].copy_from_slice(&(CHANNELS.len() as u16).to_le_bytes());
            for (i, c) in CHANNELS.iter().map(|&f| channel(f)).enumerate() {
                m[0x32e + i] = c[1] as u8;
                m[0x12d0 + i * 4..0x12d4 + i * 4].copy_from_slice(&c[2].to_le_bytes());
            }
            Data(m)
        }
        11 => { // SCAN_RESULT
            if !joined || READ.swap(true, Relaxed) { return Err(EIO); }
            return get(a, 103, data);
        }
        390 => return Err(EIO), // BATCH_SCAN_RESULT: none
        13 => Value(if joined { 4 } else { 0 }), // STATE: RUN or INIT
        14 => Data(words(&[1, 0x1ff, if !joined { 0 } else if a.mhz() < 4000 { 0x10 } else { 0x80 }])), // PHY_MODE: 11n, 11ac
        80 => Data(a.link_data()), // LINK_CHANGED_EVENT_DATA
        1 | 2 | 4 | 9 | 16 | 17 | 103 if !joined => return Err(ENXIO),
        1 => Data(a.name().to_vec()), // SSID
        2 => Data(words(&[1, 1, if a.link.open() { 0 } else { 8 }, 0])), // AUTH_TYPE: open, then WPA2-PSK
        4 => Data([words(&[1]), words(&channel(a.mhz()))].concat()), // CHANNEL
        9 => Data(a.bssid().to_vec()), // BSSID
        16 | 17 => { // RSSI, NOISE: version, radios, dBm, per antenna and together, twice
            let v = if what == 16 { a.rssi() } else { NOISE } as u32;
            Data(words(&[1, 1, 0, v, 0, 0, 0, v, v, 0, 0, 0, v, 0, 0]))
        }
        103 if len >= 0xc0 => Data(a.found(len, u16::from_le_bytes([data[0x8a], data[0x8b]]) as usize)), // CURRENT_NETWORK
        103 | 207 => return Err(EINVAL),
        _ => {
            crate::ipc::log(&format!("androk: Wi-Fi get {what}, {len} bytes: missing"));
            return Err(EOPNOTSUPP);
        }
    })
}

fn set(what: u32, value: u32, data: &[u8]) -> Result<u64, i32> {
    match what {
        10 | 86 => { // SCAN_REQ, SCAN_REQ_MULTIPLE
            if crate::ipc::radio().off != 0 { return Err(ENXIO); }
            READ.store(false, Relaxed);
            crate::ipc::set_radio(|r| r.scans += 1);
        }
        // POWER: version, radios, a state for each. Off is iOS's alone: its network goes, Android's stays.
        19 => {
            let on = match data { [] => value != 0, d if d.len() < 12 => return Err(EINVAL), d => d[8..12] != [0; 4] };
            // The state it has is no news: wifid sets it again at each event.
            if on == (crate::ipc::radio().off != 0) {
                crate::ipc::set_radio(|r| r.off = !on as u32);
                crate::ipc::log(&format!("androk: iOS turned Wi-Fi {}", if on { "on" } else { "off" }));
            }
        }
        20 => crate::ipc::set_radio(|r| r.joins += 1), // ASSOCIATE: to the one there is
        5 | 22 | 28 | 50 => {} // POWERSAVE, DISASSOCIATE, LOCALE, COUNTRY_CODE
        _ => crate::ipc::log(&format!("androk: Wi-Fi set {what} = {value}, {} bytes: missing", data.len())),
    }
    Ok(0)
}

/// SIOCGA80211, SIOCSA80211: struct apple80211req {name[16], type, value, length, data}.
pub fn ioctl(wants: bool, req: &mut [u8]) -> Result<u64, i32> {
    let w = |i: usize| u32::from_le_bytes(req[i..i + 4].try_into().unwrap());
    let (what, value, len) = (w(16), w(20), w(24) as usize);
    let data = net::guest(u64::from_le_bytes(req[32..40].try_into().unwrap()), len);
    if !wants { return set(what, value, data); }
    match get(&Air::now(), what, data)? {
        Answer::Value(v) => {
            req[20..24].copy_from_slice(&v.to_le_bytes());
            if what == 13 && data.len() >= 8 { data[..8].copy_from_slice(&words(&[1, v as u32])); }
        }
        Answer::Data(d) => {
            let n = d.len().min(data.len());
            data.fill(0);
            data[..n].copy_from_slice(&d[..n]);
            if matches!(what, 1 | 50 | 51) { req[24..28].copy_from_slice(&(if what == 1 { n as u32 } else { 2 }).to_le_bytes()); }
        }
    }
    Ok(0)
}

// ---- The kernel events ----

const NETWORK: u32 = 1;
const IEEE80211: u32 = 6;

/// A kern_event_msg: length, Apple, class, subclass, a number, code, data.
fn message(class: u32, subclass: u32, code: u32, data: &[u8]) -> Vec<u8> {
    static NUMBER: AtomicU32 = AtomicU32::new(1);
    [words(&[24 + data.len() as u32, 1, class, subclass, NUMBER.fetch_add(1, Relaxed), code]), data.to_vec()].concat()
}
fn air_event(code: u32, data: &[u8]) -> Vec<u8> { message(IEEE80211, 1, code, &[&b"en0\0\0\0\0\0\0\0\0\0\0\0\0\0"[..], data].concat()) }
/// en0 as class NETWORK has it: family (Ethernet), unit, "en".
fn card() -> Vec<u8> { [words(&[2, 0]), b"en\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec()].concat() }
fn address_event(code: u32, l: &Link) -> Vec<u8> {
    let host = |b: [u8; 4]| u32::from_be_bytes(b);
    let (addr, mask) = (host(l.addr), host(l.mask()));
    message(NETWORK, 1, code, &[card(), l.addr.to_vec(), words(&[addr & mask, mask, addr & mask, mask]), (addr | !mask).to_be_bytes().to_vec(), vec![0; 4]].concat())
}

/// What a listener hears first: how the link is, which wifid shows as bars.
pub fn greeting(want: &[u32; 3]) -> Option<Vec<u8>> {
    let a = Air::now();
    (want[1] == IEEE80211 && a.joined()).then(|| air_event(4, &a.link_data()))
}

/// The kernel events of a change.
pub fn events(was: &Air, now: &Air) -> Vec<Vec<u8>> {
    let mut out = vec![];
    if was.on() != now.on() { out.push(air_event(1, &[])); } // POWER_CHANGED
    let (joined, asked) = (now.joined(), was.radio.joins != now.radio.joins);
    let other = was.joined() != joined || joined && was.name() != now.name();
    if other { for code in [2, 3] { out.push(air_event(code, &[])); } } // SSID_CHANGED, BSSID_CHANGED
    if other && joined || asked {
        let mut done = vec![0u8; 0x21c]; // ASSOC_DONE: the result, and that there is one
        done[0x214..].copy_from_slice(&words(&[if joined { 1 } else { 2 }, 1]));
        out.push(air_event(9, &done));
    }
    if other || asked {
        out.push(air_event(4, &now.link_data())); // LINK_CHANGED
        out.push(message(NETWORK, 2, if joined { 13 } else { 12 }, &card())); // KEV_DL_LINK_ON, KEV_DL_LINK_OFF
    }
    let moved = (was.link.addr, was.link.prefix) != (now.link.addr, now.link.prefix);
    if moved && was.link.up() { out.push(address_event(3, &was.link)); } // KEV_INET_ADDR_DELETED
    if (moved || asked) && now.link.up() { out.push(address_event(1, &now.link)); } // KEV_INET_NEW_ADDR
    if was.radio.scans != now.radio.scans { out.push(air_event(10, &[])); } // SCAN_DONE
    out
}
/// Whether somebody who asked for vendor, class and subclass (0: any) hears of a message.
pub fn wanted(want: &[u32; 3], m: &[u8]) -> bool { (0..3).all(|i| want[i] == 0 || want[i].to_le_bytes() == m[4 + i * 4..8 + i * 4]) }

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> Air { Air { link: Link::parse("3 0 192.168.1.7/24 192.168.1.1 -61 2437 144 Rumah").unwrap(), ..Default::default() } }
    fn bytes(a: &Air, what: u32, len: usize) -> Vec<u8> { match get(a, what, &vec![0; len]) { Ok(Answer::Data(d)) => d, _ => panic!("{what}") } }

    #[test]
    fn the_phones_network_is_the_access_point() {
        let a = home();
        assert_eq!(bytes(&a, 1, 32), b"Rumah");
        assert_eq!(bytes(&a, 4, 16), words(&[1, 1, 6, 0x8a]));
        let r = bytes(&a, 103, 2280);
        assert_eq!((r.len(), i16::from_le_bytes([r[0x16], r[0x17]]), r[0x60], &r[0x61..0x66]), (2280, -61, 5, &b"Rumah"[..]));
        let n = u16::from_le_bytes([r[0x8a], r[0x8b]]) as usize;
        assert_eq!((&r[0x8c..0x93], r[0x8c + n - 22]), (&b"\0\x05Rumah"[..], 48)); // the name first, WPA2 last
        // Mobile data, of which Android gives no signal; and no network at all.
        let m = Air { link: Link::parse("5 1 10.0.0.2/32 10.0.0.2 0 0 0 Telkomsel").unwrap(), ..a };
        assert_eq!(bytes(&m, 16, 52)[12..16], (-50i32).to_le_bytes());
        assert!(matches!(get(&Air::default(), 103, &[0; 2280]), Err(ENXIO)));
        assert_eq!(bytes(&Air::default(), 19, 24), words(&[1, 1, 1, 0, 0, 0]));
    }

    #[test]
    fn changes_become_events() {
        let codes = |was: &Air, now: &Air| events(was, now).iter().map(|m| {
            assert_eq!(m.len(), u32::from_le_bytes(m[..4].try_into().unwrap()) as usize);
            (m[8], m[12], m[20])
        }).collect::<Vec<_>>();
        let (off, a) = (Air::default(), home());
        assert_eq!(codes(&off, &a), [(6, 1, 2), (6, 1, 3), (6, 1, 9), (6, 1, 4), (1, 2, 13), (1, 1, 1)]);
        assert_eq!(codes(&a, &off), [(6, 1, 2), (6, 1, 3), (6, 1, 4), (1, 2, 12), (1, 1, 3)]);
        assert_eq!(codes(&a, &Air { link: Link { rssi: -80, ..a.link }, ..a }), []);
        assert_eq!(codes(&a, &Air { radio: Radio { scans: 1, ..a.radio }, ..a }), [(6, 1, 10)]);
        assert_eq!(codes(&a, &Air { radio: Radio { off: 1, ..a.radio }, link: Link::default() }).first(), Some(&(6, 1, 1)));
        let m = &events(&off, &a)[5];
        assert_eq!((m[48..52].to_vec(), m[68..72].to_vec()), (vec![192, 168, 1, 7], vec![192, 168, 1, 255]));
        assert!(wanted(&[1, 1, 0], m) && !wanted(&[1, 6, 1], m) && wanted(&[0, 0, 0], m));
    }
}
