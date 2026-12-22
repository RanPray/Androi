//! The iOS drivers that go into the root at each boot: `ios-drivers/`, a copy of the root's layout,
//! with the Metal bundle (built on macOS) and AndroiAudio.driver (androaudio/build.sh, any Linux).
//! Without them the app is built without, and iOS has no GPU driver or speaker.
//! CameraUI.framework/ShutterLiquid.metallib stands in for Apple's, compiled for Apple's GPU: the
//! Metal bundle refuses that file, and Camera crashes without an archive. It is an empty archive of
//! the bundle's own format (RgfxBinaryArchiveFile.cpp), so Camera compiles its shutter itself.
use std::path::Path;

fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, String)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() { walk(&p, base, out); continue; }
        out.push((p.strip_prefix(base).unwrap().to_string_lossy().into(), p.canonicalize().unwrap().to_string_lossy().into()));
    }
}

fn main() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("ios-drivers");
    println!("cargo:rerun-if-changed={}", base.display());
    let mut files = Vec::new();
    walk(&base, &base, &mut files);
    files.sort();
    let body: String = files.iter().map(|(rel, abs)| format!("    ({rel:?}, include_bytes!({abs:?})),\n")).collect();
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("drivers.rs");
    std::fs::write(out, format!("pub const DRIVERS: &[(&str, &[u8])] = &[\n{body}];\n")).unwrap();
}
