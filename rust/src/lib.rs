//! Androi: iOS on Android. Stage 1: the native app (wgpu + winit, Liquid Glass UI), device
//! check, firmware download and import, settings and logs. The androk kernel comes in stage 2.
#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "android")]
pub mod display;
#[cfg(target_os = "android")]
mod ahead;
pub mod atlas;
pub mod camera;
mod decoder;
mod encoder;
pub mod device;
pub mod firmware;
pub mod gfx;
pub mod haptics;
pub mod i18n;
pub mod ios;
#[cfg(target_os = "android")]
pub mod ios_window;
pub mod gallery;
pub mod ipa;
pub mod logs;
pub mod motion;
pub mod prep;
pub mod root;
pub mod sileo;
pub mod sound;
pub mod tendies;
pub mod ui;
pub mod update;

use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

/// The commit an APK of GitHub Actions was built from, its first seven digits: all are 0.4 until the owner says so.
pub fn build() -> &'static str { option_env!("GITHUB_SHA").and_then(|s| s.get(..7)).unwrap_or("local") }
/// Shown to people, the same as `versionName` in app/build.gradle.
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), " Tester");

static DATA_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// App data: the app's private folder on Android, a temp folder on the desktop.
pub fn data_dir() -> std::path::PathBuf {
    DATA_DIR.get().cloned().unwrap_or_else(|| std::env::temp_dir().join("androi"))
}

pub fn instance(display: Option<Box<dyn wgpu::wgt::WgpuHasDisplayHandle>>) -> wgpu::Instance {
    let mut d = wgpu::InstanceDescriptor::new_without_display_handle();
    d.backends = wgpu::Backends::VULKAN | wgpu::Backends::GL;
    d.display = display;
    wgpu::Instance::new(d)
}

pub async fn device(instance: &wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Option<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::LowPower, compatible_surface: surface, ..Default::default() })
        .await
        .ok()?;
    log::info!("GPU: {:?}", adapter.get_info());
    let _ = ios::GPU_NAME.set(adapter.get_info().name);
    let desc = wgpu::DeviceDescriptor {
        label: Some("androi"),
        required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    };
    let (d, q) = adapter.request_device(&desc).await.ok()?;
    Some((adapter, d, q))
}

/// GPU name and whether it is a Vulkan device (iOS Metal will be translated to Vulkan).
pub fn gpu_info(a: &wgpu::Adapter) -> (String, bool) {
    let i = a.get_info();
    (i.name, i.backend == wgpu::Backend::Vulkan && i.device_type != wgpu::DeviceType::Cpu)
}

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
}

pub struct App {
    instance: Option<wgpu::Instance>,
    renderer: Option<gfx::Renderer>,
    adapter: Option<wgpu::Adapter>,
    atlas: atlas::Atlas,
    ui: ui::Ui,
    gfx: Option<Gfx>,
    last: Instant,
    cursor: (f32, f32),
    mouse_down: bool,
    /// Real system bar insets read; until then retry for a few frames while the view attaches.
    insets_ok: bool,
    insets_tries: u32,
}

impl App {
    fn scale(&self) -> f32 { self.gfx.as_ref().map(|g| g.window.scale_factor() as f32).unwrap_or(1.0) }

    fn wake(&self) { if let Some(g) = &self.gfx { g.window.request_redraw(); } }

    fn resize(&mut self, w: u32, h: u32) {
        let Some(g) = &mut self.gfx else { return };
        let Some(r) = &self.renderer else { return };
        *ios::PHONE.lock().unwrap() = (w, h);
        g.config.width = w.max(1);
        g.config.height = h.max(1);
        g.surface.configure(&r.device, &g.config);
        let s = g.window.scale_factor() as f32;
        self.ui.w = w as f32 / s;
        self.ui.h = h as f32 / s;
        self.insets();
    }

    #[cfg(target_os = "android")]
    fn insets(&mut self) {
        // Android 15 draws every app edge to edge, so ask the decor view for the real system bar sizes.
        let s = self.scale();
        if let Some((top, bottom)) = android::system_bar_insets() {
            self.ui.top = top as f32 / s;
            self.ui.bottom = bottom as f32 / s;
            self.insets_ok = true;
            ios::DENSITY.store(s.to_bits(), std::sync::atomic::Ordering::Relaxed);
            if let Some(n) = android::gesture_bar() { ios::GESTURES.store(n, std::sync::atomic::Ordering::Relaxed); }
        }
    }
    #[cfg(not(target_os = "android"))]
    fn insets(&mut self) {}

    fn draw(&mut self) {
        let s = self.scale();
        let Some(g) = &self.gfx else { return };
        let Some(r) = &mut self.renderer else { return };
        let frame = match g.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            _ => { g.surface.configure(&r.device, &g.config); return; }
        };
        let mut d = ui::Draw::new(&mut self.atlas, s);
        self.ui.build(&mut d);
        let f = d.f;
        r.render(&f, &mut self.atlas, g.config.width, g.config.height, s);
        // Once iOS presents, its frames fill the screen in place of the boot screen.
        if let Some(sc) = crate::ios::take_frame() { r.set_screen(sc.w, sc.h, &sc.px); } else if !crate::ios::busy() { r.clear_screen(); }
        let front = self.ui.screen == ui::Screen::Boot;
        r.hide_screen = !front || !crate::ios::awake();
        #[cfg(target_os = "android")]
        if ios_window::own() { display::set_visible(crate::ios::awake() && crate::ios::running()); }
        else {
            crate::ios::IN_FRONT.store(front, std::sync::atomic::Ordering::Relaxed);
            display::set_visible(!r.hide_screen && crate::ios::running());
        }
        #[cfg(not(target_os = "android"))]
        crate::ios::IN_FRONT.store(front, std::sync::atomic::Ordering::Relaxed);
        let view = frame.texture.create_view(&Default::default());
        r.present(&view, g.config.format);
        g.window.pre_present_notify();
        r.queue.present(frame);
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() { return; }
        let window = Arc::new(el.create_window(Window::default_attributes().with_title("Androi").with_inner_size(winit::dpi::LogicalSize::new(393, 852))).expect("window"));
        let inst = self.instance.get_or_insert_with(|| instance(Some(Box::new(el.owned_display_handle()))));
        let surface = inst.create_surface(window.clone()).expect("surface");
        if self.renderer.is_none() {
            let (a, dev, q) = pollster::block_on(device(inst, Some(&surface))).expect("no usable GPU");
            let (name, vulkan) = gpu_info(&a);
            self.ui.set_gpu(&name, vulkan);
            self.adapter = Some(a);
            self.renderer = Some(gfx::Renderer::new(dev, q));
        }
        let size = window.inner_size();
        let (w, h) = (size.width.max(1), size.height.max(1));
        let r = self.renderer.as_ref().unwrap();
        let adapter = self.adapter.as_ref().unwrap();
        let caps = surface.get_capabilities(adapter);
        let format = caps.formats.iter().copied().find(|f| !f.has_srgb_suffix()).unwrap_or(caps.formats[0]);
        let mut config = surface.get_default_config(adapter, w, h).expect("surface config");
        config.format = format;
        config.present_mode = wgpu::PresentMode::Fifo;
        config.desired_maximum_frame_latency = 2;
        surface.configure(&r.device, &config);
        #[cfg(target_os = "android")]
        {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(RawWindowHandle::AndroidNdk(nw)) = window.window_handle().map(|h| h.as_raw()) {
                display::set_window(nw.a_native_window.as_ptr(), w as i32, h as i32);
            }
        }
        self.gfx = Some(Gfx { window, surface, config });
        #[cfg(target_os = "android")]
        ios::follow_screen();
        self.resize(w, h);
        self.last = Instant::now();
        self.wake();
    }

    fn suspended(&mut self, _el: &ActiveEventLoop) {
        // Android destroys the native window when the app goes to the background.
        self.gfx = None;
        #[cfg(target_os = "android")]
        {
            display::set_window(std::ptr::null_mut(), 0, 0);
            ios::follow_screen();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        let s = self.scale();
        match ev {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(sz) => self.resize(sz.width, sz.height),
            WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(g) = &self.gfx { let sz = g.window.inner_size(); self.resize(sz.width, sz.height); }
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = (now - self.last).as_secs_f32().min(0.05);
                self.last = now;
                let mut moving = self.ui.update(dt);
                if !self.insets_ok && self.insets_tries < 120 {
                    self.insets_tries += 1;
                    self.insets();
                    moving = true;
                }
                self.draw();
                if moving { self.wake(); }
            }
            WindowEvent::Touch(t) => {
                let (x, y) = (t.location.x as f32 / s, t.location.y as f32 / s);
                let phase = match t.phase { TouchPhase::Started => 0, TouchPhase::Moved => 1, _ => 2 };
                self.ui.touch(t.id, phase, x, y);
                self.wake();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x as f32 / s, position.y as f32 / s);
                if self.mouse_down { self.ui.touch(0, 1, self.cursor.0, self.cursor.1); self.wake(); }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                self.mouse_down = state == ElementState::Pressed;
                self.ui.touch(0, if self.mouse_down { 0 } else { 2 }, self.cursor.0, self.cursor.1);
                self.wake();
            }
            WindowEvent::Focused(true) => {
                self.ui.focus();
                self.wake();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                use winit::keyboard::{Key, NamedKey};
                #[cfg(target_os = "android")]
                if let Key::Named(k @ (NamedKey::AudioVolumeUp | NamedKey::AudioVolumeDown)) = event.logical_key {
                    let (up, down) = (k == NamedKey::AudioVolumeUp, event.state == ElementState::Pressed);
                    // iOS repeats a held key itself.
                    let ios_on = self.ui.screen == ui::Screen::Boot && crate::ios::running();
                    if !(ios_on && (event.repeat || crate::ios::volume_key(up, down))) && down { android::volume(up); }
                    return;
                }
                let back = matches!(event.logical_key, Key::Named(NamedKey::GoBack | NamedKey::BrowserBack | NamedKey::Escape));
                if back && event.state == ElementState::Pressed && !event.repeat {
                    if !self.ui.back() {
                        #[cfg(target_os = "android")]
                        android::to_back();
                        #[cfg(not(target_os = "android"))]
                        el.exit();
                    }
                    self.wake();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta { MouseScrollDelta::LineDelta(_, y) => -y * 48.0, MouseScrollDelta::PixelDelta(p) => -p.y as f32 / s };
                self.ui.wheel(dy);
                self.wake();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        // Sleep until the next input when nothing animates: no wasted frames or battery. Behind iOS's
        // own layer a look now and then is enough, to see that iOS ended.
        el.set_control_flow(if self.ui.covered() { ControlFlow::wait_duration(std::time::Duration::from_millis(500)) } else { ControlFlow::Wait });
    }

    fn new_events(&mut self, _el: &ActiveEventLoop, cause: winit::event::StartCause) {
        if matches!(cause, winit::event::StartCause::ResumeTimeReached { .. }) { self.wake(); }
    }
}

pub fn run(event_loop: EventLoop<()>) {
    log::info!("Androi {} on {} ({})", VERSION, std::env::consts::OS, std::env::consts::ARCH);
    let mut app = App {
        instance: None,
        renderer: None,
        adapter: None,
        atlas: atlas::Atlas::new(),
        ui: ui::Ui::new(),
        gfx: None,
        last: Instant::now(),
        cursor: (0.0, 0.0),
        mouse_down: false,
        insets_ok: cfg!(not(target_os = "android")),
        insets_tries: 0,
    };
    event_loop.run_app(&mut app).expect("event loop");
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    if let Some(p) = app.internal_data_path() { let _ = DATA_DIR.set(p); }
    // Android 12 and older give an app no TMPDIR, and Rust's own answer there is a folder no app may write to: androk's self-test
    // ended with 134 before iOS began (#12). None of our threads runs yet.
    if std::env::var_os("TMPDIR").is_none() {
        let tmp = data_dir().join("tmp");
        let _ = std::fs::create_dir_all(&tmp);
        unsafe { std::env::set_var("TMPDIR", tmp); }
    }
    logs::init();
    android::init(&app);
    log::info!("Android SDK {}", android::sdk());
    update::check(false);
    ios::sweep_all();
    if let Some(d) = android::native_dir() { sileo::complete(std::path::PathBuf::from(d).join("libandrok.so"), android::fetch_file); }
    // The activity came back in a process that already ran one (closed from Recents while a download
    // went on): winit allows one event loop per process, so start a fresh process.
    let event_loop = match EventLoop::builder().with_android_app(app.clone()).handle_volume_keys().build() {
        Ok(e) => e,
        Err(e) => { log::warn!("event loop: {e:?}, restarting"); android::restart(); return; }
    };
    run(event_loop);
}
