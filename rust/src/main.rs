//! Desktop runner for development, plus a headless screenshot mode:
//! `androi-desktop --shot out.png [--setup 0..3 | --tab 0..2] [--scroll dp] [--fw none|dl|done|import|bad]
//!  [--size 393x852] [--scale 3] [--press x,y] [--tap x,y[,frames]]`. ANDROI_FAKE_DEVICE=sd680|sd8g2|old fakes the phone.
use androi::{atlas, firmware, gfx, ui};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn main() {
    androi::logs::init();
    let args: Vec<String> = std::env::args().collect();
    // `--prep ipsw dir` runs the firmware preparation; `--apfs image dir` extracts one image.
    if let Some(ipsw) = arg(&args, "--prep") {
        let dir = args.last().unwrap();
        let fetch = |url: &str| {
            let o = std::process::Command::new("curl").args(["-fsSL", url]).output()?;
            if !o.status.success() { return Err(std::io::Error::other(format!("curl failed for {url}"))); }
            Ok(o.stdout)
        };
        let mut last = (androi::prep::Step::Done, 0u32);
        let f = std::fs::File::open(&ipsw).expect("IPSW");
        let fw = firmware::matching(&ipsw, f.metadata().expect("IPSW metadata").len()).expect("supported IPSW");
        let r = androi::prep::prepare(fw, &f, dir.as_ref(), &fetch, &mut |s, k| {
            let pct = (k * 100.0) as u32;
            if (s, pct) != last { last = (s, pct); eprintln!("{s:?} {pct}%"); }
        });
        eprintln!("{r:?}");
        std::process::exit(r.is_err() as i32);
    }
    // `--aea in.aea out.dmg` decrypts one AEA member copied out of the IPSW (CI).
    if let Some(src) = arg(&args, "--aea") {
        use androi::prep::aea;
        let r = (|| -> std::io::Result<u64> {
            let f = std::fs::File::open(&src)?;
            let a = aea::Archive { f: &f, base: 0, size: f.metadata()?.len() };
            let md = aea::metadata(&a)?;
            let url = aea::key_url(&md).ok_or_else(|| std::io::Error::other("AEA: no key URL"))?;
            let o = std::process::Command::new("curl").args(["-fsSL", &url]).output()?;
            if !o.status.success() { return Err(std::io::Error::other("curl failed for the AEA key")); }
            let sym = aea::key(&md, &o.stdout)?;
            let mut w = std::io::BufWriter::with_capacity(4 << 20, std::fs::File::create(args.last().unwrap())?);
            aea::decrypt(&a, &sym, &mut w, &mut |_, _| {})
        })();
        eprintln!("{r:?}");
        std::process::exit(r.is_err() as i32);
    }
    if let Some(root) = arg(&args, "--data") {
        // --data root: what a restore leaves in the Data volume (CI).
        let r = androi::prep::data(root.as_ref());
        eprintln!("{r:?}");
        std::process::exit(r.is_err() as i32);
    }
    if let Some(src) = arg(&args, "--im4p") {
        // --im4p in.im4p out: the decoded payload (CI: the DeviceTree for androk).
        let r = std::fs::read(&src).and_then(|b| androi::prep::im4p_decode(&b)).and_then(|d| std::fs::write(args.last().unwrap(), d));
        eprintln!("{r:?}");
        std::process::exit(r.is_err() as i32);
    }
    if let Some(img) = arg(&args, "--apfs") {
        let t = std::time::Instant::now();
        // --lite (CI): leaves out apps and data the boot does not read yet, to fit the runner's disk.
        const HEAVY: [&str; 10] = ["Applications", "System/Library/LinguisticData", "System/Library/PreinstalledAssetsV2",
            "System/Library/Health", "System/Library/NanoTimeKit", "System/Library/Assistant", "System/Library/OnBoardingBundles",
            "System/Library/AccessibilityBundles", "System/Library/PreferenceBundles", "System/Library/ExtensionKit"];
        let lite = args.iter().any(|a| a == "--lite");
        let skip = |p: &str| lite && HEAVY.contains(&p);
        let r = androi::prep::open_image(img.as_ref()).and_then(|mut r| r.extract(args.last().unwrap().as_ref(), &skip, &mut |n, b| eprint!("\r{n} files {} MB", b >> 20)));
        eprintln!("\n{r:?} in {:?}", t.elapsed());
        std::process::exit(r.is_err() as i32);
    }
    if let Some(out) = arg(&args, "--shot") {
        shot(&args, &out);
        return;
    }
    let event_loop = winit::event_loop::EventLoop::new().expect("event loop");
    androi::run(event_loop);
}

fn shot(args: &[String], out: &str) {
    let size = arg(args, "--size").unwrap_or("393x852".into());
    let (w, h) = size.split_once('x').map(|(a, b)| (a.parse::<f32>().unwrap(), b.parse::<f32>().unwrap())).unwrap();
    let scale: f32 = arg(args, "--scale").and_then(|s| s.parse().ok()).unwrap_or(3.0);
    let inst = androi::instance(None);
    let (a, dev, q) = pollster::block_on(androi::device(&inst, None)).expect("no GPU adapter");
    let mut r = gfx::Renderer::new(dev, q);
    let mut atlas = atlas::Atlas::new();
    let mut u = ui::Ui::new();
    let (name, vulkan) = androi::gpu_info(&a);
    u.set_gpu(&name, vulkan);
    u.w = w;
    u.h = h;
    u.top = 36.0;
    u.bottom = 16.0;
    u.set_tab(arg(args, "--tab").and_then(|s| s.parse().ok()).unwrap_or(0));
    u.screen = match arg(args, "--setup").and_then(|s| s.parse().ok()) { Some(n) => ui::Screen::Setup(n), None if args.iter().any(|a| a == "--wallpapers") => { androi::gallery::open(); std::thread::sleep(std::time::Duration::from_millis(200)); ui::Screen::Wallpapers } None if args.iter().any(|a| a == "--panel") => ui::Screen::Panel, None if args.iter().any(|a| a == "--navigation") => ui::Screen::Navigation, None if args.iter().any(|a| a == "--language") => ui::Screen::Language, None if args.iter().any(|a| a == "--root") => { androi::root::check_now(); ui::Screen::Root } None => ui::Screen::Main };
    u.fw = match arg(args, "--fw").as_deref() {
        Some("dl") => firmware::State::Downloading { done: firmware::ALL[0].size * 42 / 100, paused: false, waiting: false },
        Some("stopped") => firmware::State::Downloading { done: firmware::ALL[0].size * 42 / 100, paused: true, waiting: false },
        Some("done") => firmware::State::Downloaded,
        Some("import") => firmware::State::Imported { name: "iPhone11,8_18.7.2_22H124_Restore.ipsw".into(), size: firmware::ALL[0].size, ok: true },
        Some("bad") => firmware::State::Imported { name: "iPhone11,8_18.7.8_22H352_Restore.ipsw".into(), size: 8_700_000_000, ok: false },
        _ => firmware::State::None,
    };
    // --ios prepared | prep | boot | stopped, with --boot-t seconds into the boot screen.
    let marker = androi::ios::dir().join("prepared");
    let _ = std::fs::remove_file(&marker);
    let ios = arg(args, "--ios");
    if matches!(ios.as_deref(), Some("prepared" | "boot" | "stopped")) {
        let _ = std::fs::create_dir_all(androi::ios::dir());
        let _ = std::fs::write(&marker, "22H124\n");
    }
    match ios.as_deref() {
        Some("prep") => androi::ios::set(androi::ios::Phase::Preparing { step: androi::prep::Step::System, frac: 0.41, left: Some(272) }),
        Some(m @ ("boot" | "stopped")) => {
            u.screen = ui::Screen::Boot;
            for l in ["$ androk --selftest", concat!("androk ", env!("CARGO_PKG_VERSION"), ": /bin/hello (LSE true, PAC true)")] { androi::ios::line(l); }
            androi::ios::set(if m == "stopped" { androi::ios::Phase::Ended(137) } else { androi::ios::Phase::Booting });
        }
        _ => {}
    }
    let boot_t: Option<f32> = arg(args, "--boot-t").and_then(|v| v.parse().ok());
    let (pw, ph) = ((w * scale) as u32, (h * scale) as u32);
    let frame = |u: &mut ui::Ui, atlas: &mut atlas::Atlas, r: &mut gfx::Renderer| {
        u.update(1.0 / 60.0);
        let mut d = ui::Draw::new(atlas, scale);
        u.build(&mut d);
        let f = d.f;
        r.render(&f, atlas, pw, ph, scale);
    };
    for _ in 0..30 { frame(&mut u, &mut atlas, &mut r); }
    if let Some(sc) = arg(args, "--scroll").and_then(|s| s.parse::<f32>().ok()) {
        u.wheel(sc);
        for _ in 0..30 { frame(&mut u, &mut atlas, &mut r); }
    }
    // Tap (down and up) somewhere, e.g. to open a dialog.
    if let Some(p) = arg(args, "--tap") {
        let n: Vec<f32> = p.split(',').filter_map(|v| v.parse().ok()).collect();
        u.touch(1, 0, n[0], n[1]);
        u.touch(1, 2, n[0], n[1]);
        // Optional third number: frames to run after the tap (default 60), to catch an animation midway.
        let k = n.get(2).map_or(60, |f| *f as usize);
        for _ in 0..k { frame(&mut u, &mut atlas, &mut r); }
    }
    // Hold a finger down (no release) to capture the pressed look of glass.
    if let Some(p) = arg(args, "--press") {
        let n: Vec<f32> = p.split(',').filter_map(|v| v.parse().ok()).collect();
        u.touch(1, 0, n[0], n[1]);
        for _ in 0..40 { frame(&mut u, &mut atlas, &mut r); }
    }
    if let Some(t) = boot_t { u.boot_t = t; }
    frame(&mut u, &mut atlas, &mut r);
    let (w, h, px) = r.read_final();
    let file = std::fs::File::create(out).expect("create png");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&px).unwrap();
    println!("wrote {out} ({w}x{h})");
}
