//! The dyld shared cache of the OS cryptex, mapped at its own addresses in every process, as XNU's
//! shared region. The thread-pointer reads in its code are rewritten once, in the files themselves
//! (a marker records it), so each process maps clean file pages that the host shares between them.
//! After iDroid's kernel/loader.cpp (GPL-3.0): mappings, the dynamic region.

use super::{log, vm};
use crate::rewrite::Room;
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Where the cache starts (0 when this root has none), for shared_region_check_np.
pub static BASE: AtomicU64 = AtomicU64::new(0);
pub const DIR: &str = "System/Cryptexes/OS/System/Library/Caches/com.apple.dyld";
const MAIN: &str = "dyld_shared_cache_arm64e";
/// iOS 27's for the A20, whose instructions no phone has: x1_part writes others.
const MAIN_X1: &str = "dyld_shared_cache_arm64e_x1";
const MAIN_ARM64: &str = "dyld_shared_cache_arm64";
fn main(dir: &Path) -> &'static str {
    [MAIN_X1, MAIN, MAIN_ARM64].into_iter().find(|p| dir.join(p).is_file()).unwrap_or(MAIN)
}
/// What x1_part had no room for in its place: [count, then address and length of each], then their pages.
const ROOMS: &str = ".androk-rooms";

struct Mapping { addr: u64, size: u64, off: u64, prot: u32 }

fn le32(b: &[u8], o: usize) -> u32 { u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) }
fn le64(b: &[u8], o: usize) -> u64 { u64::from_le_bytes(b[o..o + 8].try_into().unwrap()) }

fn mappings(f: &std::fs::File) -> Option<(Vec<u8>, Vec<Mapping>)> {
    let mut h = vec![0u8; 0x400];
    f.read_exact_at(&mut h, 0).ok()?;
    if &h[..7] != b"dyld_v1" { return None; }
    let (mo, mc) = (le32(&h, 0x10) as u64, le32(&h, 0x14) as u64);
    let mut m = vec![0u8; (mc * 32) as usize];
    f.read_exact_at(&mut m, mo).ok()?;
    Some((h, m.chunks(32).map(|c| Mapping { addr: le64(c, 0), size: le64(c, 8), off: le64(c, 16), prot: le32(c, 28) }).collect()))
}

/// The cache's files: the main one first, then its subcaches.
fn files(dir: &Path) -> Vec<std::path::PathBuf> {
    let main = main(dir);
    let mut v: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| (n == main || n.strip_prefix(main).is_some_and(|end| end.starts_with('.')))
            && ![".atlas", ".symbols", ".map", ".json"].iter().any(|s| n.ends_with(s))))
        .collect();
    v.sort_by_key(|p| p.file_name().map(|n| n != main));
    v
}

/// Prepares every cache file in place, once, as XNU and dyld would at each boot (iDroid's
/// tools/fwprep/cache.go, GPL-3.0): slide info v5 applied with slide 0, so each chained rebase
/// becomes the plain pointer (PAC keys are off: a signed pointer is the plain one); the
/// thread-pointer reads in executable mappings rewritten. Rebases are not idempotent: a marker
/// records that it was done.
/// Code changes by address, for iOS 18.7.2 (22H124): (address, the word there, the word put in).
/// Applied at every boot, by its first process (each one is checked against its word, so done ones stay).
const CODE: [(u64, u32, u32); 32] = [
    // QuartzCore: the function that waits for an IOAcceleratorES service tries 300 times, 0.1 s
    // apart, and backboardd calls it again and again: with no GPU (the CPU renderer) the boot
    // bar never ends. Its "tried enough" test (cset w8, hi) becomes mov w8, #1: one look.
    // After iDroid's cache.go, which returns from CAMetalContextCreate at once (iOS 27).
    (0x1_8489_b0f8, 0x1a9f_97e8, 0x5280_0028),
    // QuartzCore, AppleDisplay::detachable_layer_impl: every picture (a camera's, a video's) is drawn
    // into the compositor's own frame with the rest; none gets a layer of the display controller, which
    // only shows one (iokit.rs, SwapEnd). Its test for "this display detaches nothing" (tbz) is gone.
    (0x1_8489_0da0, 0x3600_0060, 0xd503_201f),
    // DataMigration's _DMPerformMigration: SpringBoard asks the user session's datamigrator and
    // waits for an answer that never comes (the system one says "Migration not necessary" to
    // everyone else). This build is migrated (ios.rs first_boot_done): it returns YES at once.
    // pacibsp; sub sp, sp, #96 -> mov w0, #1; ret
    (0x1_db7f_7994, 0xd503_237f, 0x5280_0020),
    (0x1_db7f_7998, 0xd101_83ff, 0xd65f_03c0),
    // SetupAssistant's BYSetupAssistantNeedsToRun: no, and BYSetupAssistantHasCompletedInitialRun:
    // yes. SpringBoard opened Setup's update pages (Wi-Fi, with no way past it) though
    // com.apple.purplebuddy says it is done, ForceNoBuddy included.
    (0x1_a865_4bc8, 0xd503_237f, 0x5280_0000),
    (0x1_a865_4bcc, 0xd102_03ff, 0xd65f_03c0),
    (0x1_a865_50d0, 0xd503_237f, 0x5280_0020),
    (0x1_a865_50d4, 0xd100_c3ff, 0xd65f_03c0),
    // SpringBoard's own choice of setup mode has two more reasons (a device to activate, one to
    // migrate): its cbz over the "no reason" exit becomes a branch to that exit. And
    // SBLockdownManager's lockdownState (ldr w0, [x0, #8]) is 2, activated: there is no
    // activation for an emulated device, whose fuses already say so (iokit.rs, chosen). With any
    // other state SpringBoard also hides the status bar's time.
    (0x1_d896_a43c, 0x3400_00e0, 0x1400_0004),
    (0x1_d881_4bc8, 0xb940_0800, 0x5280_0040),
    // SBTelephonyManager: when the cellular daemon does not answer (there is none here), SpringBoard asks
    // for everything again after a second, for ever. Its performSelector:withObject:afterDelay:inModes: goes.
    (0x1_d875_33bc, 0x9432_29e9, 0xd503_201f),
    // UIKit: a screen as wide as no iPhone's (display.rs, Interface size) gets no status bar but a red
    // band with a bug number, _UIStatusBarVisualProvider_Fallback. It gets the one of an iPhone 13
    // (Split1170_Wide), whose notch leaves the most room beside it: adrp, add of the class.
    (0x1_8670_6664, 0xd034_0608, 0xd034_06c8),
    (0x1_8670_6668, 0x9120_a100, 0x9139_c100),
    // The same in SystemStatusUI, whose copy SpringBoard uses: the reference it loads.
    (0x1_d7d1_a2f4, 0xf941_1d00, 0xf941_4d00),
    // libsystem_kernel's mach_absolute_time: the commpage says "no user clock" (a phone's counter
    // is not 24 MHz), so each call would trap. It reads the counter and scales it as
    // commpage::absolute_time does (x3 is the commpage's 0x088; the factors are at SCALE):
    // isb; mrs x0, cntvct_el0; add x3, x3, #0xef8; ldp x1, x2, [x3]; umulh x2, x0, x2;
    // madd x0, x0, x1, x2; ret
    (0x1_d3a3_5e5c, 0x3940_2062, 0xd503_3fdf),
    (0x1_d3a3_5e60, 0xf100_005f, 0xd53b_e040),
    (0x1_d3a3_5e64, 0x5400_0360, 0x913b_e063),
    (0x1_d3a3_5e68, 0xf100_085f, 0xa940_0861),
    (0x1_d3a3_5e6c, 0x5400_0160, 0x9bc2_7c02),
    (0x1_d3a3_5e70, 0xf100_0c5f, 0x9b01_0800),
    (0x1_d3a3_5e74, 0x5400_0200, 0xd65f_03c0),
    // A photo as wallpaper is saved as HEIC, and nothing here encodes HEVC: "Unable to Save Wallpaper".
    // PhotosFormats' +[PFParallaxAssetResource saveImage:toURL:error:] and PosterBoardServices'
    // +[PRSCodableImage dataRepresentationForImage:error:] take UTTypePNG in the place of UTTypeHEIC
    // (adrp, add x8), and PhotosFormats' PFFigEncodeCVPixelBufferToURL and ...ToData the codec 'jpeg'
    // in the place of 'hvc1' (another number of the same table). After iDroid's cache.go.
    (0x1_a4a1_28f4, 0xd021_2ac8, 0x9021_75e8),
    (0x1_a4a1_28f8, 0xf944_0508, 0x9126_e108),
    (0x1_a810_f89c, 0xb01f_72e8, 0xf01f_bde8),
    (0x1_a810_f8a0, 0xf944_0508, 0x9126_e108),
    (0x1_a4a1_9d88, 0x9122_2108, 0x9120_a108),
    (0x1_a4a1_9f24, 0x9122_2108, 0x9120_a108),
    // ChronoServices' ImageFormat: the widgets' icons are kept as HEIC too, so chronod drew them all
    // again at every start. The name of the default format's type (its file, and what is written in
    // it) stays public.png, which is in the registers already. After iDroid's cache.go.
    (0x1_90da_b5f8, 0x5400_0261, 0x1400_0013),
    (0x1_90e1_057c, 0xb500_0268, 0x1400_0013),
    // RenderBox (SwiftUI's drawing), ColorMode::pixel_format: a picture with more colours than sRGB takes the formats of the
    // older iPhones (mostly half floats, which a GPU blends itself), not the XR ones (550 to 555, "is the GPU older": b.lo, now
    // always). Those must be blended in the shader, and PanVK drew the Dynamic Island's flashlight pink or red with them.
    (0x2_13e4_f930, 0x5400_0103, 0x1400_0008),
    // WebCore, screenContentsFormat: a web page's layers have 8 bits a colour (0), as the app's screen, not w30r or b3a8 (1), nor half
    // floats (2): Core Animation's CPU renderer left those white (#18). mov w0, #0; ret. After iDroid's cache.go, contentsFormatForLayer.
    (0x1_9586_9820, 0xd503_237f, 0x5280_0000),
    (0x1_9586_9824, 0xd101_83ff, 0xd65f_03c0),
];

/// The words of the cache at [addr, addr + size), from its files.
fn words_at(dir: &Path, addr: u64, size: u64) -> Option<Vec<u32>> {
    files(dir).iter().find_map(|p| {
        let f = std::fs::File::open(p).ok()?;
        let m = mappings(&f)?.1.into_iter().find(|m| addr >= m.addr && addr + size <= m.addr + m.size)?;
        let mut b = vec![0u8; size as usize];
        f.read_exact_at(&mut b, m.off + addr - m.addr).ok()?;
        Some(b.chunks_exact(4).map(|c| le32(c, 0)).collect())
    })
}

/// libsystem_kernel's code as the cache's file has it, for a process in which a tweak has changed it.
#[allow(static_mut_refs)]
pub fn kernel_text() -> Option<&'static [u32]> {
    static WORDS: std::sync::OnceLock<Option<Vec<u32>>> = std::sync::OnceLock::new();
    WORDS.get_or_init(|| words_at(&unsafe { super::proc::SPAWN.as_ref() }?.root.join(DIR), super::fast::kernel().text.0, super::fast::kernel().text.1)).as_deref()
}

/// The same for iOS 27.3 (24C69), in the translated cache.
const CODE_27: [(u64, u32, u32); 40] = [
    // QuartzCore, CADeviceSupportsDeepFramebuffer: whether the display has more colours than sRGB (bl MGGetBoolAnswer) is taken as no.
    (0x1_843a_89a0, 0x94f6_bfac, 0x5280_0000),
    // And IOMFBDisplay::framebuffer_pixel_format, for a display with extended colours: 'BGRA' as for one without (a branch to that
    // case), 8 bits a colour, not 'b3a8', 10 with the alpha in a plane of its own, which the app's screen cannot show.
    (0x1_842e_d378, 0xf940_0290, 0x1400_0012),
    // mach_absolute_time: as in CODE.
    (0x1_8048_ad78, 0x3940_2062, 0xd503_3fdf),
    (0x1_8048_ad7c, 0xf100_005f, 0xd53b_e040),
    (0x1_8048_ad80, 0x5400_0360, 0x913b_e063),
    (0x1_8048_ad84, 0xf100_085f, 0xa940_0861),
    (0x1_8048_ad88, 0x5400_0160, 0x9bc2_7c02),
    (0x1_8048_ad8c, 0xf100_0c5f, 0x9b01_0800),
    (0x1_8048_ad90, 0x5400_0200, 0xd65f_03c0),
    // The two ways to the kernel behind it, which something still takes 30,000 times a second: on to the start of the above.
    (0x1_8048_adec, 0x1280_0050, 0x17ff_ffdf),
    (0x1_8048_adf8, 0x1280_0070, 0x17ff_ffdc),
    // libsystem_kernel's own two are too far for a branch: to the same words, in zeroes that the call thunks (fast.rs) leave free.
    (0x2_3e2c_deb4, 0x1280_0050, 0x17ff_fbaf),
    (0x2_3e2c_dec0, 0x1280_0070, 0x17ff_fbac),
    (0x2_3e2c_cd70, 0, 0xf2e0_0003),
    (0x2_3e2c_cd74, 0, 0xf2c0_01e3),
    (0x2_3e2c_cd78, 0, 0xf2bf_ffe3),
    (0x2_3e2c_cd7c, 0, 0xf298_1103),
    (0x2_3e2c_cd80, 0, 0xd503_3fdf),
    (0x2_3e2c_cd84, 0, 0xd53b_e040),
    (0x2_3e2c_cd88, 0, 0x913b_e063),
    (0x2_3e2c_cd8c, 0, 0xa940_0861),
    (0x2_3e2c_cd90, 0, 0x9bc2_7c02),
    (0x2_3e2c_cd94, 0, 0x9b01_0800),
    (0x2_3e2c_cd98, 0, 0xd65f_03c0),
    // QuartzCore, AppleDisplay::detachable_layer_impl: as in CODE.
    (0x1_843d_b920, 0x3600_0060, 0xd503_201f),
    // CMCapture, PrewarmThreadSafeSBPs: cameracaptured made the shaders of Apple's image processors at each start, a minute's work for
    // the GPU that nothing here uses. It returns at once. After iDroid's cache.go.
    (0x1_b074_ed18, 0xd503_237f, 0xd65f_03c0),
    // CMCapture, _csp_configureMultiStreamCameraNode: the camera's stream was asked for masks of people, skin and sky, which only
    // Apple's image processor makes; Androi's stream has none and the camera stayed black. setWithArray: gets nil: no masks.
    (0x1_b046_6428, 0xaa14_03e2, 0xaa1f_03e2),
    // SpringBoard, -[SBRecordingIndicatorSettings usesSecureIndicatorLayer]: NO, so the camera's and the microphone's dot is a plain layer.
    // A phone of this kind has its exclaves draw it; without them QuartzCore ended SpringBoard ("Invalid indicator name Camera").
    (0x2_2872_aaac, 0xb024_fd08, 0x5280_0000),
    (0x2_2872_aab0, 0xb98d_1108, 0xd65f_03c0),
    // QuartzCore, query_displays: chronod gave up after 5 s without an answer of the window server, which is slower at a first start.
    // The same tries go on for 40 s (add x21, x19, x0, lsl #3). After iDroid's cache.go, as are the others below.
    (0x1_8437_5944, 0x8b13_0015, 0x8b00_0e75),
    // A photo as wallpaper: PNG and JPEG in the place of HEIC, as in CODE.
    (0x1_b3f1_729c, 0xd016_1028, 0xb016_5ca8),
    (0x1_b3f1_72a0, 0xf947_dd08, 0x911a_8108),
    (0x1_c64f_1c24, 0x900c_e168, 0xf00d_2dc8),
    (0x1_c64f_1c28, 0xf947_dd08, 0x911a_8108),
    (0x1_b3ee_3c74, 0x9109_8108, 0x9108_0108),
    (0x1_b3ee_3e54, 0x9109_8108, 0x9108_0108),
    // ChronoServices' ImageFormat: PNG for the widgets' icons, as in CODE.
    (0x1_8bee_b838, 0x5400_0261, 0x1400_0013),
    (0x1_8bfc_71cc, 0xb500_0248, 0x1400_0012),
    // FrontBoardServices, _FBSSnapshot: no picture of a window in extended colours, a surface of two planes that stays transparent.
    (0x1_a84d_3790, 0x1a9f_17e2, 0x5280_0002),
    // CameraUI, -[CAMCaptureCapabilities superWideToWideZoomFactorForDevicePosition:]: 1.0 for the back, not 2.0. Its lenses are streams of
    // their own here, and Camera started at 2x. The branch to the answer goes. After iDroid's CameraZoom.m, wideFactor.
    (0x1_bf20_c3b8, 0x143a_fc42, 0xd503_201f),
];

/// System calls without a trap (fast.rs).
fn call_patches(dir: &Path) -> Result<(), String> {
    // The thunks are whole before any site branches to them.
    let plan = words_at(dir, super::fast::kernel().text.0, super::fast::kernel().text.1).and_then(|t| super::fast::cache_plan(&t));
    let Some(plan) = plan else { log("androk: libsystem_kernel is not the one known here: its calls trap"); return Ok(()) };
    let (sites, thunks): (Vec<_>, Vec<_>) = plan.into_iter().partition(|p| p.1 != 0);
    if apply(dir, &thunks, false)?.1 != 0 { log("androk: no room for the call thunks: calls trap"); return Ok(()); }
    let (n, _) = apply(dir, &sites, false)?;
    if n != 0 { log(&format!("androk: {n} system calls go without a trap")); }
    Ok(())
}

/// iOS 27 has Apple's plug-in for the cameras in its cache, and dyld takes that one although Androi's (androcam/) is on the disk
/// at the same path. Its name goes from the cache's index of paths, a trie, so that dyld finds the file.
fn drop_camera(dir: &Path) -> Result<(), String> {
    let header = std::fs::File::open(dir.join(main(dir))).ok().and_then(|f| mappings(&f)).ok_or("no cache header")?.0;
    let (addr, size) = (le64(&header, 0x108), le64(&header, 0x110)); // dylibsTrieAddr, dylibsTrieSize
    let Some(words) = words_at(dir, addr, size / 4 * 4) else { log("androk: the shared cache has no index of paths"); return Ok(()) };
    match camera_word(&words, b"/System/Library/MediaCapture/ISP.mediacapture") {
        Some((i, new)) => { apply(dir, &[(addr + 4 * i as u64, words[i], new)], true)?; }
        // Each boot after the first. The name of a library that is always there tells whether the index was read.
        None => log(&format!("androk: no camera plug-in in the shared cache's index of {size} bytes; libobjc in it: {}", camera_word(&words, b"/usr/lib/libobjc.A.dylib").is_some())),
    }
    Ok(())
}
/// The word of the index that has the last letter of the plug-in's path, and the word to put there.
fn camera_word(words: &[u32], path: &[u8]) -> Option<(usize, u32)> {
    let b: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let last = trie_end(&b, path)?;
    let mut w = words[last / 4].to_le_bytes();
    w[last % 4] = b'_';
    Some((last / 4, u32::from_le_bytes(w)))
}
/// Where the last letter of `path` is in a trie of dyld's. A node: the size of its value and the value, then the number of its
/// children, each with the letters that lead there, a 0 and the place of its node.
fn trie_end(b: &[u8], mut path: &[u8]) -> Option<usize> {
    let number = |at: &mut usize| { // ULEB128
        let (mut v, mut shift) = (0usize, 0);
        loop {
            let c = *b.get(*at)?;
            *at += 1;
            v |= ((c & 0x7f) as usize).checked_shl(shift)?;
            shift += 7;
            if c & 0x80 == 0 { return Some(v); }
        }
    };
    let mut node = 0;
    loop {
        let mut at = node;
        let value = number(&mut at)?;
        at = at.checked_add(value)?;
        let children = *b.get(at)?;
        at += 1;
        let mut next = None;
        for _ in 0..children {
            let n = b.get(at..)?.iter().position(|&c| c == 0)?;
            let (edge, end) = (&b[at..at + n], at + n);
            at = end + 1;
            let place = number(&mut at)?;
            if n > 0 && path.starts_with(edge) { next = Some((n, end - 1, place)); break; }
        }
        let (n, last, place) = next?;
        path = &path[n..];
        if path.is_empty() { return Some(last); }
        node = place;
    }
}

/// Puts words into the cache's files, each checked against the one expected there: how many it
/// changed, and how many it left because another word was there.
fn apply(dir: &Path, words: &[(u64, u32, u32)], tell: bool) -> Result<(usize, usize), String> {
    let (mut done, mut other) = (0, 0);
    for p in files(dir) {
        let Ok(mut f) = std::fs::OpenOptions::new().read(true).write(true).open(&p) else { continue };
        use std::io::{Read, Seek, SeekFrom, Write};
        let mut h = vec![0u8; 0x200];
        if f.read_exact(&mut h).is_err() || &h[..7] != b"dyld_v1" { continue; }
        let (mo, mc) = (le32(&h, 0x10) as u64, le32(&h, 0x14) as u64);
        let mut m = vec![0u8; (mc * 32) as usize];
        f.seek(SeekFrom::Start(mo)).and_then(|_| f.read_exact(&mut m)).map_err(|e| e.to_string())?;
        for &(addr, old, new) in words {
            for i in 0..mc as usize {
                let (a, size, foff) = (le64(&m, i * 32), le64(&m, i * 32 + 8), le64(&m, i * 32 + 16));
                if addr < a || addr >= a + size { continue; }
                let at = foff + addr - a;
                let mut w = [0u8; 4];
                f.seek(SeekFrom::Start(at)).and_then(|_| f.read_exact(&mut w)).map_err(|e| e.to_string())?;
                match u32::from_le_bytes(w) {
                    x if x == old => { f.seek(SeekFrom::Start(at)).and_then(|_| f.write_all(&new.to_le_bytes())).map_err(|e| e.to_string())?; done += 1; if tell { log(&format!("androk: shared cache patched at {addr:#x}")); } }
                    x if x == new => {}
                    x => { other += 1; log(&format!("androk: shared cache word at {addr:#x} is {x:#x}, not patched")); }
                }
            }
        }
    }
    Ok((done, other))
}

/// What of the code for the A20 does not fit in its place, in the free addresses between the parts; with what an earlier run put there.
fn rooms(dir: &Path) -> Result<Vec<Room>, String> {
    let mut taken: Vec<(u64, u64)> = files(dir).iter().filter_map(|p| mappings(&std::fs::File::open(p).ok()?)).flat_map(|(_, m)| m).map(|m| (m.addr, m.addr + m.size)).collect();
    taken.sort();
    let mut rooms: Vec<Room> = taken.windows(2).filter(|w| w[1].0 > w[0].1).map(|w| Room { at: w[0].1, size: w[1].0 - w[0].1, words: vec![] }).collect();
    let Ok(b) = std::fs::read(dir.join(ROOMS)) else { return Ok(rooms) };
    let mut off = vm::PAGE as usize;
    for i in 0..le64(&b, 0) as usize {
        let (at, len) = (le64(&b, 8 + i * 16), le64(&b, 16 + i * 16) as usize);
        let r = rooms.iter_mut().find(|r| r.at == at).filter(|_| off + len <= b.len()).ok_or(format!("{ROOMS}: {at:#x}"))?;
        r.words = b[off..off + len].chunks_exact(4).map(|c| le32(c, 0)).collect();
        // Each piece ends with the branch back, so zeros at the end are the rest of the page.
        while r.words.last() == Some(&0) { r.words.pop(); }
        off += len;
    }
    Ok(rooms)
}
fn keep_rooms(dir: &Path, rooms: &[Room]) -> Result<(), String> {
    let used: Vec<&Room> = rooms.iter().filter(|r| !r.words.is_empty()).collect();
    let mut out = (used.len() as u64).to_le_bytes().to_vec();
    out.extend(used.iter().flat_map(|r| [r.at, vm::round(r.words.len() as u64 * 4)]).flat_map(|w| w.to_le_bytes()));
    out.resize(vm::PAGE as usize, 0);
    for r in &used {
        out.extend(r.words.iter().flat_map(|w| w.to_le_bytes()));
        out.resize(vm::round(out.len() as u64) as usize, 0);
    }
    let new = dir.join(".androk-rooms-new");
    std::fs::File::create(&new).and_then(|mut f| { f.write_all(&out)?; f.sync_all() }).and_then(|_| std::fs::rename(&new, dir.join(ROOMS))).map_err(|e| format!("{ROOMS}: {e}"))
}

/// The code for the A20 in one part of the cache, in words that this CPU has: only what the libraries' headers call instructions,
/// as constants can look like them, and the parts between the libraries, which are branches alone. `fresh`: no run was here before.
fn x1_part(b: &mut [u8], libraries: &[u64], rooms: &mut [Room], pac: bool, old: bool, fresh: bool) -> Result<usize, String> {
    if b.len() < 0x200 || &b[..7] != b"dyld_v1" { return Ok(0); }
    let (mo, mc) = (le32(b, 0x10) as usize, le32(b, 0x14) as usize);
    let (mut n, mut strays) = (0, 0);
    for i in 0..mc {
        let e = mo + i * 32;
        let (addr, size, off, prot) = (le64(b, e), le64(b, e + 8), le64(b, e + 16) as usize, le32(b, e + 28));
        if prot & 4 == 0 || size == 0 { continue; }
        let part = b.get_mut(off..off + size as usize).ok_or(format!("out of range at {off:#x}"))?;
        for (at, len) in code_of(part, addr, libraries, addr == FIRST)? {
            let from = at.checked_sub(addr).filter(|o| o + len <= size && o % 4 == 0).ok_or(format!("code at {at:#x} is not in its part"))? as usize;
            let words = unsafe { std::slice::from_raw_parts_mut(part[from..].as_mut_ptr() as *mut u32, len as usize / 4) };
            if fresh {
                strays += words.iter().enumerate().filter(|(_, w)| *w >> 26 == 5).filter(|(i, w)| {
                    let to = (at + *i as u64 * 4).wrapping_add((((**w << 6) as i32 >> 4) as i64) as u64);
                    rooms.iter().any(|r| to >= r.at && to < r.at + r.size)
                }).count();
                if strays >= HALF { return Err(BROKEN.into()); }
            }
            n += crate::rewrite::x1_code(words, at, rooms, old)?;
            crate::rewrite::code(words, pac);
        }
    }
    Ok(n)
}

/// The addresses of all libraries, from the first file's list.
fn libraries(dir: &Path) -> Result<Vec<u64>, String> {
    let err = |e: std::io::Error| format!("the list of libraries: {e}");
    let f = std::fs::File::open(dir.join(main(dir))).map_err(err)?;
    let mut h = [0; 0x200];
    f.read_exact_at(&mut h, 0).map_err(err)?;
    let mut images = vec![0; le32(&h, 0x1C4) as usize * 32];
    f.read_exact_at(&mut images, le32(&h, 0x1C0) as u64).map_err(err)?;
    Ok(images.chunks(32).map(|i| le64(i, 0)).collect())
}

/// Where the instructions of a part of the cache at `addr` are: address and size. The rest is constants, which can look like them.
fn code_of(b: &[u8], addr: u64, libraries: &[u64], first: bool) -> Result<Vec<(u64, u64)>, String> {
    let (size, mut code) = (b.len() as u64, vec![]);
    for &i in libraries.iter().filter(|&&i| i >= addr && i < addr + size) { code.extend(instructions(b, (i - addr) as usize).ok_or(format!("the library at {i:#x}"))?); }
    // No library: a part with stubs, after a page for its header. The first part has the lists of all libraries and no code; the
    // address of one, 0x2_91c4_f000, reads like an instruction of the A20.
    if code.is_empty() && !first { code.push((addr + vm::PAGE, size.saturating_sub(vm::PAGE))); }
    // iOS 27 has a section "of instructions" that starts at an odd address: only whole words can be any.
    Ok(code.into_iter().map(|(at, len)| (at.next_multiple_of(4), (at + len) & !3)).filter(|(at, end)| at < end).map(|(at, end)| (at, end - at)).collect())
}

/// The sections with instructions of the library whose header is at `o`: address and size.
fn instructions(b: &[u8], o: usize) -> Option<Vec<(u64, u64)>> {
    if le32(b.get(o..o + 32)?, 0) != 0xFEED_FACF { return None; }
    let (count, mut c, mut out) = (le32(b, o + 16), o + 32, vec![]);
    for _ in 0..count {
        let head = b.get(c..c + 8)?;
        let (cmd, len) = (le32(head, 0), le32(head, 4) as usize);
        if cmd == 0x19 && len >= 72 {
            let seg = b.get(c..c + len)?;
            for s in seg[72..].chunks_exact(80).take(le32(seg, 64) as usize) { if le32(s, 64) & 0x8000_0400 != 0 { out.push((le64(s, 32), le64(s, 40))); } }
        }
        c += len;
    }
    Some(out)
}

/// Maps what x1_part put between the parts.
fn map_rooms(dir: &Path) -> Result<(), String> {
    let Ok(f) = std::fs::File::open(dir.join(ROOMS)) else { return Ok(()) };
    let mut h = vec![0; vm::PAGE as usize];
    f.read_exact_at(&mut h, 0).map_err(|e| format!("{ROOMS}: {e}"))?;
    let mut off = vm::PAGE;
    for i in 0..le64(&h, 0) as usize {
        let (at, len) = (le64(&h, 8 + i * 16), le64(&h, 16 + i * 16));
        if !vm::inside(at, len) { return Err(format!("{ROOMS}: {at:#x}")); }
        let r = unsafe { libc::mmap(at as _, len as usize, libc::PROT_READ | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_FIXED, std::os::fd::AsRawFd::as_raw_fd(&f), off as i64) };
        if r == libc::MAP_FAILED { return Err(format!("{ROOMS}: {}", std::io::Error::last_os_error())); }
        off += len;
    }
    Ok(())
}

fn patch(dir: &Path, pac: bool) -> Result<(), String> {
    // The A10 cache has a different layout from both iPhone builds.
    if main(dir) == MAIN_ARM64 { return prepare(dir, true, false); }
    let x1 = main(dir) == MAIN_X1;
    // The Duo's cryptex differs from the Pro's, despite sharing its build number.
    if crate::identity::DUO.load(Relaxed) { return prepare(dir, pac, x1); }
    // iOS 27's words are the translated ones.
    if x1 { prepare(dir, pac, x1)?; }
    apply(dir, if x1 { &CODE_27[..] } else { &CODE[..] }, true)?;
    call_patches(dir)?;
    if x1 { drop_camera(dir)?; }
    if !x1 { prepare(dir, pac, x1)?; }
    Ok(())
}

/// Until 0.2 the code for CPUs without pointer authentication was written over constants too, and what they were is lost.
/// The app offers to prepare such an iOS again (rust/src/firmware.rs).
const SPOILT: &str = ".androk-prepared-nopac";

/// Until 0.3 a start that was ended in here left files half done, and the next one did them again: pointers with the cache's
/// address added twice, branches to pieces that no file has. So many of those in a file are no accident.
const HALF: usize = 8;
const BROKEN: &str = "an earlier start was ended while it prepared this iOS: prepare it again";
const FIRST: u64 = 0x1_8000_0000;

/// Makes the cache's files ones for this CPU, once. It may be ended at any moment: what cannot be done twice is done to a copy,
/// which takes the file's place whole, and the journal names the files that are done with their inodes.
fn prepare(dir: &Path, pac: bool, x1: bool) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let marker = |s: &str| dir.join(format!(".androk-prepared-{s}"));
    let mine = if pac { "pac" } else { "plain" };
    if dir.join(SPOILT).exists() { return Err("an older Androi spoilt this iOS: prepare it again".into()); }
    let rebased = marker("pac").exists() || marker("plain").exists(); // on another CPU: only its code words are missing
    let translated = marker(mine).exists();
    // For CPUs without LRCPC2, which 0.3 did not know of.
    let old = x1 && crate::rewrite::no_unscaled();
    let more = old && !marker("old").exists();
    let limit = std::fs::File::open(dir.join(main(dir))).ok().and_then(|f| mappings(&f)).map_or(0, |(h, _)| le64(&h, 0xE8)); // sharedRegionSize
    // 0.3 went on from a half done cache and called it done: found out once, as every start of it ends with 139.
    if rebased && !marker("checked").exists() {
        let mut twice = 0;
        for p in files(dir) { twice += rebased_twice(&p, limit).map_err(|e| format!("{}: {e}", p.display()))?; }
        if twice >= HALF { let _ = std::fs::write(dir.join(SPOILT), b""); return Err(BROKEN.into()); }
        std::fs::write(marker("checked"), b"").map_err(|e| e.to_string())?;
    }
    if translated && !more { return Ok(()); }
    let t = std::time::Instant::now();
    let journal = dir.join(".androk-journal");
    let done = std::fs::read_to_string(&journal).unwrap_or_default();
    let libraries = libraries(dir)?;
    let copies = !rebased || more;
    let mut space = if x1 && copies { rooms(dir)? } else { vec![] };
    let fresh = !rebased && done.is_empty();
    let new = dir.join(".androk-new");
    let (mut words, mut rebases) = (0, 0);
    for p in files(dir) {
        let err = |e: std::io::Error| format!("{}: {e}", p.display());
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let line = |ino: u64| format!("{name} {ino}");
        if done.lines().any(|l| std::fs::metadata(&p).is_ok_and(|m| l == line(m.ino()))) { continue; }
        let work = if copies { std::fs::copy(&p, &new).map_err(err)?; &new } else { &p };
        let f = std::fs::OpenOptions::new().read(true).write(true).open(work).map_err(err)?;
        let meta = f.metadata().map_err(err)?;
        let len = meta.len() as usize;
        let r = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, std::os::fd::AsRawFd::as_raw_fd(&f), 0) };
        if r == libc::MAP_FAILED { return Err(err(std::io::Error::last_os_error())); }
        let b = unsafe { std::slice::from_raw_parts_mut(r as *mut u8, len) };
        let res = if x1 && copies { x1_part(b, &libraries, &mut space, pac, old, fresh) } else { Ok(0) }
            .and_then(|n| if translated { Ok((n, 0)) } else { prepare_file(b, pac, rebased, &libraries, limit).map(|(w, r)| (w + n, r)) });
        unsafe { libc::msync(r, len, libc::MS_SYNC); libc::munmap(r, len); }
        if res.as_ref().is_err_and(|e| e == BROKEN) { let _ = std::fs::write(dir.join(SPOILT), b""); }
        let (w, n) = res.map_err(|e| format!("{}: {e}", p.display()))?;
        if copies {
            f.sync_all().map_err(err)?;
            if x1 && w != 0 { keep_rooms(dir, &space)?; }
            std::fs::File::options().create(true).append(true).open(&journal).and_then(|mut j| { writeln!(j, "{}", line(meta.ino()))?; j.sync_all() }).map_err(err)?;
            std::fs::rename(&new, &p).map_err(err)?;
        }
        words += w;
        rebases += n;
    }
    if old { std::fs::write(marker("old"), b"").map_err(|e| e.to_string())?; }
    if !rebased { std::fs::write(marker("checked"), b"").map_err(|e| e.to_string())?; }
    std::fs::write(marker(mine), b"").map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&journal);
    log(&format!("androk: shared cache prepared: {rebases} rebases, {words} code words, {} KB between the parts, in {:?}", space.iter().map(|r| r.words.len() / 256).sum::<usize>(), t.elapsed()));
    Ok(())
}

/// How many pages of a done file begin with a pointer past the cache's end (`limit`: its size): its address was added twice. The first run takes the way to
/// a page's next pointers away, so a second one spoils the first alone.
fn rebased_twice(p: &Path, limit: u64) -> std::io::Result<usize> {
    let f = std::fs::File::open(p)?;
    let len = f.metadata()?.len();
    let mut h = [0; 0x200];
    if len < 0x200 { return Ok(0); }
    f.read_exact_at(&mut h, 0)?;
    if h[..7] != *b"dyld_v1" { return Ok(0); }
    let (so, sc) = (le32(&h, 0x138) as u64, le32(&h, 0x13C) as usize);
    if so == 0 || sc > 64 { return Ok(0); }
    let mut maps = vec![0; sc * 56];
    f.read_exact_at(&mut maps, so)?;
    let mut twice = 0;
    for m in maps.chunks(56) {
        let (foff, sfoff, sfsize) = (le64(m, 16), le64(m, 24), le64(m, 32));
        if sfsize < 24 { continue; }
        let mut s = [0; 24];
        f.read_exact_at(&mut s, sfoff)?;
        if le32(&s, 0) != 5 { continue; }
        let (page, count, add) = (le32(&s, 4) as u64, le32(&s, 8) as u64, le64(&s, 16));
        if 24 + count * 2 > sfsize { continue; }
        let mut starts = vec![0; count as usize * 2];
        f.read_exact_at(&mut starts, sfoff + 24)?;
        for (i, s) in starts.chunks(2).enumerate() {
            let start = u16::from_le_bytes([s[0], s[1]]);
            let at = foff + i as u64 * page + start as u64;
            if start == 0xFFFF || at + 8 > len { continue; }
            let mut v = [0; 8];
            f.read_exact_at(&mut v, at)?;
            let v = u64::from_le_bytes(v) & ((1 << 56) - 1); // the top byte is the pointer's own
            twice += (add != 0 && limit != 0 && v >= add + limit) as usize;
        }
    }
    Ok(twice)
}

/// Relocates the ordinary pointers in an ARM64 cache mapping (dyld_cache_slide_info2).
fn slide_v2(mapping: &mut [u8], info: &[u8]) -> Result<usize, String> {
    let invalid = || "invalid slide info v2".to_string();
    if info.len() < 40 { return Err(invalid()); }
    let page = le32(info, 4) as usize;
    let mask = le64(info, 24);
    let shift = mask.trailing_zeros().checked_sub(2).filter(|_| mask != 0).ok_or_else(invalid)?;
    let add = le64(info, 32);
    let table = |at| {
        let start = le32(info, at) as usize;
        let count = le32(info, at + 4) as usize;
        start.checked_add(count.checked_mul(2)?).and_then(|end| info.get(start..end))
    };
    let starts = table(8).ok_or_else(invalid)?;
    let extras = table(16).ok_or_else(invalid)?;
    if !matches!(page, 4096 | 16384) || starts.len() / 2 > mapping.len() / page { return Err(invalid()); }

    let mut rebases = 0;
    for (data, start) in mapping.chunks_exact_mut(page).zip(starts.chunks_exact(2)) {
        let start = u16::from_le_bytes([start[0], start[1]]);
        if start == 0x4000 { continue; }
        let mut chain = |start: u16| -> Result<(), String> {
            let mut offset = usize::from(start & 0x3fff) * 4;
            loop {
                let slot = data.get_mut(offset..offset + 8).ok_or_else(invalid)?;
                let raw = le64(slot, 0);
                let delta = ((raw & mask) >> shift) as usize;
                let value = raw & !mask;
                let value = if value == 0 { 0 } else { value.checked_add(add).ok_or_else(invalid)? };
                slot.copy_from_slice(&value.to_le_bytes());
                rebases += 1;
                if delta == 0 { return Ok(()); }
                offset = offset.checked_add(delta).filter(|&next| next <= page - 8).ok_or_else(invalid)?;
            }
        };
        if start & 0x8000 == 0 { chain(start)?; continue; }
        let extra = usize::from(start & 0x3fff) * 2;
        let mut ended = false;
        for entry in extras.get(extra..).ok_or_else(invalid)?.chunks_exact(2) {
            let entry = u16::from_le_bytes([entry[0], entry[1]]);
            chain(entry)?;
            if entry & 0x8000 != 0 { ended = true; break; }
        }
        if !ended { return Err(invalid()); }
    }
    Ok(rebases)
}

#[cfg(test)]
#[test]
fn plain_cache_v2_relocates_chains_and_leaves_other_pages_alone() {
    let mut info = [0; 50];
    for (i, v) in [2u32, 4096, 40, 3, 46, 2].iter().enumerate() {
        info[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    info[24..32].copy_from_slice(&0x00ff_0000_0000_0000u64.to_le_bytes());
    info[32..40].copy_from_slice(&0x1_8000_0000u64.to_le_bytes());
    for (i, start) in [2u16, 0x8000, 0x4000, 1, 0x8005].iter().enumerate() {
        info[40 + i * 2..42 + i * 2].copy_from_slice(&start.to_le_bytes());
    }
    let mut bytes = vec![0; 3 * 4096];
    for (offset, raw) in [(8, 0x0002_0000_0000_0120u64), (4100, 0x200), (4116, 0x300), (8192, 0x1234)] {
        bytes[offset..offset + 8].copy_from_slice(&raw.to_le_bytes());
    }
    assert_eq!(slide_v2(&mut bytes, &info), Ok(4));
    assert_eq!([8, 16, 4100, 4116, 8192].map(|offset| le64(&bytes, offset)), [0x1_8000_0120, 0, 0x1_8000_0200, 0x1_8000_0300, 0x1234]);
}

fn prepare_file(b: &mut [u8], pac: bool, rebased: bool, libraries: &[u64], limit: u64) -> Result<(usize, usize), String> {
    if b.len() < 0x200 || &b[..7] != b"dyld_v1" { return Ok((0, 0)); }
    let get = |b: &[u8], o: u64, n: u64| -> Result<(), String> { if o.checked_add(n).is_some_and(|e| e <= b.len() as u64) { Ok(()) } else { Err(format!("out of range at {o:#x}")) } };
    let (mut rebases, mut twice) = (0, 0);
    // mappings with slide info: 56-byte entries at 0x138/0x13c
    let (so, sc) = (le32(b, 0x138) as u64, le32(b, 0x13c) as u64);
    if so != 0 && !rebased {
        get(b, so, sc * 56)?;
        for i in 0..sc {
            let e = (so + i * 56) as usize;
            let (foff, sfoff, sfsize) = (le64(b, e + 16), le64(b, e + 24), le64(b, e + 32));
            if sfsize == 0 { continue; }
            get(b, sfoff, 24)?;
            let s = sfoff as usize;
            let (version, page_size, count, value_add) = (le32(b, s), le32(b, s + 4) as u64, le32(b, s + 8) as u64, le64(b, s + 16));
            if version == 2 {
                let size = le64(b, e + 8);
                get(b, sfoff, sfsize)?;
                get(b, foff, size)?;
                let info = b[s..s + sfsize as usize].to_vec();
                rebases += slide_v2(&mut b[foff as usize..(foff + size) as usize], &info)?;
                continue;
            }
            if version != 5 { return Err(format!("slide info v{version} not handled")); }
            get(b, sfoff + 24, count * 2)?;
            for page in 0..count {
                let start = u16::from_le_bytes([b[s + 24 + page as usize * 2], b[s + 25 + page as usize * 2]]);
                if start == 0xFFFF { continue; }
                let mut loc = foff + page * page_size + start as u64;
                loop {
                    get(b, loc, 8)?;
                    let raw = le64(b, loc as usize);
                    let (offset, next) = (raw & ((1 << 34) - 1), (raw >> 52) & 0x7FF);
                    if limit != 0 && offset >= limit && raw >> 34 == 0 { twice += 1; if twice >= HALF { return Err(BROKEN.into()); } }
                    let v = if raw >> 63 != 0 { value_add + offset } else { (value_add + offset) | ((raw >> 34) & 0xFF) << 56 };
                    b[loc as usize..loc as usize + 8].copy_from_slice(&v.to_le_bytes());
                    rebases += 1;
                    if next == 0 { break; }
                    loc += next * 8;
                }
            }
        }
    }
    if b[..15] == *b"dyld_v1arm64ex1" && !rebased { return Ok((0, rebases)); } // x1_part did it
    let (mo, mc) = (le32(b, 0x10) as u64, le32(b, 0x14) as u64);
    get(b, mo, mc * 32)?;
    let mut words = 0;
    for i in 0..mc {
        let e = (mo + i * 32) as usize;
        let (addr, size, foff, prot) = (le64(b, e), le64(b, e + 8), le64(b, e + 16), le32(b, e + 28));
        if prot & 4 == 0 || size == 0 { continue; }
        get(b, foff, size)?;
        let part = &mut b[foff as usize..(foff + size) as usize];
        // The thread pointer's reads are one word each, which no constant is; an LDRAA is one in a thousand of all words.
        let plain = if pac { vec![] } else { code_of(part, addr, libraries, addr == FIRST)? };
        let mut code = |at: u64, len: u64, pac| -> Result<(), String> {
            let at = at.checked_sub(addr).filter(|o| o + len <= size && o % 4 == 0).ok_or(format!("code at {at:#x} is not in its part"))?;
            words += crate::rewrite::code(unsafe { std::slice::from_raw_parts_mut(part[at as usize..].as_mut_ptr() as *mut u32, len as usize / 4) }, pac);
            Ok(())
        };
        code(addr, size, true)?;
        for (at, len) in plain { code(at, len, false)?; }
    }
    Ok((words, rebases))
}

/// Maps the cache under `root` (if any). Returns the end of the shared region.
pub fn map(root: &Path, pac: bool, first: bool) -> Result<u64, String> {
    let dir = root.join(DIR);
    let duo = std::fs::read(root.join("usr/standalone/androi/DeviceTree.bin")).is_ok_and(|tree|
        tree.windows(b"iPhone19,4\0".len()).any(|value| value == b"iPhone19,4\0"));
    crate::identity::DUO.store(duo, Relaxed);
    crate::identity::IPAD.store(main(&dir) == MAIN_ARM64, Relaxed);
    if !dir.join(main(&dir)).is_file() { return Ok(0); }
    crate::identity::A20.store(main(&dir) == MAIN_X1, Relaxed);
    super::fast::cache_mapped();
    if first { patch(&dir, pac)?; }
    let mut base = 0;
    let mut hdr = Vec::new();
    for (i, p) in files(&dir).into_iter().enumerate() {
        let f = std::fs::File::open(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        let Some((h, maps)) = mappings(&f) else { continue };
        for m in &maps {
            if !vm::inside(m.addr, m.size) { return Err(format!("cache mapping {:#x} outside the guest", m.addr)); }
            let prot = (m.prot & 7) as i32;
            let r = unsafe { libc::mmap(m.addr as _, m.size as usize, prot, libc::MAP_PRIVATE | libc::MAP_FIXED, std::os::fd::AsRawFd::as_raw_fd(&f), m.off as i64) };
            if r == libc::MAP_FAILED { return Err(format!("map {} at {:#x}: {}", p.display(), m.addr, std::io::Error::last_os_error())); }
            if i == 0 && (base == 0 || m.addr < base) { base = m.addr; }
        }
        if i == 0 { hdr = h; }
    }
    if base == 0 { return Ok(0); }
    map_rooms(&dir)?;
    let size = le64(&hdr, 0xE8); // sharedRegionSize
    dynamic_region(&dir, &hdr, base)?;
    BASE.store(base, Relaxed);
    log(&format!("androk: shared cache at {base:#x}, {size:#x} bytes"));
    Ok(base + size)
}

/// The dynamic region after the cache: on XNU launchd's dyld builds it and the kernel keeps it.
/// Layout (dyld DynamicRegion v3, as iDroid writes it): magic, the cache file's {fsid, objid},
/// offsets of the OS cryptex path and the cache path, the strings.
fn dynamic_region(dir: &Path, hdr: &[u8], base: u64) -> Result<(), String> {
    let (off, len) = (le64(hdr, 0x1F0), le64(hdr, 0x1F8));
    if off == 0 || len == 0 { return Ok(()); }
    let (addr, len) = (base + off, vm::round(len));
    let r = unsafe { libc::mmap(addr as _, len as usize, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED, -1, 0) };
    if r == libc::MAP_FAILED { return Err(format!("dynamic region: {}", std::io::Error::last_os_error())); }
    let p = unsafe { std::slice::from_raw_parts_mut(addr as *mut u8, len as usize) };
    p[..16].copy_from_slice(b"dyld_data    v3\0");
    // fsid and objid as the guest's stat64 gives them for the cache file (dyld compares them).
    let host = std::ffi::CString::new(dir.join(main(dir)).into_os_string().into_encoded_bytes()).unwrap();
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    unsafe { libc::stat(host.as_ptr(), &mut st) };
    let d = crate::darwin::stat64(&st);
    p[16..20].copy_from_slice(&d[0..4]);
    p[24..32].copy_from_slice(&d[8..16]);
    p[32..36].copy_from_slice(&80u32.to_le_bytes());
    p[36..40].copy_from_slice(&256u32.to_le_bytes());
    let cryptex = b"/System/Cryptexes/OS";
    p[80..80 + cryptex.len()].copy_from_slice(cryptex);
    let path = format!("/{DIR}/{}", main(dir));
    p[256..256 + path.len()].copy_from_slice(path.as_bytes());
    // dyld asks for the file's path by that number in every program. Not known here, all of the user's folders were
    // looked through in vain: 120 ms at each start.
    crate::attrlist::remember(st.st_ino, path.as_bytes());
    unsafe { libc::mprotect(addr as _, len as usize, libc::PROT_READ) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_plug_in_goes_from_the_index() {
        // "/M" leads to 6; there "C/I" to 21 and "x" to 21; there "SP.m" is the end, a node with a value.
        let b = b"\0\x01/M\0\x06\0\x02C/I\0\x15x\0\x15\0\0\0\0\0\0\x01SP.m\0\x1d\x01\x07\0\0\0\0\0";
        let mut words: Vec<u32> = b.chunks_exact(4).map(|c| le32(c, 0)).collect();
        assert_eq!(trie_end(b, b"/MC/ISP.m"), Some(26));
        assert_eq!((trie_end(b, b"/MC/ISP.q"), trie_end(b, b"/MC/ISP"), trie_end(&b[..12], b"/MC/ISP.m")), (None, None, None));
        let (i, new) = camera_word(&words, b"/MC/ISP.m").unwrap();
        words[i] = new;
        assert_eq!(words[i].to_le_bytes()[26 % 4], b'_');
        assert_eq!(camera_word(&words, b"/MC/ISP.m"), None);
    }

    /// The first part of iOS 27's cache and one with stubs: a list of libraries stays as it is.
    #[test]
    fn the_list_of_libraries_is_no_code() {
        const SMIN: u32 = 0x91C4_F000;
        let dir = std::env::temp_dir().join(format!("androk-cache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, addr) in [("dyld_shared_cache_arm64e_x1", 0x1_8000_0000u64), ("dyld_shared_cache_arm64e_x1.02", 0x1_8004_0000)] {
            let mut b = vec![0u8; 2 * vm::PAGE as usize];
            b[..15].copy_from_slice(b"dyld_v1arm64ex1");
            for (at, v) in [(0x10, 0x200u32), (0x14, 1), (0x1C0, 0x400), (0x1C4, (addr == 0x1_8000_0000) as u32), (0x400, SMIN), (0x404, 2), (vm::PAGE as usize, SMIN),
                (0x218, 5), (0x21C, 5)] { b[at..at + 4].copy_from_slice(&v.to_le_bytes()); }
            b[0x200..0x208].copy_from_slice(&addr.to_le_bytes());
            b[0x208..0x210].copy_from_slice(&(2 * vm::PAGE).to_le_bytes());
            std::fs::write(dir.join(name), b).unwrap();
        }
        prepare(&dir, true, true).unwrap();
        let word = |name: &str, at: usize| le32(&std::fs::read(dir.join(name)).unwrap(), at);
        assert_eq!((word("dyld_shared_cache_arm64e_x1", 0x400), word("dyld_shared_cache_arm64e_x1", vm::PAGE as usize)), (SMIN, SMIN));
        assert_eq!(word("dyld_shared_cache_arm64e_x1.02", 0x400), SMIN);
        assert_ne!(word("dyld_shared_cache_arm64e_x1.02", vm::PAGE as usize), SMIN);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A part of the cache with two pages of pointers, each a chain of two, and a library's code.
    fn part(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        let page = vm::PAGE as usize;
        let mut b = vec![0u8; 4 * page];
        let mut put = |o: usize, v: &[u8]| b[o..o + v.len()].copy_from_slice(v);
        put(0, b"dyld_v1  arm64e");
        // One mapping with slide info: address, size, file offset, slide info's offset and size.
        for (o, v) in [(0x10, 0x200u32), (0x14, 1), (0x138, 0x240), (0x13C, 1), (0x21C, 3), (0x3000, 5), (0x3004, page as u32), (0x3008, 2)] { put(o, &v.to_le_bytes()); }
        for (o, v) in [(0xE8, 0x1000_0000u64), (0x200, 0x1_8000_0000), (0x208, 4 * vm::PAGE), (0x240, 0x1_8000_4000), (0x248, 2 * vm::PAGE), (0x250, vm::PAGE), (0x258, 0x3000), (0x260, 64), (0x3010, FIRST)] { put(o, &v.to_le_bytes()); }
        for i in 0..2 { put(0x3018 + 2 * i, &8u16.to_le_bytes()); }
        for i in 0..2 { put((i + 1) * page + 8, &(0x4000u64 | 2 << 52).to_le_bytes()); put((i + 1) * page + 24, &0x5000u64.to_le_bytes()); }
        std::fs::write(dir.join(MAIN), b).unwrap();
    }

    /// Helio G99's tester closed iOS 8 s after its first start; the next start added the cache's address to its pointers again.
    #[test]
    fn a_start_that_was_ended_goes_on() {
        let dir = std::env::temp_dir().join(format!("androk-ended-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        part(&dir);
        let raw = std::fs::read(dir.join(MAIN)).unwrap();
        prepare(&dir, true, false).unwrap();
        let good = std::fs::read(dir.join(MAIN)).unwrap();
        assert_eq!((le64(&good, vm::PAGE as usize + 8), le64(&good, 2 * vm::PAGE as usize + 24)), (0x1_8000_4000, 0x1_8000_5000));
        // Ended after the file was done and before the end: the journal knows it.
        use std::os::unix::fs::MetadataExt;
        std::fs::remove_file(dir.join(".androk-prepared-pac")).unwrap();
        std::fs::write(dir.join(".androk-journal"), format!("{MAIN} {}\n", std::fs::metadata(dir.join(MAIN)).unwrap().ino())).unwrap();
        prepare(&dir, true, false).unwrap();
        assert_eq!(std::fs::read(dir.join(MAIN)).unwrap(), good);
        // Ended while the copy was written: the file itself is as it was.
        std::fs::remove_file(dir.join(".androk-prepared-pac")).unwrap();
        std::fs::write(dir.join(MAIN), &raw).unwrap();
        std::fs::write(dir.join(".androk-new"), &good[..5000]).unwrap();
        prepare(&dir, true, false).unwrap();
        assert_eq!(std::fs::read(dir.join(MAIN)).unwrap(), good);
        assert!(!dir.join(".androk-new").exists() && !dir.join(".androk-journal").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What 0.3 left half done is found out, and the app offers to prepare it again.
    #[test]
    fn pointers_done_before_are_told() {
        let mut b = vec![0u8; 0x10000];
        let mut put = |o: usize, v: &[u8]| b[o..o + v.len()].copy_from_slice(v);
        put(0, b"dyld_v1  arm64e");
        for (o, v) in [(0x138, 0x240u32), (0x13C, 1), (0x3000, 5), (0x3004, 0x1000), (0x3008, HALF as u32)] { put(o, &v.to_le_bytes()); }
        for (o, v) in [(0xE8, 0x1_04B9_4000u64), (0x250, 0x4000), (0x258, 0x3000), (0x260, 64), (0x3010, FIRST)] { put(o, &v.to_le_bytes()); }
        for i in 0..HALF { put(0x4000 + i * 0x1000, &0x1_8000_4000u64.to_le_bytes()); }
        let mut again = b.clone();
        assert_eq!(prepare_file(&mut b, true, false, &[], 0x1_04B9_4000), Err(BROKEN.into()));
        for i in 0..HALF { again[0x4000 + i * 0x1000..][..8].copy_from_slice(&0x4000u64.to_le_bytes()); }
        assert_eq!(prepare_file(&mut again, true, false, &[], 0x1_04B9_4000), Ok((0, HALF)));
        // 0.3's second start did not stop: it did all of them again and called the cache done.
        let dir = std::env::temp_dir().join(format!("androk-twice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".androk-prepared-pac"), b"").unwrap();
        std::fs::write(dir.join(MAIN), &again).unwrap();
        assert_eq!(prepare(&dir, true, false), Ok(()));
        std::fs::remove_file(dir.join(".androk-prepared-checked")).unwrap();
        assert_eq!(prepare_file(&mut again, true, false, &[], 0), Ok((0, HALF)));
        std::fs::write(dir.join(MAIN), &again).unwrap();
        assert_eq!(prepare(&dir, true, false), Err(BROKEN.into()));
        assert!(dir.join(SPOILT).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// iOS 27's part .65 has a section that starts 3 bytes past a word: 24b200f refused all of iOS 27 for it.
    #[test]
    fn a_section_may_start_at_an_odd_address() {
        let (at, smin) = (0x1_8004_0000u64, 0x91C4_F000u32);
        let mut b = vec![0u8; 2 * vm::PAGE as usize];
        let mut put = |o: usize, v: &[u8]| b[o..o + v.len()].copy_from_slice(v);
        put(0, b"dyld_v1arm64ex1");
        for (o, v) in [(0x10, 0x200u32), (0x14, 1), (0x21C, 5), (0x1000, 0xFEED_FACF), (0x1010, 1), (0x1020, 0x19), (0x1024, 72 + 2 * 80), (0x1020 + 64, 2),
            (0x1020 + 72 + 64, 0x8000_0400), (0x1020 + 152 + 64, 0x8000_0400), (0x2030, smin), (0x2034, smin), (0x2038, smin)] { put(o, &v.to_le_bytes()); }
        for (o, v) in [(0x200, at), (0x208, 2 * vm::PAGE), (0x1020 + 72 + 32, at + 0x2033), (0x1020 + 72 + 40, 7), (0x1020 + 152 + 32, at + 0x2041), (0x1020 + 152 + 40, 2)] { put(o, &v.to_le_bytes()); }
        let mut space = [Room { at: at + 2 * vm::PAGE, size: vm::PAGE, words: vec![] }];
        assert_eq!(x1_part(&mut b, &[at + 0x1000], &mut space, true, false, true), Ok(1));
        assert_eq!((le32(&b, 0x2030), le32(&b, 0x2038)), (smin, smin));
        assert_ne!(le32(&b, 0x2034), smin);
        // The way of an iOS that moves to a phone without pointer authentication.
        assert!(prepare_file(&mut b, false, true, &[at + 0x1000], 0).is_ok());
    }

    /// Without pointer authentication `retab` becomes `ret` in a library's code, and a constant beside it stays, though it reads as LDRAA.
    #[test]
    fn constants_are_no_code() {
        let (at, retab, ldraa) = (0x1_8004_0000u64, 0xD65F_0FFFu32, 0xF820_0420u32);
        let mut b = vec![0u8; vm::PAGE as usize];
        let mut put = |o: usize, v: &[u8]| b[o..o + v.len()].copy_from_slice(v);
        put(0, b"dyld_v1  arm64e");
        for (o, v) in [(0x10, 0x200u32), (0x14, 1), (0x21C, 5), (0x1000, 0xFEED_FACF), (0x1010, 1), (0x1020, 0x19), (0x1024, 72 + 2 * 80), (0x1020 + 64, 2),
            (0x1020 + 72 + 64, 0x8000_0400), (0x2000, retab), (0x2004, ldraa)] { put(o, &v.to_le_bytes()); }
        for (o, v) in [(0x200, at), (0x208, vm::PAGE), (0x1020 + 72 + 32, at + 0x2000), (0x1020 + 72 + 40, 4), (0x1020 + 152 + 32, at + 0x2004), (0x1020 + 152 + 40, 4)] { put(o, &v.to_le_bytes()); }
        assert_eq!(prepare_file(&mut b, false, false, &[at + 0x1000], 0), Ok((1, 0)));
        assert_eq!((le32(&b, 0x2000), le32(&b, 0x2004)), (0xD65F_03C0, ldraa));
    }

    /// ANDROK_CACHE_27: a folder with a copy of iOS 27's cache, or of its first parts, which this changes.
    #[test]
    #[ignore]
    fn the_new_cache_is_prepared() {
        let dir = std::path::PathBuf::from(std::env::var("ANDROK_CACHE_27").unwrap());
        let t = std::time::Instant::now();
        prepare(&dir, true, true).unwrap();
        println!("{:?}", t.elapsed());
        let mut h = vec![0; vm::PAGE as usize];
        std::fs::File::open(dir.join(ROOMS)).unwrap().read_exact_at(&mut h, 0).unwrap();
        for i in 0..le64(&h, 0) as usize { println!("room {:#x}: {} KB", le64(&h, 8 + i * 16), le64(&h, 16 + i * 16) / 1024); }
    }
}
