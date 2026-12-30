//! metal2vulkan's test driver (see no_feedback_loop_icd.rs beside it, where build.sh puts this file) with a Mali's memory:
//! Shared memory is cached and not coherent. The CPU writes to a shadow of it, whose changed bytes reach the memory only
//! at vkFlushMappedMemoryRanges, and sees the GPU's writes only after vkInvalidateMappedMemoryRanges. A real cache lets
//! some lines through on its own; this one lets none through, so a missed flush always shows.
//! Lavapipe's one memory type is offered as two: 0 coherent and uncached, 1 cached and not coherent.

#[cfg(target_os = "linux")]
mod icd_shim;
#[cfg(target_os = "linux")]
#[path = "icd_shim/hide.rs"]
mod hide;

#[cfg(target_os = "linux")]
#[allow(unused_unsafe)] // (`real!` in the wrappers)
mod shim {
    use ash::vk::{self, Handle, MemoryPropertyFlags as F};
    use std::collections::HashMap;
    use std::ffi::{c_char, c_void, CStr};
    use std::sync::{Mutex, OnceLock};

    pub(crate) fn hidden(name: &CStr) -> bool { name == c"VK_EXT_external_memory_host" }

    type Fun = unsafe extern "system" fn();
    /// The driver's entry points that have a wrapper here, by name.
    static REAL: Mutex<Option<HashMap<Vec<u8>, usize>>> = Mutex::new(None);
    macro_rules! real {
        ($name:expr, $type:ty) => {{
            let at = *REAL.lock().unwrap().as_ref().unwrap().get($name.as_slice()).expect("asked for through the shim");
            // SAFETY: the driver's entry point of that name is of that type.
            unsafe { std::mem::transmute::<usize, $type>(at) }
        }};
    }

    /// An allocation of type 1. `cpu` is what the host sees, `clean` what of it the memory was last known to hold.
    struct Shadow { size: usize, real: usize, cpu: usize, clean: usize }
    static SHADOWS: Mutex<Option<HashMap<u64, Shadow>>> = Mutex::new(None);

    fn pages(size: usize) -> usize {
        // SAFETY: a new private mapping.
        let at = unsafe { libc::mmap(std::ptr::null_mut(), size, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE, -1, 0) };
        assert!(at != libc::MAP_FAILED);
        at as usize
    }

    /// Which pages of the shadows the CPU has written: a value written over the same value is a write too, that the GPU's bytes under
    /// it must give way to. Linux 6.7's asynchronous write protection tells (userfaultfd, PAGEMAP_SCAN), also for the kernel's writes.
    mod written {
        const PAGE: usize = 4096;
        static FDS: std::sync::OnceLock<Option<(i32, i32)>> = std::sync::OnceLock::new();
        fn fds() -> Option<(i32, i32)> {
            *FDS.get_or_init(|| unsafe {
                let u = libc::syscall(libc::SYS_userfaultfd, libc::O_CLOEXEC | 1 /* UFFD_USER_MODE_ONLY */) as i32;
                let mut api = [0xAAu64, 1 << 15 /* UFFD_FEATURE_WP_ASYNC */, 0];
                let map = libc::open(c"/proc/self/pagemap".as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC);
                let ok = u >= 0 && map >= 0 && libc::ioctl(u, 0xC018_AA3F, &mut api) == 0;
                eprintln!("incoherent_icd: the CPU's writes are {}", if ok { "tracked" } else { "told by their values alone" });
                ok.then_some((u, map))
            })
        }
        pub fn track(at: usize, size: usize) {
            let Some((u, _)) = fds() else { return };
            let mut a = [at as u64, size.next_multiple_of(PAGE) as u64, 2 /* UFFDIO_REGISTER_MODE_WP */, 0];
            // SAFETY: a mapping of the shim's own.
            if unsafe { libc::ioctl(u, 0xC020_AA00, &mut a) } != 0 { eprintln!("incoherent_icd: {size} bytes are not tracked: {}", std::io::Error::last_os_error()); }
            else { scan(at, at + size, true); }
        }
        /// The written pages that hold bytes of `from..to`; with `clear` they count as not written from here on.
        pub fn scan(from: usize, to: usize, clear: bool) -> Vec<(usize, usize)> {
            let Some((_, map)) = fds() else { return vec![] };
            let (mut at, end, mut all) = (from / PAGE * PAGE, to.next_multiple_of(PAGE), vec![]);
            while at < end {
                let mut found = [[0u64; 3]; 64];
                let mut a = [96, if clear { 3 } else { 0 }, at as u64, end as u64, 0, found.as_mut_ptr() as u64, 64, 0, 0, 2 /* PAGE_IS_WRITTEN */, 0, 2];
                // SAFETY: the kernel fills `found`, 64 at most.
                let n = unsafe { libc::ioctl(map, 0xC060_6610, &mut a) };
                if n < 0 { break; }
                all.extend(found[..n as usize].iter().map(|f| (f[0] as usize, f[1] as usize)));
                if a[4] as usize <= at { break; }
                at = a[4] as usize;
            }
            all
        }
    }

    unsafe extern "system" fn properties(p: vk::PhysicalDevice, m: *mut vk::PhysicalDeviceMemoryProperties) {
        // SAFETY: the loader's arguments, here and below.
        unsafe { real!(b"vkGetPhysicalDeviceMemoryProperties", vk::PFN_vkGetPhysicalDeviceMemoryProperties)(p, m); two(&mut *m); }
    }
    unsafe extern "system" fn properties2(p: vk::PhysicalDevice, m: *mut vk::PhysicalDeviceMemoryProperties2<'_>) {
        unsafe { real!(b"vkGetPhysicalDeviceMemoryProperties2", vk::PFN_vkGetPhysicalDeviceMemoryProperties2)(p, m); two(&mut (*m).memory_properties); }
    }
    fn two(m: &mut vk::PhysicalDeviceMemoryProperties) {
        assert_eq!(m.memory_type_count, 1);
        m.memory_type_count = 2;
        m.memory_types[1] = m.memory_types[0];
        m.memory_types[0].property_flags = F::DEVICE_LOCAL | F::HOST_VISIBLE | F::HOST_COHERENT;
        m.memory_types[1].property_flags = F::DEVICE_LOCAL | F::HOST_VISIBLE | F::HOST_CACHED;
    }

    unsafe extern "system" fn buffer_needs(d: vk::Device, b: vk::Buffer, r: *mut vk::MemoryRequirements) {
        unsafe { real!(b"vkGetBufferMemoryRequirements", vk::PFN_vkGetBufferMemoryRequirements)(d, b, r); (*r).memory_type_bits |= 2; }
    }
    unsafe extern "system" fn image_needs(d: vk::Device, i: vk::Image, r: *mut vk::MemoryRequirements) {
        unsafe { real!(b"vkGetImageMemoryRequirements", vk::PFN_vkGetImageMemoryRequirements)(d, i, r); (*r).memory_type_bits |= 2; }
    }
    unsafe extern "system" fn buffer_needs2(d: vk::Device, i: *const vk::BufferMemoryRequirementsInfo2<'_>, r: *mut vk::MemoryRequirements2<'_>) {
        unsafe { real!(b"vkGetBufferMemoryRequirements2", vk::PFN_vkGetBufferMemoryRequirements2)(d, i, r); (*r).memory_requirements.memory_type_bits |= 2; }
    }
    unsafe extern "system" fn image_needs2(d: vk::Device, i: *const vk::ImageMemoryRequirementsInfo2<'_>, r: *mut vk::MemoryRequirements2<'_>) {
        unsafe { real!(b"vkGetImageMemoryRequirements2", vk::PFN_vkGetImageMemoryRequirements2)(d, i, r); (*r).memory_requirements.memory_type_bits |= 2; }
    }
    unsafe extern "system" fn device_buffer_needs(d: vk::Device, i: *const vk::DeviceBufferMemoryRequirements<'_>, r: *mut vk::MemoryRequirements2<'_>) {
        unsafe { real!(b"vkGetDeviceBufferMemoryRequirements", vk::PFN_vkGetDeviceBufferMemoryRequirements)(d, i, r); (*r).memory_requirements.memory_type_bits |= 2; }
    }
    unsafe extern "system" fn device_image_needs(d: vk::Device, i: *const vk::DeviceImageMemoryRequirements<'_>, r: *mut vk::MemoryRequirements2<'_>) {
        unsafe { real!(b"vkGetDeviceImageMemoryRequirements", vk::PFN_vkGetDeviceImageMemoryRequirements)(d, i, r); (*r).memory_requirements.memory_type_bits |= 2; }
    }

    unsafe extern "system" fn allocate(d: vk::Device, i: *const vk::MemoryAllocateInfo<'_>, a: *const vk::AllocationCallbacks<'_>, m: *mut vk::DeviceMemory) -> vk::Result {
        unsafe {
            let shadowed = (*i).memory_type_index == 1;
            let mut info = *i;
            info.memory_type_index = 0;
            let r = real!(b"vkAllocateMemory", vk::PFN_vkAllocateMemory)(d, &info, a, m);
            if shadowed && r == vk::Result::SUCCESS {
                let s = Shadow { size: info.allocation_size as usize, real: 0, cpu: 0, clean: 0 };
                SHADOWS.lock().unwrap().get_or_insert_default().insert((*m).as_raw(), s);
            }
            r
        }
    }
    fn close(s: &mut Shadow) {
        // SAFETY: the two mappings of `map`, which nothing names any more.
        if s.cpu != 0 { unsafe { libc::munmap(s.cpu as _, s.size); libc::munmap(s.clean as _, s.size); } }
        (s.real, s.cpu, s.clean) = (0, 0, 0);
    }
    unsafe extern "system" fn free(d: vk::Device, m: vk::DeviceMemory, a: *const vk::AllocationCallbacks<'_>) {
        if let Some(mut s) = SHADOWS.lock().unwrap().get_or_insert_default().remove(&m.as_raw()) { close(&mut s); }
        unsafe { real!(b"vkFreeMemory", vk::PFN_vkFreeMemory)(d, m, a) }
    }
    unsafe extern "system" fn map(d: vk::Device, m: vk::DeviceMemory, at: u64, size: u64, f: vk::MemoryMapFlags, out: *mut *mut c_void) -> vk::Result {
        unsafe {
            let map = real!(b"vkMapMemory", vk::PFN_vkMapMemory);
            let mut all = SHADOWS.lock().unwrap();
            let Some(s) = all.get_or_insert_default().get_mut(&m.as_raw()) else { return map(d, m, at, size, f, out) };
            let r = map(d, m, 0, vk::WHOLE_SIZE, f, out);
            if r != vk::Result::SUCCESS { return r; }
            (s.real, s.cpu, s.clean) = (*out as usize, pages(s.size), pages(s.size));
            take(s, 0, s.size);
            written::track(s.cpu, s.size);
            *out = (s.cpu + at as usize) as *mut c_void;
            r
        }
    }
    unsafe extern "system" fn unmap(d: vk::Device, m: vk::DeviceMemory) {
        if let Some(s) = SHADOWS.lock().unwrap().get_or_insert_default().get_mut(&m.as_raw()) { close(s); }
        unsafe { real!(b"vkUnmapMemory", vk::PFN_vkUnmapMemory)(d, m) }
    }

    /// The host's changed bytes, to the memory; the bytes beside them there stay, as the GPU may have written them.
    unsafe fn give(s: &Shadow, from: usize, to: usize) {
        const LINE: usize = 64;
        // Only pages wholly inside are done with; another range of a page may be yet to come.
        let (a, b) = ((s.cpu + from).next_multiple_of(4096), (s.cpu + to) / 4096 * 4096);
        let mut pages = written::scan(s.cpu + from, s.cpu + to, false);
        if a < b { pages.extend(written::scan(a, b, true)); }
        let mut again = 0;
        for (a, b) in pages {
            for at in a.max(s.cpu + from) - s.cpu..b.min(s.cpu + to) - s.cpu {
                // SAFETY: inside the three mappings of `size` bytes.
                unsafe {
                    let (b, real) = (((s.cpu + at) as *const u8).read_volatile(), (s.real + at) as *mut u8);
                    if b == *((s.clean + at) as *const u8) && b != *real { *real = b; again += 1; }
                }
            }
        }
        if again != 0 {
            static TOLD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if TOLD.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 200 { eprintln!("incoherent_icd: {again} of {} bytes flushed were written with the value they had, over the GPU's", to - from); }
        }
        for at in (from..to).step_by(LINE) {
            let n = LINE.min(to - at);
            // SAFETY: inside the three mappings of `size` bytes.
            unsafe {
                let (cpu, clean) = ((s.cpu + at) as *const u8, (s.clean + at) as *mut u8);
                if libc::memcmp(cpu as _, clean as _, n) == 0 { continue; }
                for i in 0..n {
                    let b = cpu.add(i).read_volatile();
                    if b != *clean.add(i) { *((s.real + at + i) as *mut u8) = b; *clean.add(i) = b; }
                }
            }
        }
    }
    /// The memory's bytes, to the host. What the host wrote and has not flushed stays, also while this runs: PanVK's and every
    /// arm64 user program's invalidation (DC CIVAC) writes a changed line out and never drops it.
    unsafe fn take(s: &Shadow, from: usize, to: usize) {
        const PAGE: usize = 4096;
        for at in (from..to).step_by(PAGE) {
            let n = PAGE.min(to - at);
            // SAFETY: as in `give`. Equal pages stay untouched, so the shadow's unused ones take no memory.
            unsafe {
                if libc::memcmp((s.clean + at) as _, (s.real + at) as _, n) == 0 { continue; }
                let page = (s.cpu + at, s.cpu + at + n);
                let before = !written::scan(page.0, page.1, false).is_empty();
                for at in (at..at + n).step_by(64) {
                    let n = 64.min(to - at);
                    if libc::memcmp((s.clean + at) as _, (s.real + at) as _, n) == 0 { continue; }
                    for at in at..at + n {
                        let (new, was) = (((s.real + at) as *const u8).read_volatile(), (s.clean + at) as *mut u8);
                        if new == *was { continue; }
                        use std::sync::atomic::{AtomicU8, Ordering::SeqCst};
                        let _ = AtomicU8::from_ptr((s.cpu + at) as *mut u8).compare_exchange(*was, new, SeqCst, SeqCst);
                        *was = new;
                    }
                }
                if !before { written::scan(page.0, page.1, true); }
            }
        }
    }
    unsafe fn each(n: u32, ranges: *const vk::MappedMemoryRange<'_>, what: unsafe fn(&Shadow, usize, usize)) {
        let all = SHADOWS.lock().unwrap();
        // SAFETY: the caller's array.
        for r in unsafe { std::slice::from_raw_parts(ranges, n as usize) } {
            let Some(s) = all.as_ref().and_then(|a| a.get(&r.memory.as_raw())).filter(|s| s.cpu != 0) else { continue };
            let to = if r.size == vk::WHOLE_SIZE { s.size } else { (r.offset + r.size) as usize };
            unsafe { what(s, r.offset as usize, to.min(s.size)) };
        }
    }
    unsafe extern "system" fn flush(_: vk::Device, n: u32, r: *const vk::MappedMemoryRange<'_>) -> vk::Result {
        unsafe { each(n, r, give) };
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        vk::Result::SUCCESS
    }
    unsafe extern "system" fn invalidate(_: vk::Device, n: u32, r: *const vk::MappedMemoryRange<'_>) -> vk::Result {
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        unsafe { each(n, r, take) };
        vk::Result::SUCCESS
    }

    unsafe extern "system" fn device_lookup(d: vk::Device, name: *const c_char) -> vk::PFN_vkVoidFunction {
        unsafe { real!(b"vkGetDeviceProcAddr", vk::PFN_vkGetDeviceProcAddr)(d, name).map(|f| wrapped(CStr::from_ptr(name), f)) }
    }

    pub(crate) fn wrapped(name: &CStr, driver: Fun) -> Fun {
        static ONCE: OnceLock<()> = OnceLock::new();
        ONCE.get_or_init(|| eprintln!("incoherent_icd: Shared memory is cached and not coherent"));
        // The KHR names are aliases.
        let key = name.to_bytes().strip_suffix(b"KHR").unwrap_or(name.to_bytes());
        let mine: *const c_void = match key {
            b"vkGetPhysicalDeviceMemoryProperties" => properties as _,
            b"vkGetPhysicalDeviceMemoryProperties2" => properties2 as _,
            b"vkGetBufferMemoryRequirements" => buffer_needs as _,
            b"vkGetImageMemoryRequirements" => image_needs as _,
            b"vkGetBufferMemoryRequirements2" => buffer_needs2 as _,
            b"vkGetImageMemoryRequirements2" => image_needs2 as _,
            b"vkGetDeviceBufferMemoryRequirements" => device_buffer_needs as _,
            b"vkGetDeviceImageMemoryRequirements" => device_image_needs as _,
            b"vkAllocateMemory" => allocate as _,
            b"vkFreeMemory" => free as _,
            b"vkMapMemory" => map as _,
            b"vkUnmapMemory" => unmap as _,
            b"vkFlushMappedMemoryRanges" => flush as _,
            b"vkInvalidateMappedMemoryRanges" => invalidate as _,
            b"vkGetDeviceProcAddr" => device_lookup as _,
            b"vkMapMemory2" | b"vkUnmapMemory2" => panic!("{name:?} has no shadow here"),
            _ => return crate::hide::wrapped(name, driver),
        };
        REAL.lock().unwrap().get_or_insert_default().insert(key.to_vec(), driver as usize);
        // SAFETY: the wrapper is of the entry point's type.
        unsafe { std::mem::transmute::<*const c_void, Fun>(mine) }
    }
}
