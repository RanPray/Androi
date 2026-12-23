//! Tells configd of the network Android uses, as a DHCP lease would (SystemConfiguration's store): a service
//! with en0's address, router and name server. configd's IPMonitor makes it the primary one and tells every
//! program. A thread of configd's own process does it, so its messages carry configd's credentials: root may
//! write there. After iDroid's network publisher (GPL-3.0).

use crate::net::{self, Link};
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicU32, Ordering::*};
use std::time::Duration;

/// configd's server port in this process, learned from the first message that opens a session (MIG 20000).
pub static PORT: AtomicU32 = AtomicU32::new(0);
pub const OPEN: u32 = 20000;
const SET: u32 = 20011;
const REMOVE: u32 = 20012;

fn key(entity: &str) -> String { format!("State:/Network/Service/416E6472-6F69-4E65-7477-6F726B303031/{entity}") }

/// The store's two entries for a network, as property lists.
fn entries(l: &Link) -> [(String, String); 2] {
    let one = |k: &str, v: Ipv4Addr| format!("<key>{k}</key><array><string>{v}</string></array>");
    let plist = |body: String| format!("<plist version=\"1.0\"><dict>{body}</dict></plist>");
    let ip = one("Addresses", l.addr.into()) + &one("SubnetMasks", l.mask().into())
        // The router answered an ARP request: before that, Settings' Wi-Fi page keeps its wheel turning.
        + &format!("<key>InterfaceName</key><string>en0</string><key>Router</key><string>{0}</string><key>ARPResolvedIPAddress</key><string>{0}</string>\
            <key>ARPResolvedHardwareAddress</key><string>02:00:00:00:00:01</string>", Ipv4Addr::from(l.router));
    // The server is this phone's own (net::to_host).
    [(key("IPv4"), plist(ip)), (key("DNS"), plist(one("ServerAddresses", Ipv4Addr::LOCALHOST)))]
}

/// A request of configd's MIG interface: `ool` goes out of line, then the lengths of those and `more`.
fn request(port: u32, reply: u32, id: u32, ool: &[&[u8]], more: &[u32]) -> Vec<u8> {
    let words = |w: &[u32]| w.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let mut m = words(&[0x8000_1513, 0, port, reply, 0, id, ool.len() as u32]); // complex; copy send, make send once
    for o in ool {
        m.extend((if o.is_empty() { 0 } else { o.as_ptr() as u64 }).to_le_bytes());
        m.extend(words(&[0x0100_0100, o.len() as u32])); // an out-of-line copy
    }
    m.extend(words(&[0, 1])); // NDR record
    m.extend(ool.iter().flat_map(|o| (o.len() as u32).to_le_bytes()));
    m.extend(words(more));
    let n = m.len() as u32;
    m[4..8].copy_from_slice(&n.to_le_bytes());
    m
}

/// Sends a request and waits for its answer (20 s): the answer's words.
fn call(port: u32, id: u32, ool: &[&[u8]], more: &[u32]) -> Option<Vec<u32>> {
    static REPLY: AtomicU32 = AtomicU32::new(0);
    if REPLY.load(Relaxed) == 0 { REPLY.store(crate::ipc::new_port(), Relaxed); }
    let reply = REPLY.load(Relaxed);
    let mut m = request(port, reply, id, ool, more);
    let n = m.len() as u64;
    m.resize(256, 0);
    let r = crate::ipc::mach_msg([m.as_mut_ptr() as u64, 0x103, n, 256, reply as u64, 20_000, 0, 0]); // send, receive, with a time limit
    let w: Vec<u32> = m.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    if r != 0 || w[5] != id + 100 { crate::ipc::log(&format!("androk: configd's answer to {id}: {r:#x}, message {}", w[5])); return None; }
    Some(w)
}

/// A new session's port.
fn open(server: u32) -> Option<u32> {
    let w = call(server, OPEN, &[b"androi", b""], &[])?;
    // A complex answer has the port; a simple one an error.
    (w[0] >> 31 != 0 && w[7] != 0).then_some(w[7])
}

fn tell(session: u32, l: &Link) -> bool {
    entries(l).iter().all(|(k, v)| {
        // The key travels as text, the value as a property list.
        let w = if l.up() { call(session, SET, &[k.as_bytes(), v.as_bytes()], &[0]) } else { call(session, REMOVE, &[k.as_bytes()], &[]) };
        let status = w.map(|w| if l.up() { w[10] } else { w[9] });
        // 1004 kSCStatusNoKey: nothing to remove.
        let good = matches!((status, l.up()), (Some(0), _) | (Some(1004), false));
        crate::ipc::log(&format!("androk: configd told of {}: {}, status {status:?}", &k[k.len() - 4..], if l.up() { Ipv4Addr::from(l.addr).to_string() } else { "no network".into() }));
        good
    })
}

/// configd's own thread for this: every new network, once somebody has opened the store.
pub fn publish() {
    let word = crate::ipc::link_word();
    let (mut session, mut told) = (None, None);
    loop {
        let seen = word.load(Acquire);
        let l = net::now().1;
        let news = (l.up(), l.kind, l.addr, l.prefix, l.router);
        let server = PORT.load(Relaxed);
        if server != 0 && told != Some(news) {
            if session.is_none() { session = open(server); }
            match session { Some(s) if tell(s, &l) => told = Some(news), _ => session = None }
        }
        // Without the app nobody says that the network changed: look now and then.
        crate::shm::wait(word, seen, Some(Duration::from_secs(if told == Some(news) { 10 } else { 1 })));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_have_configds_layout() {
        // The sizes and offsets of configopen, configset and configremove in iOS 18's SystemConfiguration.
        let at = |m: &[u8], o: usize| u32::from_le_bytes(m[o..o + 4].try_into().unwrap());
        let m = request(7, 9, OPEN, &[b"androi", b""], &[]);
        assert_eq!((m.len(), at(&m, 4), at(&m, 20), at(&m, 24), at(&m, 40), at(&m, 44), at(&m, 68), at(&m, 72)), (76, 76, OPEN, 2, 6, 0, 6, 0));
        let m = request(7, 9, SET, &[b"key", b"value"], &[0]);
        assert_eq!((m.len(), at(&m, 40), at(&m, 56), at(&m, 68), at(&m, 72), at(&m, 76)), (80, 3, 5, 3, 5, 0));
        let m = request(7, 9, REMOVE, &[b"key"], &[]);
        assert_eq!((m.len(), at(&m, 24), at(&m, 40), at(&m, 52)), (56, 1, 3, 3));
    }

    #[test]
    fn a_network_is_a_service() {
        let [ip, dns] = entries(&Link::parse("5 1 10.20.30.40/29 10.20.30.41 0 0 0 Telkomsel").unwrap());
        assert!(ip.0.starts_with("State:/Network/Service/") && ip.0.ends_with("/IPv4"));
        assert!(ip.1.contains("<key>SubnetMasks</key><array><string>255.255.255.248</string></array>") && ip.1.contains("<key>Router</key><string>10.20.30.41</string>"));
        assert!(dns.1.contains("127.0.0.1"));
    }
}
