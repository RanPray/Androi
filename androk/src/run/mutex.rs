//! psynch mutexes (psynch_mutexwait, mutexdrop). libpthread keeps the sequence words; the kernel only parks lockers
//! and hands the lock on. A drop that comes before its waiter is kept as a grant. A mutex takes no room here once
//! nobody waits and no grant is left: an app may use any number of them (TikTok ended at the 257th).
//! A mutex is known by its address in this process.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering::*};
use std::sync::{Mutex, MutexGuard};

#[derive(Default)]
struct Handoff { grants: u32, waiters: VecDeque<usize> } // each waiter's word on its own stack, 1 once it was handed the lock

static TABLE: [Mutex<BTreeMap<u64, Handoff>>; 64] = [const { Mutex::new(BTreeMap::new()) }; 64];
fn table(m: u64) -> MutexGuard<'static, BTreeMap<u64, Handoff>> {
    TABLE[((m >> 3).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 58) as usize].lock().unwrap()
}

/// Waits until the mutex is handed on. libpthread then takes it, or waits again if another thread was first.
pub fn wait(m: u64) {
    let word = AtomicU32::new(0);
    {
        let mut t = table(m);
        let h = t.entry(m).or_default();
        if h.grants > 0 {
            h.grants -= 1;
            if h.grants == 0 { t.remove(&m); } // with a grant left nobody waits
            return;
        }
        h.waiters.push_back(&word as *const _ as usize);
    }
    while word.load(Acquire) == 0 { unsafe { libc::syscall(libc::SYS_futex, word.as_ptr(), libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG, 0, 0, 0, 0) }; }
}

/// Hands the mutex to the first who waits, or keeps that for the next one to come.
pub fn drop(m: u64) {
    let mut t = table(m);
    let h = t.entry(m).or_default();
    let Some(w) = h.waiters.pop_front() else { h.grants += 1; return };
    if h.waiters.is_empty() { t.remove(&m); }
    std::mem::drop(t);
    let w = w as *const AtomicU32;
    unsafe {
        (*w).store(1, Release); // from here on the waiter may be gone; a wake at its old place harms nobody
        libc::syscall(libc::SYS_futex, w, libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG, 1, 0, 0, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_number_of_mutexes_and_none_kept() {
        let at = |i: u64| 0x5000_0000 + i * 64;
        for i in 0..5000 { drop(at(i)); }
        for i in 0..5000 { wait(at(i)); }
        assert!((0..5000).all(|i| !table(at(i)).contains_key(&at(i))));
    }

    #[test]
    fn each_drop_lets_one_waiter_go() {
        const M: u64 = 0x6000_0000;
        let gone = AtomicU32::new(0);
        std::thread::scope(|s| {
            for _ in 0..4 { s.spawn(|| { wait(M); gone.fetch_add(1, SeqCst); }); }
            while table(M).get(&M).map_or(0, |h| h.waiters.len()) < 4 { std::thread::yield_now(); }
            for n in 1..=4 {
                assert_eq!(gone.load(SeqCst), n - 1);
                drop(M);
                while gone.load(SeqCst) < n { std::thread::yield_now(); }
            }
        });
        assert!(!table(M).contains_key(&M));
    }
}
