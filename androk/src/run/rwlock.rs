//! psynch read-write locks (psynch_rw_rdlock, wrlock, unlock). libpthread keeps the lock's
//! L/S/U sequence words and comes here only when a locker has to wait or when the last holder
//! leaves a lock that has waiters. As XNU's kern_synch.c: lockers queue by sequence number; an
//! unlock that finds all of them queued grants the lowest writer, or every reader below the
//! lowest writer; an unlock that came before its lockers is kept (a prepost) for the locker
//! that completes the count. Ported from iDroid's kernel/bsd.cpp (GPL-3.0).
//! A lock is known by its address in this process.

use std::sync::atomic::{AtomicU32, Ordering::*};
use std::sync::Mutex;

const INC: u32 = 0x100; const COUNT: u32 = !0xff;
const L_K: u32 = 0x01; const L_E: u32 = 0x02; const L_W: u32 = 0x04; const L_M: u32 = 0x40; const L_I: u32 = 0x80;
const S_S: u32 = 0x01; const S_SAVE: u32 = 0x04;

fn lower(x: u32, y: u32) -> bool { let (x, y) = (x & COUNT, y & COUNT); if x < y { y - x < COUNT / 2 } else { x - y > COUNT / 2 } }
fn higher(x: u32, y: u32) -> bool { let (x, y) = (x & COUNT, y & COUNT); if x > y { x - y < COUNT / 2 } else { y - x > COUNT / 2 } }
fn same(x: u32, y: u32) -> bool { x & COUNT == y & COUNT }
fn diff(upto: u32, lowest: u32) -> u32 {
    let (mut u, mut l) = (upto & COUNT, lowest & COUNT);
    if u == l { return 0; }
    if lower(u, l) { std::mem::swap(&mut u, &mut l); }
    (if u > l { u - l } else { (COUNT - l).wrapping_add(u).wrapping_add(INC) }) >> 8
}

struct Waiter { seq: u32, bits: AtomicU32, granted: AtomicU32 }
struct W(*const Waiter);
unsafe impl Send for W {}

struct Queue {
    addr: u64, q: [Vec<W>; 2], init_cleared: bool, overlap: bool,
    next_seq: u32, last_seq: u32, last_unlock: u32, pre_count: u32, pre_lseq: u32, pre_sseq: u32, used: u64,
}
impl Queue {
    fn new(addr: u64) -> Queue { Queue { addr, q: [Vec::new(), Vec::new()], init_cleared: false, overlap: false, next_seq: S_S, last_seq: S_S, last_unlock: L_I, pre_count: 0, pre_lseq: 0, pre_sseq: S_S, used: 0 } }
    fn in_use(&self) -> bool { !self.q[0].is_empty() || !self.q[1].is_empty() || self.pre_count != 0 }
    fn clear(&mut self) { let (a, u) = (self.addr, self.used); *self = Queue::new(a); self.used = u; }
    fn seq(&self, k: usize) -> u32 { unsafe { (*self.q[k][0].0).seq } }
    fn count_to(&self, k: usize, upto: u32) -> u32 {
        let mut n = 0;
        for w in &self.q[k] { let s = unsafe { (*w.0).seq }; if higher(s, upto) { break; } n += 1; if same(s, upto) { break; } }
        n
    }
    fn wake_first(&mut self, k: usize, bits: u32) {
        let w = self.q[k].remove(0).0;
        unsafe { (*w).bits.store(bits, Relaxed); (*w).granted.store(1, Release); libc::syscall(libc::SYS_futex, &(*w).granted as *const _, libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG, 1); }
    }
    fn check_init(&mut self, lgen: u32) -> bool {
        if lgen & L_I == 0 { return false; }
        if !self.init_cleared { self.clear(); self.init_cleared = true; }
        true
    }
    /// An unlock's grants (XNU's kwq_handle_unlock); `me` is a locker completing a prepost:
    /// its kind and sequence. The update bits, and whether that locker is among those granted.
    fn grant(&mut self, rw_wc: u32, me: Option<(usize, u32)>) -> (u32, bool) {
        self.last_seq = rw_wc; self.last_unlock = rw_wc & COUNT; self.overlap = false;
        let mut present = [false; 2]; let mut low = [0u32; 2];
        for k in 0..2 {
            let mine = me.filter(|m| m.0 == k).map(|m| m.1);
            present[k] = !self.q[k].is_empty() || mine.is_some();
            if !present[k] { continue; }
            low[k] = if self.q[k].is_empty() { mine.unwrap() } else { self.seq(k) };
            if let Some(s) = mine { if !self.q[k].is_empty() && lower(s, low[k]) { low[k] = s; } }
        }
        if !present[0] && !present[1] { return (0, false); }
        let mut bits = 0; let mut granted = false;
        if present[0] && !(present[1] && lower(low[1], low[0])) {
            // Readers: all of them, or those below the lowest writer.
            let reader = me.filter(|m| m.0 == 0);
            let (mut n, mine) = if present[1] {
                bits |= L_W | L_K;
                (self.count_to(0, low[1]), reader.is_some_and(|m| lower(m.1, low[1])))
            } else { self.overlap = true; (self.q[0].len() as u32, reader.is_some()) };
            if mine { n += 1; }
            bits += n << 8;
            self.next_seq = (rw_wc & COUNT).wrapping_add(bits);
            granted = mine;
            while !self.q[0].is_empty() && (!present[1] || lower(self.seq(0), low[1])) { self.wake_first(0, bits); }
        } else {
            // One writer.
            bits = INC | L_K | L_E;
            let writer = me.filter(|m| m.0 == 1);
            if present[0] { bits |= L_W; }
            if writer.is_some_and(|m| low[1] == m.1 & COUNT) {
                if !self.q[1].is_empty() { bits |= L_W; }
                granted = true;
            } else {
                if self.q[1].len() > 1 || writer.is_some() { bits |= L_W; }
                self.wake_first(1, bits);
            }
            self.next_seq = (rw_wc & COUNT).wrapping_add(bits);
        }
        (bits, granted)
    }
}

static QUEUES: Mutex<Vec<Queue>> = Mutex::new(Vec::new());

fn now() -> u64 { let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 }; unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) }; t.tv_sec as u64 }

/// The lock's queue (made if it has none); XNU frees one nobody used for 10 s.
fn queue(v: &mut Vec<Queue>, addr: u64) -> &mut Queue {
    let t = now();
    if let Some(i) = v.iter().position(|q| q.addr == addr) {
        let q = &mut v[i];
        if !q.in_use() && t.saturating_sub(q.used) >= 10 { q.clear(); q.init_cleared = false; }
        q.used = t;
        return q;
    }
    v.retain(|q| q.in_use() || t.saturating_sub(q.used) < 10);
    let mut q = Queue::new(addr); q.used = t;
    v.push(q);
    v.last_mut().unwrap()
}

/// psynch_rw_rdlock (kind 0) and wrlock (1): (rwlock, lgenval, ugenval, rw_wc, flags).
pub fn lock(kind: usize, a: &[u64]) -> u64 {
    let (lgen, rw_wc) = (a[1] as u32, a[3] as u32);
    let seq = lgen & COUNT;
    let me = Waiter { seq, bits: AtomicU32::new(0), granted: AtomicU32::new(0) };
    {
        let mut v = QUEUES.lock().unwrap();
        let q = queue(&mut v, a[0]);
        q.check_init(lgen);
        // A reader after readers were granted with no writer behind them: through at once.
        if kind == 0 && q.overlap && rw_wc & S_SAVE == 0 && lgen & L_W == 0
            && (lower(rw_wc, q.next_seq) || same(rw_wc, q.next_seq) || higher(q.last_seq, rw_wc) || same(q.last_seq, rw_wc)) {
            q.next_seq = q.next_seq.wrapping_add(INC);
            return (INC | (q.next_seq & 0xff) | L_M) as u64;
        }
        // An unlock came before its lockers: the one that completes their count grants.
        if q.pre_count != 0 && (lower(seq, q.pre_lseq) || same(seq, q.pre_lseq)) {
            q.pre_count -= 1;
            if q.pre_count == 0 {
                let sseq = q.pre_sseq;
                (q.pre_lseq, q.pre_sseq, q.init_cleared) = (0, S_S, false);
                let (bits, mine) = q.grant(sseq, Some((kind, seq)));
                if mine { return bits as u64; }
            }
        }
        let at = q.q[kind].iter().position(|w| higher(unsafe { (*w.0).seq }, seq)).unwrap_or(q.q[kind].len());
        q.q[kind].insert(at, W(&me));
    }
    while me.granted.load(Acquire) == 0 { unsafe { libc::syscall(libc::SYS_futex, &me.granted as *const _, libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG, 0, 0usize); } }
    me.bits.load(Relaxed) as u64
}

/// psynch_rw_unlock: (rwlock, lgenval, ugenval, rw_wc, flags).
pub fn unlock(a: &[u64]) -> u64 {
    let (lgen, ugen, rw_wc) = (a[1] as u32, a[2] as u32, a[3] as u32);
    let seq = lgen & COUNT;
    let mut v = QUEUES.lock().unwrap();
    let q = queue(&mut v, a[0]);
    let init = q.check_init(lgen);
    let mut bits = 0;
    // Older than the last unlock handled: a spurious one.
    if q.last_unlock == L_I || !lower(ugen, q.last_unlock) {
        let want = diff(lgen, ugen);
        let mut have = q.count_to(0, seq);
        if have < want { have += q.count_to(1, seq); }
        if have == 0 || have < want {
            // Lockers still on their way in: kept for them.
            if q.pre_sseq & S_S != 0 || higher(rw_wc, q.pre_sseq) || same(rw_wc, q.pre_sseq) {
                (q.pre_count, q.pre_lseq, q.pre_sseq) = (want - have, seq, rw_wc);
                bits = lgen;
            }
        } else {
            if init { q.init_cleared = false; }
            (q.pre_count, q.pre_lseq, q.pre_sseq) = (0, 0, S_S);
            bits = q.grant(rw_wc, None).0;
        }
    }
    bits as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn writer_waits_for_unlock() {
        // A writer at sequence 0x100 waits; the holder's unlock (L = 0x200, U = 0x100) grants it.
        let t = std::thread::spawn(|| lock(1, &[0x1000, (0x100 | L_K | L_E) as u64, 0, 0x100, 0]));
        std::thread::sleep(std::time::Duration::from_millis(50));
        let b = unlock(&[0x1000, (0x200 | L_K | L_E | L_W) as u64, 0x100, 0x100, 0]);
        assert_eq!(t.join().unwrap() as u32 & (L_K | L_E), L_K | L_E);
        assert_ne!(b, 0);
    }
}
