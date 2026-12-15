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
    u.screen = match arg(args, "--setup").and_then(|s| s.parse().ok()) { Some(n) => ui::Screen::Setup(n), None => ui::Screen::Main };
    u.fw = match arg(args, "--fw").as_deref() {
        Some("dl") => firmware::State::Downloading { done: firmware::SIZE * 42 / 100, paused: false },
        Some("done") => firmware::State::Downloaded,
        Some("import") => firmware::State::Imported { name: firmware::FILE_NAME.into(), size: firmware::SIZE, ok: true },
        Some("bad") => firmware::State::Imported { name: "iPhone11,8_18.7.8_22H352_Restore.ipsw".into(), size: 8_700_000_000, ok: false },
        _ => firmware::State::None,
    };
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
    frame(&mut u, &mut atlas, &mut r);
    let (w, h, px) = r.read_final();
    let file = std::fs::File::create(out).expect("create png");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&px).unwrap();
    println!("wrote {out} ({w}x{h})");
}
