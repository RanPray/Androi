//! Screens, layout, touch input and springs. Everything is laid out in dp and scaled to pixels
//! when pushed into the frame. Setup (4 steps) runs once; then Home, Device and Settings tabs.
use crate::atlas::{Atlas, FontW};
use crate::device::{self, Level};
use crate::firmware::{self, State};
use crate::i18n::{tr, LANGS};
use crate::ios::Phase;
use crate::gfx::{Frame, Glass, Quad};

pub const BG: u32 = 0x000000;
pub const INK: u32 = 0xFFFFFF;
pub const MUTED: u32 = 0x8E8E93;
pub const GREEN: u32 = 0x3DDC84;
pub const AMBER: u32 = 0xFFB340;
pub const RED: u32 = 0xFF5A5F;
const VIOLET_LIGHT: u32 = GREEN;

pub fn rgba(hex: u32, a: f32) -> [f32; 4] {
    [((hex >> 16) & 255) as f32 / 255.0, ((hex >> 8) & 255) as f32 / 255.0, (hex & 255) as f32 / 255.0, a]
}

#[derive(Clone, Copy)]
pub enum Layer { Scene, Under, Over, TopUnder, Top }

/// Frame builder in dp.
pub struct Draw<'a> {
    pub f: Frame,
    pub atlas: &'a mut Atlas,
    pub s: f32,
    glyphs: Vec<(f32, f32, crate::atlas::Glyph)>,
    /// Page transition: horizontal offset (dp) and opacity of everything below the top layer.
    pub ox: f32,
    pub alpha: f32,
    /// Opacity of the top layer (the tab bar fades behind a dialog).
    pub top_alpha: f32,
}

impl<'a> Draw<'a> {
    pub fn new(atlas: &'a mut Atlas, s: f32) -> Self {
        atlas.set_face(crate::i18n::cjk_face());
        Draw { f: Frame { clear: rgba(BG, 1.0), ..Default::default() }, atlas, s, glyphs: Vec::new(), ox: 0.0, alpha: 1.0, top_alpha: 1.0 }
    }
    fn push(&mut self, l: Layer, mut q: Quad) {
        let a = if matches!(l, Layer::Top | Layer::TopUnder) { self.top_alpha } else { self.alpha };
        q.color[3] *= a;
        q.color2[3] *= a;
        self.list(l).push(q);
    }
    fn list(&mut self, l: Layer) -> &mut Vec<Quad> {
        match l { Layer::Scene => &mut self.f.scene, Layer::Under => &mut self.f.under, Layer::Over => &mut self.f.over, Layer::TopUnder => &mut self.f.under2, Layer::Top => &mut self.f.top }
    }
    fn px(&self, x: f32, y: f32, w: f32, h: f32) -> [f32; 4] { [(x + self.ox) * self.s, y * self.s, w * self.s, h * self.s] }

    pub fn rect(&mut self, l: Layer, x: f32, y: f32, w: f32, h: f32, r: f32, c: [f32; 4]) {
        let q = Quad { rect: self.px(x, y, w, h), color: c, params: [r * self.s, 0.0, 0.0, 0.0], ..Default::default() };
        self.push(l, q);
    }
    /// The picture in this place (gfx::PLACES).
    pub fn picture(&mut self, l: Layer, x: f32, y: f32, w: f32, h: f32, r: f32, place: usize) {
        let q = Quad { rect: self.px(x, y, w, h), uv: crate::gfx::pic_uv(place), color: rgba(INK, 1.0), params: [r * self.s, 4.0, 0.0, 0.0], ..Default::default() };
        self.push(l, q);
    }
    pub fn ring(&mut self, l: Layer, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, c: [f32; 4]) {
        let q = Quad { rect: self.px(x, y, w, h), color: c, params: [r * self.s, 0.0, 0.0, width * self.s], ..Default::default() };
        self.push(l, q);
    }
    pub fn grad(&mut self, l: Layer, x: f32, y: f32, w: f32, h: f32, r: f32, top: [f32; 4], bottom: [f32; 4]) {
        let q = Quad { rect: self.px(x, y, w, h), color: top, color2: bottom, params: [r * self.s, 2.0, 0.0, 0.0], ..Default::default() };
        self.push(l, q);
    }
    pub fn shadow(&mut self, l: Layer, x: f32, y: f32, w: f32, h: f32, r: f32, soft: f32, c: [f32; 4]) {
        let q = Quad { rect: self.px(x, y, w, h), color: c, params: [r * self.s, 3.0, soft * self.s, 0.0], ..Default::default() };
        self.push(l, q);
    }
    pub fn glass(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, g: GlassStyle) { self.glass_in(false, x, y, w, h, r, g) }
    /// Glass above everything else (tab bar, toast).
    pub fn glass_top(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, g: GlassStyle) { self.glass_in(true, x, y, w, h, r, g) }
    fn glass_in(&mut self, top: bool, x: f32, y: f32, w: f32, h: f32, r: f32, g: GlassStyle) {
        let s = self.s;
        let rect = self.px(x, y, w, h);
        let list = if top { &mut self.f.glass2 } else { &mut self.f.glass };
        list.push(Glass {
            rect,
            tint: g.tint,
            params: [r * s, g.refract * s, g.frost, if top { self.top_alpha } else { self.alpha }],
            extra: [g.bevel * s, g.dispersion, g.spec, g.press],
        });
    }
    /// Text with its top-left at (x, y), in the app's language; returns the width in dp.
    pub fn text(&mut self, l: Layer, x: f32, y: f32, px: f32, f: FontW, c: [f32; 4], t: &str) -> f32 {
        let t = &*tr(t);
        let s = self.s;
        let mut g = std::mem::take(&mut self.glyphs);
        g.clear();
        let w = self.atlas.layout(f, px * s, t, (x + self.ox) * s, y * s + self.atlas.ascent(f, px * s), &mut g);
        for (gx, gy, gl) in &g {
            let q = Quad { rect: [gx + gl.ox, gy + gl.oy, gl.w, gl.h], uv: gl.uv, color: c, params: [0.0, 1.0, 0.0, 0.0], ..Default::default() };
            self.push(l, q);
        }
        self.glyphs = g;
        w / s
    }
    pub fn measure(&mut self, px: f32, f: FontW, t: &str) -> f32 { let s = self.s; self.atlas.measure(f, px * s, &tr(t)) / s }
    /// Text that gets smaller where it has less room than it needs, to 3/4; then it is cut.
    pub fn fit(&mut self, l: Layer, x: f32, y: f32, px: f32, f: FontW, c: [f32; 4], t: &str, max: f32) -> f32 {
        let k = (max / self.measure(px, f, t).max(1.0)).min(1.0);
        if k == 1.0 { return self.text(l, x, y, px, f, c, t); }
        let small = px * k.max(0.75);
        let y = y + (px - small) * 0.6;
        if k >= 0.75 { return self.text(l, x, y, small, f, c, t); }
        let line = self.wrap(small, f, t, max).swap_remove(0);
        self.text(l, x, y, small, f, c, &line)
    }
    pub fn fit_center(&mut self, l: Layer, cx: f32, y: f32, px: f32, f: FontW, c: [f32; 4], t: &str, max: f32) {
        let w = self.measure(px, f, t);
        let w = w.min(max);
        self.fit(l, cx - w / 2.0, y, px, f, c, t, max);
    }
    /// An icon and a label in the middle of a button that is `w` wide.
    pub fn labelled(&mut self, cx: f32, y: f32, w: f32, px: f32, icon: &'static str, size: f32, c: [f32; 4], t: &str) {
        let gap = size + 8.0;
        let tw = self.measure(px, FontW::Bold, t).min(w - 24.0 - gap);
        self.icon(Layer::Over, icon, cx - (tw + gap) / 2.0, y, size, c);
        self.fit(Layer::Over, cx - (tw + gap) / 2.0 + gap, y - 0.5, px, FontW::Bold, c, t, tw + 0.5);
    }
    /// Breaks `t` into lines no wider than `max`, at spaces, and between Chinese and Japanese characters.
    pub fn wrap(&mut self, px: f32, f: FontW, t: &str, max: f32) -> Vec<String> {
        let (s, mut out) = (self.s, Vec::new());
        for para in t.split('\n') {
            let para = tr(para);
            let mut line = String::new();
            for piece in pieces(&para) {
                let try_ = format!("{line}{piece}");
                if !line.is_empty() && self.atlas.measure(f, px * s, try_.trim_end()) / s > max {
                    out.push(std::mem::take(&mut line).trim_end().to_string());
                    line = piece.to_string();
                } else { line = try_; }
            }
            out.push(line.trim_end().to_string());
        }
        out
    }
    /// Wrapped paragraph; returns its height.
    pub fn para(&mut self, l: Layer, x: f32, y: f32, px: f32, f: FontW, c: [f32; 4], t: &str, max: f32) -> f32 {
        let lh = px * 1.38;
        let lines = self.wrap(px, f, t, max);
        for (i, ln) in lines.iter().enumerate() { self.text(l, x, y + i as f32 * lh, px, f, c, ln); }
        lines.len() as f32 * lh
    }
    pub fn text_center(&mut self, l: Layer, cx: f32, y: f32, px: f32, f: FontW, c: [f32; 4], t: &str) {
        let w = self.measure(px, f, t);
        self.text(l, cx - w / 2.0, y, px, f, c, t);
    }
    pub fn icon(&mut self, l: Layer, name: &'static str, x: f32, y: f32, size: f32, c: [f32; 4]) {
        let g = self.atlas.icon(name, size * self.s);
        let q = Quad { rect: [((x + self.ox) * self.s).round(), (y * self.s).round(), g.w, g.h], uv: g.uv, color: c, params: [0.0, 1.0, 0.0, 0.0], ..Default::default() };
        self.push(l, q);
    }
    /// The Androi logo (two phone cards), `size` dp square.
    pub fn logo(&mut self, l: Layer, x: f32, y: f32, size: f32) {
        let r = size * 0.223;
        self.rect(l, x, y, size, size, r, rgba(0x1C1C1E, 1.0));
        self.icon(l, "logo-back", x, y, size, rgba(GREEN, 1.0));
        self.icon(l, "logo-front", x, y, size, rgba(INK, 1.0));
        self.icon(l, "logo-dots", x, y, size, rgba(0x000000, 1.0));
        self.icon(l, "logo-dots2", x, y, size, rgba(0x000000, 0.45));
    }
}

/// Where a line may break: after spaces, and after a CJK character unless closing punctuation follows. Korean has spaces.
fn pieces(t: &str) -> Vec<&str> {
    let cjk = |c: char| matches!(c, '\u{3000}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{FF00}'..='\u{FFEF}');
    let (mut out, mut from) = (vec![], 0);
    let mut it = t.char_indices().peekable();
    while let Some((_, c)) = it.next() {
        let Some(&(at, next)) = it.peek() else { break };
        let after = c == ' ' && next != ' ' || (cjk(c) || cjk(next)) && !"、。，．！？：；）」』”％ーっゃゅょッャュョ".contains(next) && !"（「『“".contains(c) && next != ' ';
        if after { out.push(&t[from..at]); from = at; }
    }
    out.push(&t[from..]);
    out
}

#[derive(Clone, Copy)]
pub struct GlassStyle { pub tint: [f32; 4], pub refract: f32, pub frost: f32, pub bevel: f32, pub dispersion: f32, pub spec: f32, pub press: f32 }

impl GlassStyle {
    /// Cards and bars: the regular material, frosted with a lens rim.
    pub fn card() -> Self { GlassStyle { tint: rgba(0x1C1C1E, 0.55), refract: 14.0, frost: 0.92, bevel: 20.0, dispersion: 0.35, spec: 1.0, press: 0.0 } }
    /// Tab bar: darker, so the content scrolling under it stays quiet.
    pub fn bar() -> Self { GlassStyle { tint: rgba(0x1C1C1E, 0.6), ..Self::card() } }
    /// Buttons tinted with a colour.
    pub fn tinted(c: u32, a: f32) -> Self { GlassStyle { tint: rgba(c, a), refract: 10.0, frost: 0.85, bevel: 14.0, dispersion: 0.3, spec: 1.1, press: 0.0 } }
    /// The moving selection lens in the tab bar: clearer, stronger bend.
    pub fn lens(press: f32) -> Self { GlassStyle { tint: rgba(0x3A3A3C, 0.72 - 0.2 * press), refract: 16.0, frost: 0.85 - 0.4 * press, bevel: 16.0, dispersion: 0.6, spec: 1.3, press } }
}

// ---------- Animation ----------

#[derive(Clone, Copy)]
pub struct Spring { pub x: f32, pub v: f32, pub target: f32, k: f32, c: f32 }

impl Spring {
    pub fn new(x: f32, k: f32, c: f32) -> Self { Spring { x, v: 0.0, target: x, k, c } }
    /// UIKit spring from damping ratio and response (s): omega = 2*pi/response, unit mass.
    pub fn ios(x: f32, ratio: f32, response: f32) -> Self { let mut s = Self::new(x, 0.0, 0.0); s.spec(ratio, response); s }
    /// Compose-style spring from damping ratio and stiffness.
    pub fn stiff(x: f32, ratio: f32, k: f32) -> Self { let mut s = Self::new(x, 0.0, 0.0); s.spec_k(ratio, k); s }
    pub fn spec(&mut self, ratio: f32, response: f32) { let w = std::f32::consts::TAU / response; self.spec_k(ratio, w * w); }
    pub fn spec_k(&mut self, ratio: f32, k: f32) { self.k = k; self.c = 2.0 * ratio * k.sqrt(); }
    pub fn step(&mut self, dt: f32) -> bool {
        // Semi-implicit Euler in small steps keeps stiff springs stable at any frame rate.
        let n = (dt / 0.004).ceil().max(1.0) as usize;
        let h = dt / n as f32;
        for _ in 0..n {
            let a = -self.k * (self.x - self.target) - self.c * self.v;
            self.v += a * h;
            self.x += self.v * h;
        }
        let moving = (self.x - self.target).abs() > 0.0005 || self.v.abs() > 0.002;
        if !moving { self.x = self.target; self.v = 0.0; }
        moving
    }
}

/// iOS 27 alert timeline (UIAlertControllerVisualStyleAlert, from Glasmio's IosAlertMotion):
/// a 0.404 s critically damped curve, (1 + w t) e^(-w t) settles to 0.001 at the end.
#[derive(Clone, Copy)]
pub struct Fade { from: f32, to: f32, t: f32 }

impl Fade {
    const DUR: f32 = 0.404;
    const OMEGA: f32 = 22.854_984;
    fn new(x: f32) -> Self { Fade { from: x, to: x, t: Self::DUR } }
    fn value(&self) -> f32 {
        let p = if self.t >= Self::DUR { 1.0 } else { let q = Self::OMEGA * self.t; 1.0 - (1.0 + q) * (-q).exp() };
        self.from + (self.to - self.from) * p
    }
    /// Begins from the current value, like UIKit's "begin from current state".
    fn set(&mut self, to: f32) { if to != self.to { self.from = self.value(); self.to = to; self.t = 0.0; } }
    fn snap(&mut self, x: f32) { *self = Fade::new(x); }
    fn step(&mut self, dt: f32) -> bool { let was = self.t < Self::DUR; self.t += dt; was }
}

/// Press growth of glass (Glasmio `navigationPressScale` with UIKit's lift points).
fn press_scale(w: f32, h: f32, press: f32) -> f32 {
    let (short, long) = (w.min(h), w.max(h));
    let lift = if long < 120.0 { 16.0 } else { 16.0 - 12.0 * ((short - 44.0) / 116.0).clamp(0.0, 1.0) };
    1.0 + lift * press / long.max(1.0)
}

#[derive(Default, Clone, Copy)]
pub struct Scroll { pub y: f32, pub vel: f32, pub max: f32, dragging: bool }

impl Scroll {
    fn step(&mut self, dt: f32) -> bool {
        if self.dragging { return false; }
        let mut moving = false;
        if self.vel.abs() > 1.0 {
            self.y += self.vel * dt;
            self.vel *= (-dt * 2.2).exp(); // iOS-like deceleration
            moving = true;
        } else { self.vel = 0.0; }
        // Rubber band back inside the bounds.
        let hi = self.max.max(0.0);
        if self.y < 0.0 || self.y > hi {
            let t = self.y.clamp(0.0, hi);
            self.y += (t - self.y) * (1.0 - (-dt * 14.0).exp());
            self.vel *= 0.6;
            if (self.y - t).abs() < 0.3 { self.y = t; } else { moving = true; }
        }
        moving
    }
}

// ---------- App state ----------

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action { Navigation, Raise(usize), Language, SetLanguage(Option<usize>), Next, Back, Recheck, LiftLimit, AboutPhone, DevOptions, ShareAdb, Download, Get(usize), PauseDownload, CancelDownload, Import, Finish, Tab(usize), Toggle(usize), Serial, ShareLogs, CheckUpdate, RedoSetup, Source, ImportIpa, Wallpapers, ImportWallpaper, Search, SearchAll, Wallpaper(u32), Sileo, WifiName, DeleteFirmware, DeleteIos, Yes, CloseDialog, ExpandBar, Start, Prepare, CloseBoot, Hide, Resume, Root, RootCheck, RootBest, RootCpu(usize), RootGpu(usize), RootLimit, RootApps, ImportDriver, RemoveDriver, RemovePasscode, ClosePanel, Renderer(bool), Refresh(u32), Smooth(u32), Pick(Pick), Choose(Pick, usize), DriverMode, None }

/// Actions that need a yes before they run, because they delete or replace something.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Confirm { RemoveFirmware, RemoveIos, CancelDownload, NewSerial, RemoveDriver, InstallSileo, RemoveSileo, RemovePasscode, Limit, Update, Pick(Pick) }

/// Settings with a list of choices, after iDroid's: how large iOS draws, how sharp, and its island. And with more than one
/// firmware on the phone: the one to start, and the one an IPA goes into.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pick { Size, Quality, Island, Firmware, Ipa, DisplayFit }
impl Pick {
    fn file(self) -> &'static str { ["size", crate::ios::quality_file(), "island", "", "", crate::ios::display_fit_file()][self as usize] }
    fn title(self) -> &'static str { ["Interface size", "Rendering quality", "Dynamic Island", "iOS firmware", "Import IPA", if firmware::current().duo() { "iPhone Duo display" } else { "iPad display" }][self as usize] }
    fn note(self) -> &'static str { ["Fewer points enlarge the interface.", "Fewer pixels are less work and less heat.", "iOS shows it at the camera.", "Each iOS keeps its own apps and settings.", "Which iOS gets the app?", if firmware::current().duo() { "Choose how iPhone Duo fits your screen." } else { "Choose how iPadOS fits your screen." }][self as usize] }
    fn now(self) -> usize { match self { Pick::Size => crate::ios::points(), Pick::Quality => crate::ios::quality(), Pick::Island => crate::ios::island(),
        Pick::Firmware => firmware::ALL.iter().position(|f| f.key() == firmware::current().key()).unwrap_or(0), Pick::Ipa => usize::MAX,
        Pick::DisplayFit => crate::ios::display_fullscreen() as usize } }
    /// Each choice: what is saved for it, its name, and the pixels iOS draws then.
    fn choices(self) -> Vec<(usize, String, String)> {
        let pixels = |q, p| { let (w, h, scale) = crate::ios::sizes(q, p); format!("{}×{}", w * scale, h * scale) };
        let q = crate::ios::quality();
        match self {
            Pick::Size => crate::ios::POINTS.iter().map(|&p| (p, if p == 0 { format!("{} · {} pt", tr("Auto"), crate::ios::sizes(q, 0).0) } else { format!("{p} pt wide") }, pixels(q, p))).collect(),
            Pick::Quality => crate::ios::SHARPEST.iter().filter(|&&i| crate::ios::offered(i, firmware::current().ios18()) == i && (!firmware::current().ipad() || crate::ios::QUALITY[i].0 <= 2)).map(|&i| {
                let (scale, plain) = crate::ios::QUALITY[i];
                // Reduce Transparency: iOS 18 has blurs to lose, the later ones their glass (those with an island of their own).
                let less = if !plain { String::new() } else { format!(" · {}", tr(if firmware::current().island { "no liquid glass" } else { "no blur" })) };
                (i, format!("{scale}×{less}"), pixels(i, crate::ios::points()))
            }).collect(),
            Pick::Island => ["Off", "With Live Activities", "Always"].iter().enumerate().map(|(i, l)| (i, l.to_string(), String::new())).collect(),
            Pick::DisplayFit => [if firmware::current().duo() { "Inner display aspect ratio" } else { "iPad aspect ratio" }, "Full screen"].iter().enumerate().map(|(i, l)| (i, tr(l).into_owned(), String::new())).collect(),
            Pick::Firmware | Pick::Ipa => firmware::ALL.iter().enumerate().filter(|(_, f)| f.prepared() || self == Pick::Firmware && State::load(f) != State::None)
                .map(|(i, f)| (i, f.name(), f.device.to_string())).collect(),
        }
    }
    fn value(self) -> String { let now = self.now(); self.choices().into_iter().find(|c| c.0 == now).map(|c| c.1).unwrap_or_default() }
}

/// How the page change animates: root tabs cross-fade, setup steps push and pop.
#[derive(Clone, Copy, PartialEq)]
enum Nav { Fade, Push, Pop, Grow, Shrink }

struct Hit { x: f32, y: f32, w: f32, h: f32, a: Action }

#[derive(Clone, Copy, PartialEq, Debug)]
/// Boot: the black screen of a start, with the logo animation, until iOS is there.
/// Panel: the launcher shortcut's own Settings page, over a running iOS.
pub enum Screen { Setup(u8), Main, Boot, Panel, Root, Language, Wallpapers, Navigation }

struct Touch { id: u64, x0: f32, y0: f32, y: f32, t: f32, drag: bool, hit: Option<usize> }

/// Toggles in Settings, saved as `name=0/1` lines.
pub const TOGGLES: [(&str, &str, &str); 13] = [
    ("nav_bar", "Android navigation bar", "Keep it shown, so a swipe up always reaches iOS"),
    ("back_home", "Back goes to Home", "Android's back gesture is iOS's home button"),
    ("pip", "Picture-in-picture", "A small iOS window when you leave the app"),
    // Not "camera" or "cameras": older versions saved those as off with any other switch, and iOS then had no camera at all.
    ("lenses", "Camera", "iOS uses the phone's lenses. Off saves memory"),
    ("fps", "Frame rate and GPU driver", "A small line over iOS, such as 60 FPS · Turnip"),
    ("ahead", "Frame generation", "Experimental, Adreno only. Moving edges may flicker"),
    ("no_widgets", "Without widgets", "Less work for iOS. Widgets stay empty"),
    // The next four are iOS's own switches (ios::LOOKS): Androi writes one only when it changes here.
    ("flat", "Reduce transparency", "Fewer blurs in iOS, less work for the GPU"),
    ("calm", "Reduce motion", "iOS fades instead of zooming"),
    ("bold", "Bold text", "Thicker letters in iOS"),
    ("dark", "Dark mode", "iOS with a dark background"),
    ("tweaks", "Enable tweak injection", "Tweaks from Sileo load into iOS at its next start"),
    ("fast_cores", "All CPU cores for iOS", "Also when Android wants iOS on the slow ones"),
];
/// The last two switches are not with the display: Sileo's, and the root page's.
const TWEAKS: usize = TOGGLES.len() - 2;
const CORES: usize = TWEAKS + 1;
/// The first two are on the Navigation page.
const NAVIGATION: usize = 2;

pub struct Ui {
    pub w: f32,
    pub h: f32,
    pub top: f32,
    pub bottom: f32,
    pub screen: Screen,
    pub tab: usize,
    /// Tab lens (Glasmio NavigationTabMotion): centre in slots, lift while pressed.
    lens: Spring,
    lift: Spring,
    lift_hold: f32,
    lift_release: bool,
    /// Page change 0 -> 1, the page it comes from, and how.
    trans: Spring,
    prev: Option<(Screen, usize)>,
    nav: Nav,
    /// Press of the last touched control (UIKit flex: damping .5, stiffness 300).
    press: Spring,
    pressed_a: Action,
    /// Switches: value and lens lift (iOS 27, 63x28 track, 37x24 thumb).
    knobs: [Spring; TOGGLES.len()],
    knob_lift: [Spring; TOGGLES.len()],
    knob_hold: [f32; TOGGLES.len()],
    prog: f32,
    pub scroll: [Scroll; 9],
    /// The row that the wallpapers grew out of; the words looked for; whose picture is in which place, and since which frame it is not drawn.
    grown: [f32; 4],
    words: String,
    places: Vec<(u32, u32)>,
    frame: u32,
    hits: Vec<Hit>,
    touch: Option<Touch>,
    pub device: device::Info,
    gpu: (String, bool),
    pub fw: State,
    /// The iOS that the IPA being picked goes into.
    ipa_to: Option<&'static firmware::Firmware>,
    toggles: [bool; TOGGLES.len()],
    /// The page that Root or Language was opened from.
    root_from: Screen,
    serial: String,
    toast: Option<(String, f32)>,
    /// Open confirmation, its fade and scale (iOS alert: 1.2 -> 1, fade only on dismiss).
    confirm: Option<Confirm>,
    shown: Confirm,
    /// The newer version Confirm::Update names.
    newer: String,
    dlg: Fade,
    dlg_scale: Fade,
    /// Tab bar minimised while scrolling down (0 full .. 1 compact), and the drag's progress.
    /// How far the preview's home bar is raised, in dp.
    rise: Spring,
    compact: Spring,
    compact_drag: f32,
    time: f32,
    poll: f32,
    /// Seconds since the boot screen opened (its animation is a function of this alone).
    pub boot_t: f32,
}

const PAGE_SETUP: usize = 3;
const PAGE_PANEL: usize = 4;
const PAGE_ROOT: usize = 5;
const PAGE_LANGUAGE: usize = 6;
const PAGE_WALLPAPERS: usize = 7;
const PAGE_NAVIGATION: usize = 8;
const HOME_BAR_H: f32 = 236.0;

impl Ui {
    pub fn new() -> Self {
        crate::i18n::load();
        let done = crate::data_dir().join("setup_done").exists();
        let mut ui = Ui {
            w: 393.0, h: 852.0, top: 0.0, bottom: 0.0,
            screen: if done { Screen::Main } else { Screen::Setup(0) },
            tab: 0,
            lens: Spring::ios(0.0, 0.85, 0.40),
            lift: Spring::ios(0.0, 1.0, 0.25),
            lift_hold: 0.0,
            lift_release: false,
            trans: Spring::ios(1.0, 1.0, 0.3),
            prev: None,
            nav: Nav::Fade,
            press: Spring::stiff(0.0, 0.5, 300.0),
            pressed_a: Action::None,
            knobs: [Spring::stiff(0.0, 1.0, 1000.0); TOGGLES.len()],
            knob_lift: [Spring::stiff(0.0, 0.625, 541.542); TOGGLES.len()],
            knob_hold: [0.0; TOGGLES.len()],
            prog: 0.0,
            confirm: None,
            shown: Confirm::RemoveFirmware,
            newer: String::new(),
            dlg: Fade::new(0.0),
            dlg_scale: Fade::new(1.2),
            rise: Spring::ios(0.0, 1.0, 0.3),
            compact: Spring::ios(0.0, 0.8, 0.3),
            compact_drag: 0.0,
            scroll: [Scroll::default(); 9],
            grown: [0.0; 4],
            words: String::new(),
            places: vec![(0, 0); crate::gfx::PLACES],
            frame: 1,
            root_from: Screen::Main,
            hits: Vec::new(),
            touch: None,
            device: device::Info::default(),
            gpu: (String::new(), false),
            fw: State::load(firmware::current()),
            ipa_to: None,
            toggles: [true, true, true, crate::camera::by_default(), false, false, false, false, false, false, false, false, false],
            serial: "F2LXR18N0A7K".into(),
            toast: None,
            time: 0.0,
            poll: 0.0,
            boot_t: 0.0,
        };
        ui.load_settings();
        for i in 0..TOGGLES.len() { ui.knobs[i] = Spring::stiff(ui.toggles[i] as u8 as f32, 1.0, 1000.0); }
        ui
    }

    pub fn set_gpu(&mut self, name: &str, vulkan: bool) {
        self.gpu = (name.to_string(), vulkan);
        self.device = device::read(name, vulkan);
        let rows: Vec<String> = self.device.rows().iter().map(|r| format!("{}: {} ({:?})", r.title, r.value, r.level)).collect();
        log::info!("device check: {}", rows.join(", "));
    }

    fn load_settings(&mut self) {
        let s = std::fs::read_to_string(crate::data_dir().join("settings")).unwrap_or_default();
        for l in s.lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            if let Some(i) = TOGGLES.iter().position(|t| t.0 == k) { self.toggles[i] = v == "1"; }
            // The switch that 0.4 had for it: kept before the next save leaves it out.
            if k == "home_gap" && !crate::data_dir().join("home_bar").exists() { crate::ios::choose("home_bar", (v == "1") as usize); }
            if k == "serial" && !v.is_empty() { self.serial = v.to_string(); }
        }
    }

    fn save_settings(&self) {
        let mut s: String = TOGGLES.iter().zip(self.toggles).map(|(t, on)| format!("{}={}\n", t.0, on as u8)).collect();
        s += &format!("serial={}\n", self.serial);
        let _ = std::fs::write(crate::data_dir().join("settings"), s);
    }

    /// A toast for a change that a running iOS sees at its next start.
    fn toast_next(&mut self, msg: &str) {
        self.toast(&if crate::ios::running() { format!("{msg}\nFrom the next start of iOS.") } else { msg.into() });
    }
    pub fn toast(&mut self, msg: &str) { self.toast = Some((msg.to_string(), 2.6)); }

    /// Moves to another page with the iOS transition (spring damping 1, response 0.3 s).
    fn nav(&mut self, screen: Screen, tab: usize, how: Nav) {
        if (screen, tab) == (self.screen, self.tab) { return; }
        self.prev = Some((self.screen, self.tab));
        self.nav = how;
        self.screen = screen;
        self.tab = tab;
        self.trans = Spring { x: 0.0, v: 0.0, target: 1.0, ..self.trans };
    }

    pub fn set_tab(&mut self, i: usize) {
        let i = i.min(2);
        self.nav(Screen::Main, i, Nav::Fade);
        self.lens.target = i as f32;
        self.compact.target = 0.0;
    }

    /// Back key: one setup step back, or Home; false when the app should close.
    pub fn back(&mut self) -> bool {
        if self.confirm.is_some() { self.act(Action::CloseDialog); return true; }
        match self.screen {
            Screen::Setup(n) if n > 0 => { self.nav(Screen::Setup(n - 1), self.tab, Nav::Pop); true }
            Screen::Main if self.tab != 0 => { self.set_tab(0); true }
            Screen::Boot => {
                if !crate::ios::running() { self.act(Action::CloseBoot); } else if (!crate::ios::IN_FRONT.load(std::sync::atomic::Ordering::Relaxed) || crate::ios::setting("back_home", true)) && !crate::ios::home() { self.act(Action::Hide); }
                true
            }
            Screen::Panel => { self.act(Action::ClosePanel); true }
            Screen::Wallpapers => { self.nav(self.root_from, self.tab, Nav::Shrink); true }
            Screen::Root | Screen::Language | Screen::Navigation => { self.nav(self.root_from, self.tab, Nav::Pop); true }
            _ => false,
        }
    }

    /// Window focus: the file picker may have returned an IPSW, or Android's settings lifted the limit on processes.
    pub fn focus(&mut self) {
        crate::i18n::load(); // Android's may be another one now
        #[cfg(target_os = "android")]
        { self.device.limit = device::process_limit(); }
        #[cfg(target_os = "android")]
        if let Some(n) = crate::android::picked_driver() {
            log::info!("GPU driver import: {n:?}");
            self.toast(if n.is_empty() { "No Vulkan driver in this file" } else if crate::ios::running() { "Driver imported: used from the next start" } else { "Driver imported" });
        }
        #[cfg(target_os = "android")]
        if let Some(w) = crate::android::searched() { self.words = w.trim().into(); self.scroll[PAGE_WALLPAPERS].y = 0.0; }
        #[cfg(target_os = "android")]
        if let Some(uri) = crate::android::picked_ipa() {
            match crate::android::open_uri(&uri) { Some(f) if self.screen == Screen::Wallpapers => crate::gallery::import(f, crate::ios::root()), Some(f) => crate::ipa::import(f, self.ipa_to.take().unwrap_or(firmware::current())), None => self.toast("This file cannot be read") }
        }
        // The launcher's "Settings" shortcut: open the Settings tab, iOS keeps running.
        #[cfg(target_os = "android")]
        if crate::android::open_settings() {
            self.open_panel();
        }
        #[cfg(target_os = "android")]
        if let Some((name, size, uri)) = crate::android::picked_ipsw() {
            let found = firmware::matching(&name, size);
            log::info!("imported {name} ({size} bytes) from {uri}: {}", found.map_or("unknown".into(), |f| f.name()));
            match found {
                Some(_) if crate::ios::running() || crate::ios::busy() => self.toast("Stop iOS first"),
                Some(f) => {
                    self.switch(f);
                    // Its downloaded copy is of no use beside the picked file.
                    if matches!(self.fw, State::Downloaded | State::Downloading { .. }) { crate::android::cancel_download(); }
                    let _ = std::fs::write(f.uri(), &uri);
                    self.fw = State::Imported { name, size, ok: true };
                    self.fw.save(f);
                    self.toast("IPSW imported");
                }
                None => {
                    if self.fw == State::None { self.fw = State::Imported { name, size, ok: false }; }
                    self.toast("Androi does not run the iOS in this IPSW");
                }
            }
        }
    }

    pub fn update(&mut self, dt: f32) -> bool {
        if crate::ios::take_cpu_notice() { self.toast = Some(("GPU not available: iOS runs on the CPU, slower".into(), 5.0)); }
        let importing = crate::ipa::busy();
        if let Some(n) = crate::ipa::take_news() { self.toast = Some((n, if importing { 60.0 } else { 5.0 })); }
        if let Some(n) = crate::gallery::take_news() { self.toast = Some((n, 4.0)); }
        if let Some(n) = crate::sileo::take_news() { self.toast = Some((n, 5.0)); }
        if let Some(n) = crate::root::take_news() {
            self.toast = Some((n, 5.0));
            self.device.limit = device::process_limit();
        }
        if let Some(n) = crate::update::take_news() { self.toast = Some((n, 5.0)); }
        // Not over iOS, the setup or another question.
        if self.confirm.is_none() && matches!(self.screen, Screen::Main | Screen::Panel) {
            if let Some(v) = crate::update::take_found() { self.newer = v; self.toast = None; self.ask(Confirm::Update); }
        }
        self.time += dt;
        let mut moving = importing | (self.screen == Screen::Root) | crate::update::busy() | crate::gallery::busy() | crate::sileo::step().is_some() | self.lens.step(dt) | self.trans.step(dt) | self.press.step(dt) | self.compact.step(dt);
        moving |= self.dlg.step(dt) | self.dlg_scale.step(dt);
        if self.trans.x >= 0.999 { self.prev = None; }
        // Lens lift: held at least 0.22 s, and dropped only once the lens is near its slot.
        self.lift_hold += dt;
        if self.lift_release && self.lift_hold >= 0.22 && (self.lens.x - self.lens.target).abs() * self.bar_w() / 3.0 <= 8.0 {
            self.lift_release = false;
            self.lift.target = 0.0;
        }
        moving |= self.lift.step(dt) | self.lift_release;
        let held = self.touch.as_ref().and_then(|t| t.hit).and_then(|i| self.hits.get(i)).map(|h| h.a);
        for i in 0..TOGGLES.len() {
            self.knob_hold[i] -= dt;
            let up = held == Some(Action::Toggle(i)) || self.knob_hold[i] > 0.0;
            // UIKit lens lift and unlift springs for the switch thumb.
            if up { self.knob_lift[i].spec_k(0.625, 541.542) } else { self.knob_lift[i].spec_k(0.7, 157.914) }
            self.knob_lift[i].target = up as u8 as f32;
            moving |= self.knob_lift[i].step(dt) | (self.knob_hold[i] > 0.0);
        }
        for k in &mut self.knobs { moving |= k.step(dt); }
        if self.screen == Screen::Navigation { self.rise.target = self.raise_dp(crate::ios::raised()); }
        moving |= self.rise.step(dt);
        let want = match self.fw { State::Downloading { done, .. } => done as f32 / firmware::current().size as f32, _ => 0.0 };
        self.prog += (want - self.prog) * (1.0 - (-dt * 6.0).exp());
        for s in &mut self.scroll { moving |= s.step(dt); }
        if let Some((_, t)) = &mut self.toast {
            *t -= dt;
            if *t <= 0.0 { self.toast = None; }
            moving = true;
        }
        if let Some(t) = &mut self.touch { t.t += dt; }
        #[cfg(target_os = "android")]
        self.hand_over();
        if crate::ios::busy() || self.screen == Screen::Boot { self.boot_t += dt; moving |= !self.covered(); }
        // A stopped download changes only when the user taps, so it needs no polling or redraws.
        if let State::Downloading { paused: false, .. } = self.fw {
            self.poll -= dt;
            if self.poll <= 0.0 { self.poll = 0.5; self.poll_download(); }
            // shortcut: redraws every frame while downloading; wake from a timer when battery matters.
            moving = true;
        }
        moving
    }

    /// At iOS's first picture iOS gets its own window; behind it this one goes from the boot screen to the app's pages. When
    /// iOS ended by itself, the boot screen comes back and says why.
    #[cfg(target_os = "android")]
    fn hand_over(&mut self) {
        use crate::ios_window as own;
        if own::take_ended() { self.screen = Screen::Boot; }
        if self.screen != Screen::Boot || !crate::ios::running() { return; }
        if own::shown() { crate::android::show_bars(); self.screen = Screen::Main; }
        else if !own::own() && crate::display::linked() { own::open(self.toggles[0]); }
    }

    /// Nothing of this app is to be seen: iOS's layer lies over it, or iOS's display is off.
    pub fn covered(&self) -> bool {
        #[cfg(target_os = "android")]
        let layer = crate::display::linked();
        #[cfg(not(target_os = "android"))]
        let layer = false;
        self.screen == Screen::Boot && crate::ios::running() && (layer || !crate::ios::awake())
    }

    /// Makes `f` the firmware that is shown, started and downloaded; not while iOS runs or is prepared.
    fn switch(&mut self, f: &'static firmware::Firmware) {
        if f.key() != firmware::current().key() {
            #[cfg(target_os = "android")]
            if matches!(self.fw, State::Downloading { .. }) { crate::android::pause_download(); }
            firmware::choose(f);
        }
        self.fw = State::load(f);
        self.prog = 0.0;
    }

    /// To an iOS that is there, when nothing is left of the chosen one.
    fn to_present(&mut self) {
        let there = firmware::present();
        if !there.iter().any(|f| f.key() == firmware::current().key()) {
            if let Some(&f) = there.first() { self.switch(f); }
        }
    }

    fn poll_download(&mut self) {
        #[cfg(target_os = "android")]
        match crate::android::download_state() {
            Some((8, _, _)) => { self.fw = State::Downloaded; self.fw.save(firmware::current()); log::info!("firmware download finished"); }
            Some((16, _, _)) => { self.fw = State::Failed; self.fw.save(firmware::current()); log::warn!("firmware download failed"); }
            Some((st, done, _)) => self.fw = State::Downloading { done, paused: st == 4, waiting: st == 1 },
            None => { self.fw = State::None; self.fw.save(firmware::current()); }
        }
    }

    // ---------- Input ----------

    fn page(&self) -> usize { match self.screen { Screen::Setup(_) => PAGE_SETUP, Screen::Panel => PAGE_PANEL, Screen::Root => PAGE_ROOT, Screen::Language => PAGE_LANGUAGE, Screen::Wallpapers => PAGE_WALLPAPERS, Screen::Navigation => PAGE_NAVIGATION, _ => self.tab } }

    /// phase 0 down, 1 move, 2 up.
    pub fn touch(&mut self, id: u64, phase: u8, x: f32, y: f32) {
        // The iOS screen fills the window: its touches go to iOS.
        if self.screen == Screen::Boot && crate::ios::running() {
            let (x, y) = (x / self.w, y / self.h);
            let sent = if (firmware::current().ipad() || firmware::current().duo()) && crate::ios::has_picture() {
                let (w, h) = *crate::ios::PHONE.lock().unwrap();
                crate::ios::ipad_touch(id, phase, x, y, w as i32, h as i32, 0)
            } else { crate::ios::touch(id, phase, x, y) };
            if sent { return; }
        }
        match phase {
            0 => {
                if self.touch.is_some() { return; }
                let hit = self.hits.iter().rposition(|h| x >= h.x && x <= h.x + h.w && y >= h.y && y <= h.y + h.h);
                match hit.map(|i| self.hits[i].a) {
                    Some(Action::Tab(_)) => { self.lift.target = 1.0; self.lift_hold = 0.0; self.lift_release = false; }
                    Some(Action::Toggle(i)) => self.knob_hold[i] = 0.22,
                    Some(a) => { self.pressed_a = a; self.press.target = 1.0; }
                    None => {}
                }
                self.compact_drag = self.compact.target;
                let p = self.page();
                self.scroll[p].vel = 0.0;
                self.touch = Some(Touch { id, x0: x, y0: y, y, t: 0.0, drag: false, hit });
            }
            1 => {
                let p = self.page();
                let Some(t) = &mut self.touch else { return };
                if t.id != id { return; }
                if !t.drag && ((y - t.y0).abs() > 8.0 || (x - t.x0).abs() > 8.0) {
                    t.drag = true;
                    if !matches!(t.hit.map(|i| self.hits[i].a), Some(Action::Tab(_))) { t.hit = None; self.press.target = 0.0; }
                }
                if let Some(Action::Tab(_)) = t.hit.map(|i| self.hits[i].a) {
                    // Dragging across the tab bar moves the lens with the finger.
                    let slot = self.bar_full() / 3.0;
                    let x0 = (self.w - self.bar_full()) / 2.0;
                    self.lens.spec(0.85, 0.20); // tracking spring
                    self.lens.target = ((x - x0) / slot - 0.5).clamp(0.0, 2.0);
                    return;
                }
                if t.drag {
                    let dy = y - t.y;
                    let s = &mut self.scroll[p];
                    s.dragging = true;
                    let over = s.y < 0.0 || s.y > s.max.max(0.0);
                    s.y -= if over { dy * 0.45 } else { dy };
                    // iOS minimises the tab bar over 64 dp of scrolling down; it comes back at the top.
                    if p != PAGE_SETUP {
                        if s.y <= 0.0 { self.compact_drag = 0.0; } else if dy < 0.0 && s.max > 96.0 { self.compact_drag = (self.compact_drag - dy / 64.0).min(1.0); }
                        self.compact.target = self.compact_drag;
                    }
                    s.vel = if dt_ok(t.t) { -dy / (1.0 / 60.0) } else { s.vel };
                }
                t.y = y;
            }
            _ => {
                let Some(t) = self.touch.take() else { return };
                if t.id != id { self.touch = Some(t); return; }
                self.lift_release = true;
                self.lens.spec(0.85, 0.40);
                self.press.target = 0.0;
                let p = self.page();
                self.scroll[p].dragging = false;
                // A minimise only finishes once it got all the way.
                self.compact.target = if self.compact_drag >= 1.0 { 1.0 } else { 0.0 };
                if let Some(i) = t.hit {
                    if let Action::Tab(_) = self.hits[i].a {
                        let tab = if t.drag { self.lens.target.round() as usize } else { match self.hits[i].a { Action::Tab(n) => n, _ => 0 } };
                        self.act(Action::Tab(tab));
                    } else if !t.drag {
                        let a = self.hits[i].a;
                        self.act(a);
                    }
                }
            }
        }
    }

    pub fn wheel(&mut self, dy: f32) {
        let p = self.page();
        self.scroll[p].y += dy;
        self.scroll[p].vel = 0.0;
        if p != PAGE_SETUP { self.compact.target = if self.scroll[p].y <= 0.0 { 0.0 } else if dy > 0.0 && self.scroll[p].max > 96.0 { 1.0 } else { self.compact.target }; }
    }

    fn ask(&mut self, c: Confirm) {
        if self.confirm.is_none() && self.dlg.value() < 0.01 { self.dlg_scale.snap(1.2); }
        self.confirm = Some(c);
        self.shown = c;
        self.dlg.set(1.0);
        self.dlg_scale.set(1.0);
    }

    /// Runs a confirmed action.
    fn run(&mut self, c: Confirm) {
        log::info!("confirmed {c:?}");
        match c {
            Confirm::Pick(_) => {} // its rows act themselves
            Confirm::Limit => self.act(Action::LiftLimit),
            Confirm::RemoveFirmware | Confirm::CancelDownload => {
                #[cfg(target_os = "android")]
                crate::android::cancel_download();
                self.fw = State::None;
                self.fw.save(firmware::current());
                self.to_present();
                self.toast(if c == Confirm::RemoveFirmware { "Firmware removed" } else { "Download deleted" });
            }
            // It may have been started while the question was open.
            Confirm::RemoveIos if crate::ios::running() || crate::ios::busy() => self.toast("Stop iOS first"),
            Confirm::RemoveIos => match crate::ios::remove(&crate::ios::dir()) {
                Ok(()) => { self.to_present(); self.toast("iOS removed"); }
                Err(e) => { log::warn!("iOS not removed: {e}"); self.toast("iOS could not be removed"); }
            },
            Confirm::RemoveDriver => {
                let _ = std::fs::remove_dir_all(crate::data_dir().join("driver"));
                self.toast("GPU driver removed");
            }
            Confirm::RemovePasscode => self.toast(if !crate::ios::remove_passcode() { "The passcode could not be removed" }
                else if crate::ios::running() { "iOS has no passcode from its next start" } else { "iOS has no passcode now" }),
            Confirm::InstallSileo => {
                #[cfg(target_os = "android")]
                if let Some(d) = crate::android::native_dir() { crate::sileo::install(std::path::PathBuf::from(d).join("libandrok.so"), crate::android::fetch_file); }
            }
            Confirm::RemoveSileo => crate::sileo::remove(),
            Confirm::Update => {
                #[cfg(target_os = "android")]
                crate::android::open_url(crate::update::PAGE);
            }
            Confirm::NewSerial => {
                let mut x = (self.time.to_bits() as u64).wrapping_mul(0x9E3779B97F4A7C15) ^ 0xA5A5;
                let abc = b"ABCDEFGHJKLMNPQRSTUVWXYZ0123456789";
                self.serial = (0..12).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; abc[(x % abc.len() as u64) as usize] as char }).collect();
                self.save_settings();
                self.toast("New serial number. It applies at the next iOS start.");
            }
        }
    }

    fn act(&mut self, a: Action) {
        log::info!("action {a:?}");
        match a {
            Action::Next => if let Screen::Setup(n) = self.screen { self.scroll[PAGE_SETUP].y = 0.0; self.nav(Screen::Setup((n + 1).min(3)), self.tab, Nav::Push); },
            Action::Back => { self.back(); }
            Action::Recheck => { let (g, v) = self.gpu.clone(); self.set_gpu(&g, v); self.toast("Checked again"); }
            Action::DevOptions => {
                #[cfg(target_os = "android")]
                crate::android::settings_page("android.settings.APPLICATION_DEVELOPMENT_SETTINGS");
            }
            Action::AboutPhone => {
                #[cfg(target_os = "android")]
                crate::android::settings_page("android.settings.DEVICE_INFO_SETTINGS");
            }
            // The setup's page about Android's limit on processes.
            Action::LiftLimit => {
                if self.screen == Screen::Boot { self.act(Action::CloseBoot); }
                self.scroll[PAGE_SETUP].y = 0.0;
                self.nav(Screen::Setup(2), self.tab, Nav::Push);
            }
            Action::ShareAdb => {
                #[cfg(target_os = "android")]
                crate::android::share_text(ADB);
            }
            Action::Download => {
                #[cfg(target_os = "android")]
                if crate::android::start_download(&format!("{} {}", firmware::current().url, firmware::current().size)) {
                    let done = if let State::Downloading { done, .. } = self.fw { done } else { 0 };
                    self.fw = State::Downloading { done, paused: false, waiting: true };
                    self.fw.save(firmware::current());
                }
                #[cfg(not(target_os = "android"))]
                { self.fw = State::Downloading { done: firmware::current().size * 42 / 100, paused: false, waiting: false }; }
                log::info!("firmware download from {}", firmware::current().url);
            }
            // Another iOS beside the current one: it becomes the current one, and its file comes or is unpacked.
            Action::Get(n) => {
                let f = &firmware::ALL[n];
                if crate::ios::running() || crate::ios::busy() { return self.toast("Stop iOS first"); }
                if State::load(f) == State::None && self.device.free_gib > 0.0 && (self.device.free_gib as f64) * 1.073741824e9 < f.size as f64 {
                    return self.toast("Needs 50 GB free. Free some space first.");
                }
                self.switch(f);
                let next = if self.fw.ready() { Action::Prepare } else { Action::Download };
                self.act(next);
            }
            // Stop needs no question: nothing is lost, Play goes on from the same byte.
            Action::PauseDownload => {
                #[cfg(target_os = "android")]
                crate::android::pause_download();
                if let State::Downloading { paused, .. } = &mut self.fw { *paused = true; }
                log::info!("firmware download stopped");
            }
            Action::CancelDownload => self.ask(Confirm::CancelDownload),
            Action::Import => {
                #[cfg(target_os = "android")]
                crate::android::pick_ipsw();
            }
            Action::Finish => {
                let _ = std::fs::write(crate::data_dir().join("setup_done"), "1");
                self.lens = Spring { x: 0.0, target: 0.0, v: 0.0, ..self.lens };
                self.nav(Screen::Main, 0, Nav::Fade);
            }
            Action::Tab(n) => self.set_tab(n),
            Action::Toggle(i) => { self.toggles[i] = !self.toggles[i]; self.knobs[i].target = self.toggles[i] as u8 as f32; self.save_settings();
                if ["ahead", "no_widgets"].contains(&TOGGLES[i].0) || crate::ios::LOOKS.iter().any(|l| l.0 == TOGGLES[i].0) { self.toast_next(if self.toggles[i] { "On" } else { "Off" }); }
            }
            Action::Serial => self.ask(Confirm::NewSerial),
            Action::ShareLogs => {
                let rows: Vec<String> = self.device.rows().iter().map(|r| format!("{}: {} ({:?})", r.title, r.value, r.level)).collect();
                let summary = format!("Androi {} build {}\nFirmware: {:?}\n{}", crate::VERSION, option_env!("GITHUB_SHA").unwrap_or("local"), self.fw, rows.join("\n"));
                #[cfg(target_os = "android")]
                crate::android::share_logs(&summary);
                #[cfg(not(target_os = "android"))]
                println!("{summary}\n{}", crate::logs::path().display());
            }
            Action::RedoSetup => { self.scroll[PAGE_SETUP].y = 0.0; self.nav(Screen::Setup(0), self.tab, Nav::Fade); }
            Action::CheckUpdate => { self.toast("Asking GitHub…"); crate::update::check(true); }
            // Asks each time: the answer may be another one by now.
            Action::Root => {
                self.root_from = self.screen;
                self.scroll[PAGE_ROOT].y = 0.0;
                self.nav(Screen::Root, self.tab, Nav::Push);
                crate::root::check();
            }
            Action::Language => {
                self.root_from = self.screen;
                self.scroll[PAGE_LANGUAGE].y = 0.0;
                self.nav(Screen::Language, self.tab, Nav::Push);
            }
            Action::Navigation => {
                self.root_from = self.screen;
                self.scroll[PAGE_NAVIGATION].y = 0.0;
                self.rise.x = self.raise_dp(crate::ios::raised());
                self.nav(Screen::Navigation, self.tab, Nav::Push);
            }
            Action::Raise(n) => { crate::ios::choose("home_bar", n); let name = self.raise_name(n); self.toast_next(&name); }
            Action::SetLanguage(l) => {
                crate::i18n::choose(l);
                self.toast(if crate::ios::running() { "Saved, for the next start of iOS" } else { "Saved" });
            }
            Action::RootCheck => crate::root::check(),
            Action::RootBest => {
                let (cpu, gpu, cores) = if crate::root::wanted() == crate::root::BEST { (0, 0, false) } else { crate::root::BEST };
                crate::ios::choose("root_cpu", cpu);
                crate::ios::choose("root_gpu", gpu);
                if self.toggles[CORES] != cores { self.act(Action::Toggle(CORES)); }
                self.toast(if cpu == 0 { "Off: Android sets the clocks again" } else if crate::ios::running() { "On: iOS gets the full clocks" } else { "On from the next start of iOS" });
            }
            Action::RootCpu(n) => crate::ios::choose("root_cpu", n),
            Action::RootGpu(n) => crate::ios::choose("root_gpu", n),
            Action::RootLimit => crate::root::lift_limit(),
            Action::RootApps => crate::root::close_apps(),
            Action::Source => {
                #[cfg(target_os = "android")]
                crate::android::open_url("https://github.com/RanPray/Androi");
            }
            Action::ImportIpa => {
                self.ipa_to = None;
                match firmware::ALL.iter().filter(|f| f.prepared()).count() {
                    0 if cfg!(target_os = "android") => { self.toast("Prepare iOS first, under Firmware"); return; }
                    0 | 1 => self.ipa_to = firmware::ALL.iter().find(|f| f.prepared()),
                    _ => return self.ask(Confirm::Pick(Pick::Ipa)),
                }
                #[cfg(target_os = "android")]
                crate::android::pick_ipa();
            }
            Action::Wallpapers => {
                if let Some(h) = self.hits.iter().find(|h| h.a == a) { self.grown = [h.x, h.y, h.w, h.h]; }
                self.root_from = self.screen;
                self.scroll[PAGE_WALLPAPERS].y = 0.0;
                self.nav(Screen::Wallpapers, self.tab, Nav::Grow);
                crate::gallery::open();
            }
            Action::ImportWallpaper if !crate::ios::prepared() => self.toast("Prepare iOS first, under Firmware"),
            Action::ImportWallpaper => {
                #[cfg(target_os = "android")]
                crate::android::pick_ipa();
            }
            Action::SearchAll => { self.words.clear(); crate::gallery::open(); }
            Action::Search => {
                #[cfg(target_os = "android")]
                crate::android::search(&self.words);
            }
            Action::Wallpaper(id) => match crate::gallery::step(id) {
                crate::gallery::Step::Get => if let Some(i) = crate::gallery::found("").iter().find(|i| i.id == id) { crate::gallery::download(i); },
                crate::gallery::Step::Getting(_) => {}
                crate::gallery::Step::Ready if !crate::ios::prepared() => self.toast("Prepare iOS first, under Firmware"),
                crate::gallery::Step::Ready => crate::gallery::apply(id, crate::ios::root()),
                crate::gallery::Step::Applied => crate::gallery::forget(),
            },
            Action::Sileo => {
                if !crate::ios::prepared() && cfg!(target_os = "android") { self.toast("Prepare iOS first, under Firmware"); return; }
                if crate::sileo::step().is_none() { self.ask(if crate::sileo::on() { Confirm::RemoveSileo } else { Confirm::InstallSileo }); }
            }
            // Android tells the name only to apps that may know where the phone is.
            Action::WifiName => if wifi_named() { self.toast("iOS shows your Wi-Fi's own name"); } else {
                self.toast("Android gives the name with the location permission");
                #[cfg(target_os = "android")]
                crate::android::ask_wifi_name();
            },
            Action::DeleteFirmware => self.ask(Confirm::RemoveFirmware),
            Action::DeleteIos if crate::ios::running() || crate::ios::busy() => self.toast("Stop iOS first"),
            Action::DeleteIos => self.ask(Confirm::RemoveIos),
            Action::RemoveDriver => self.ask(Confirm::RemoveDriver),
            Action::RemovePasscode => self.ask(Confirm::RemovePasscode),
            Action::Renderer(cpu) => if cpu != crate::ios::cpu_chosen() {
                crate::ios::choose_cpu(cpu);
                self.toast_next(if cpu { "CPU renderer: slower, GPU is recommended." } else { "GPU renderer." });
            },
            Action::Refresh(hz) => if hz != crate::ios::refresh() {
                crate::ios::set_refresh(hz);
                self.toast_next(&format!("iOS at {hz} Hz{}.", match hz { 30 => ", for slow phones", 120 => ", for fast phones", _ => "" }));
            },
            Action::Pick(p) => self.ask(Confirm::Pick(p)),
            Action::Choose(p, n) => {
                self.act(Action::CloseDialog);
                if n == p.now() { return; }
                match p {
                    Pick::Firmware if crate::ios::running() || crate::ios::busy() => return self.toast("Stop iOS first"),
                    Pick::DisplayFit if crate::ios::running() || crate::ios::busy() => return self.toast("Stop iOS first"),
                    Pick::Firmware => return self.switch(&firmware::ALL[n]),
                    Pick::Ipa => {
                        self.ipa_to = Some(&firmware::ALL[n]);
                        #[cfg(target_os = "android")]
                        crate::android::pick_ipa();
                        return;
                    }
                    _ => {}
                }
                crate::ios::choose(p.file(), n);
                self.toast(if crate::ios::running() { "Saved, for the next start of iOS" } else { "Saved" });
            }
            Action::Smooth(n) => if n != crate::ios::smooth() {
                crate::ios::set_smooth(n);
                self.toast_next(if n == 0 { "Smooth frames off: touch answers fastest." } else { "Smoother on slow phones, but touch feels late." });
            },
            Action::DriverMode => {
                // Auto, System, Turnip, PanVK when bundled, then Imported once a driver was imported.
                let m = crate::ios::next_driver_mode(crate::ios::driver_mode());
                crate::ios::set_driver_mode(m);
                self.toast_next(&format!("Driver: {}.", crate::ios::DRIVER_MODES[m as usize]));
            }
            Action::ImportDriver => {
                #[cfg(target_os = "android")]
                crate::android::pick_driver(&crate::data_dir().join("driver").to_string_lossy());
            }
            Action::CloseDialog => { self.confirm = None; self.dlg.set(0.0); }
            Action::Yes => {
                let c = self.confirm.take();
                self.dlg.set(0.0);
                if let Some(c) = c { self.run(c); }
            }
            Action::ExpandBar => self.compact.target = 0.0,
            Action::Start => {
                if !crate::ios::prepared() && cfg!(target_os = "android") { self.toast("Prepare iOS first, under Firmware"); return; }
                // A Start from that alert is "Start anyway": ADB can lift the limit where no app can read it.
                if self.confirm.take() == Some(Confirm::Limit) { self.dlg.set(0.0); } else if self.device.limit { return self.ask(Confirm::Limit); }
                #[cfg(target_os = "android")]
                match crate::android::native_dir() {
                    Some(d) => crate::ios::boot(std::path::PathBuf::from(d).join("libandrok.so")),
                    None => { self.toast("androk is missing from this build"); return; }
                }
                self.boot_t = 0.0;
                #[cfg(target_os = "android")]
                crate::android::immersive(true, self.toggles[0]);
                self.nav(Screen::Boot, self.tab, Nav::Fade);
            }
            // Back to the app while iOS keeps running (settings, Share logs), as iDroid does.
            Action::Hide => {
                #[cfg(target_os = "android")]
                crate::android::immersive(false, false);
                self.nav(Screen::Main, self.tab, Nav::Fade);
            }
            Action::ClosePanel => if crate::ios::running() { self.act(Action::Resume) } else { self.nav(Screen::Main, 0, Nav::Fade) },
            #[cfg(target_os = "android")]
            Action::Resume if crate::ios_window::own() => crate::ios_window::open(self.toggles[0]),
            Action::Resume => {
                #[cfg(target_os = "android")]
                crate::android::immersive(true, self.toggles[0]);
                self.nav(Screen::Boot, self.tab, Nav::Fade);
            }
            Action::CloseBoot => {
                crate::ios::stop();
                #[cfg(target_os = "android")]
                crate::android::immersive(false, false);
                self.nav(Screen::Main, self.tab, Nav::Fade);
            }
            Action::Prepare => {
                #[cfg(target_os = "android")]
                {
                    let f = match &self.fw {
                        State::Downloaded => crate::android::firmware_path().and_then(|p| std::fs::File::open(p).ok()),
                        _ => std::fs::read_to_string(firmware::current().uri()).ok().and_then(|u| crate::android::open_uri(u.trim())),
                    };
                    match f {
                        Some(f) => crate::ios::prepare(f, crate::android::fetch),
                        None => self.toast("Cannot open the firmware file"),
                    }
                }
                #[cfg(not(target_os = "android"))]
                crate::ios::set(crate::ios::Phase::Preparing { step: crate::prep::Step::System, frac: 0.41, left: Some(272) });
            }
            Action::None => {}
        }
    }

    fn bar_full(&self) -> f32 { (self.w - 48.0).min(330.0) }
    fn bar_w(&self) -> f32 { let c = self.compact.x; self.bar_full() + (54.0 - self.bar_full()) * c }

    // ---------- Drawing ----------

    pub fn build(&mut self, d: &mut Draw) {
        self.hits.clear();
        wallpaper(d, self.w, self.h);
        let t = self.trans.x;
        let w = self.w;
        // Push: the new page travels the full width, the old one 30% (UIKit parallax) and fades.
        let (old_ox, old_a, new_ox, new_a) = match self.nav {
            Nav::Push => (-t * 0.3 * w, 1.0 - t, (1.0 - t) * w, 1.0),
            Nav::Pop => (t * w, 1.0, -(1.0 - t) * 0.3 * w, t),
            Nav::Fade => (0.0, 1.0 - t, 0.0, t),
            // The page grows out of its row and shrinks back into it: the old one goes first, then the new one comes.
            Nav::Grow => (0.0, 1.0 - 2.5 * t, 0.0, 2.5 * t - 1.5),
            Nav::Shrink => (0.0, 1.0 - 2.5 * t, 0.0, 2.0 * t),
        };
        let old_on_top = self.nav == Nav::Pop;
        if !old_on_top { self.draw_prev(d, old_ox, old_a); }
        if matches!(self.nav, Nav::Grow | Nav::Shrink) && t < 1.0 {
            let k = if self.nav == Nav::Grow { t } else { 1.0 - t }.clamp(0.0, 1.0);
            let [x, y, rw, rh] = self.grown;
            let to = |a: f32, b: f32| a + (b - a) * k;
            // Clear at the end, where the page itself has taken over.
            let a = if self.nav == Nav::Grow { (4.0 * (1.0 - t)).min(1.0) } else { (3.0 * k).min(1.0) };
            d.rect(Layer::Scene, to(x, 0.0), to(y, 0.0), to(rw, w), to(rh, self.h), 26.0, rgba(0x1C1C1E, a));
        }
        d.ox = new_ox;
        d.alpha = new_a.clamp(0.0, 1.0);
        self.draw_page(d);
        if old_on_top { self.draw_prev(d, old_ox, old_a); }
        d.ox = 0.0;
        d.alpha = 1.0;
        d.top_alpha = 1.0 - 0.7 * self.dlg.value().clamp(0.0, 1.0);
        if self.screen == Screen::Main { self.tab_bar(d); }
        d.top_alpha = 1.0;
        if self.dlg.value() > 0.005 || self.confirm.is_some() { self.dialog(d); }
        if let Some((msg, t)) = self.toast.clone() {
            let a = (t / 0.25).min(1.0);
            let lines = d.wrap(14.0, FontW::Bold, &msg, self.w - 84.0);
            let w = lines.iter().map(|l| d.measure(14.0, FontW::Bold, l)).fold(0.0, f32::max) + 36.0;
            let h = 22.0 + 20.0 * lines.len() as f32;
            let y = self.h - self.bottom - if self.screen == Screen::Main { 90.0 } else { 62.0 } - h;
            d.glass_top((self.w - w) / 2.0, y, w, h, 21.0, GlassStyle::tinted(0x1C1C1E, 0.6 * a));
            for (i, l) in lines.iter().enumerate() { d.text_center(Layer::Top, self.w / 2.0, y + 12.0 + 20.0 * i as f32, 14.0, FontW::Bold, rgba(INK, a), l); }
        }
    }

    fn draw_page(&mut self, d: &mut Draw) {
        match self.screen {
            Screen::Setup(n) => self.setup(d, n),
            Screen::Main => match self.tab { 0 => self.home(d), 1 => self.device_tab(d), _ => self.settings(d) },
            Screen::Boot => self.boot(d),
            Screen::Panel => self.panel(d),
            Screen::Root => self.root(d),
            Screen::Language => self.language(d),
            Screen::Wallpapers => self.wallpapers(d),
            Screen::Navigation => self.navigation(d),
        }
    }

    /// The launcher's "Settings": its own page, iOS kept running behind it.
    pub fn open_panel(&mut self) {
        #[cfg(target_os = "android")]
        if self.screen == Screen::Boot { crate::android::immersive(false, false); }
        self.scroll[PAGE_PANEL].y = 0.0;
        self.nav(Screen::Panel, self.tab, Nav::Fade);
    }

    fn panel(&mut self, d: &mut Draw) {
        let sy = self.scroll[PAGE_PANEL].y;
        let (x, w) = (16.0, self.w - 32.0);
        let mut y = self.top + 14.0 - sy;
        d.logo(Layer::Scene, 24.0, y + 2.0, 22.0);
        d.text(Layer::Scene, 54.0, y + 3.0, 15.0, FontW::Bold, rgba(MUTED, 1.0), "Androi");
        let a = Action::ClosePanel;
        let dw = d.measure(16.0, FontW::Bold, "Done") + 32.0;
        pill(d, self.w - 16.0 - dw, y - 6.0, dw, 38.0, 19.0, 0x2C2C2E, self.pressed(a));
        d.text(Layer::Over, self.w - 16.0 - dw + 16.0, y + 3.0, 16.0, FontW::Bold, rgba(GREEN, 1.0), "Done");
        self.hit(self.w - 16.0 - dw, y - 6.0, dw, 38.0, a);
        y += 40.0;
        d.text(Layer::Scene, 24.0, y, 34.0, FontW::Black, rgba(INK, 1.0), "Settings");
        y += 62.0;
        // What runs now, and the way back to it.
        let run = crate::ios::running();
        let h = 168.0;
        self.card(d, x, y, w, h);
        d.rect(Layer::Over, x + 20.0, y + 27.0, 10.0, 10.0, 5.0, rgba(if run { GREEN } else { MUTED }, 1.0));
        d.text(Layer::Over, x + 40.0, y + 20.0, 19.0, FontW::Bold, rgba(INK, 1.0), if run { "iOS is running" } else { "iOS is off" });
        let gpu = if crate::ios::cpu_chosen() { "CPU".into() } else { crate::ios::driver().map_or_else(|| tr("phone driver").into_owned(), |d| d.0) };
        d.text(Layer::Over, x + 20.0, y + 52.0, 14.0, FontW::Medium, rgba(MUTED, 1.0), &format!("{} · {} · GPU: {gpu}", firmware::current().device, firmware::current().name()));
        let by = y + 96.0;
        let buttons: Vec<(Action, &str, u32)> = if run { vec![(Action::Resume, "Return to iOS", INK), (Action::CloseBoot, "Stop iOS", RED)] } else { vec![(Action::Start, "Start iOS", INK)] };
        let bw = (w - 40.0 - 12.0 * (buttons.len() as f32 - 1.0)) / buttons.len() as f32;
        for (i, (a, t, c)) in buttons.into_iter().enumerate() {
            let bx = x + 20.0 + i as f32 * (bw + 12.0);
            pill(d, bx, by, bw, 52.0, 26.0, 0x2C2C2E, self.pressed(a));
            d.fit_center(Layer::Over, bx + bw / 2.0, by + 16.0, 16.0, FontW::Bold, rgba(c, 1.0), t, bw - 20.0);
            self.hit(bx, by, bw, 52.0, a);
        }
        y += h + 26.0;
        y = self.group(d, x, y, w, "APPS", &[Row::Value("package-plus", "Import IPA", String::new(), Action::ImportIpa)]);
        let gpu = self.gpu_rows();
        y = self.group(d, x, y, w, "GPU", &gpu);
        let toggles = self.display_rows();
        y = self.group(d, x, y, w, "DISPLAY", &toggles);
        let root = self.root_row();
        y = self.group(d, x, y, w, "PERFORMANCE", &root);
        let sileo = self.sileo_rows();
        y = self.group(d, x, y, w, "SILEO", &sileo);
        y = self.group(d, x, y, w, "HELP", &[
            Row::Value("scroll-text", "Share logs", String::new(), Action::ShareLogs),
            Row::Value("download", "Check for updates", crate::VERSION.into(), Action::CheckUpdate),
            Row::Value("github", "Source code", "GitHub".into(), Action::Source),
        ]);
        d.text_center(Layer::Scene, self.w / 2.0, y + 4.0, 12.5, FontW::Medium, rgba(MUTED, 0.85), &format!("Androi {} · build {} · GPL-3.0", crate::VERSION, crate::build()));
        self.end_page(PAGE_PANEL, y + 30.0 + sy);
    }

    /// The page being left, drawn without taking taps.
    fn draw_prev(&mut self, d: &mut Draw, ox: f32, a: f32) {
        let Some((s, t)) = self.prev else { return };
        if a <= 0.005 && ox.abs() >= self.w { return; }
        let (cs, ct, n) = (self.screen, self.tab, self.hits.len());
        self.screen = s;
        self.tab = t;
        d.ox = ox;
        d.alpha = a.clamp(0.0, 1.0);
        self.draw_page(d);
        self.screen = cs;
        self.tab = ct;
        self.hits.truncate(n);
    }

    fn hit(&mut self, x: f32, y: f32, w: f32, h: f32, a: Action) { self.hits.push(Hit { x, y, w, h, a }); }

    /// How far `a` is pressed in (0..1); springs back after release.
    fn pressed(&self, a: Action) -> f32 { if a != Action::None && self.pressed_a == a { self.press.x.max(0.0) } else { 0.0 } }

    /// Glass card with a soft shadow under it.
    fn card(&self, d: &mut Draw, x: f32, y: f32, w: f32, h: f32) {
        d.rect(Layer::Under, x, y, w, h, 26.0, rgba(0x1C1C1E, 1.0));
    }

    fn button(&mut self, d: &mut Draw, x: f32, y: f32, w: f32, label: &str, icon: Option<&'static str>, kind: u8, a: Action) {
        // kind 0 primary (green), 1 secondary glass, 2 disabled, 3 danger
        let h = 52.0;
        let p = if kind != 2 { self.pressed(a) } else { 0.0 };
        if kind != 2 { self.hit(x, y, w, h, a); }
        // Pressed glass grows, like iOS 27 (it springs back with a small bounce).
        let k = press_scale(w, h, p);
        let (x, y, w, h) = (x - w * (k - 1.0) / 2.0, y - h * (k - 1.0) / 2.0, w * k, h * k);
        let p = p.clamp(0.0, 1.0);
        let fill = match kind { 0 => GREEN, _ => 0x2C2C2E };
        d.rect(Layer::Under, x, y, w, h, h / 2.0, mix(rgba(fill, 1.0), rgba(0x000000, 1.0), 0.18 * p));
        let c = match kind { 2 => rgba(INK, 0.38), 0 => rgba(0x000000, 1.0), 3 => rgba(RED, 1.0), _ => rgba(INK, 1.0) };
        match icon {
            Some(i) => d.labelled(x + w / 2.0, y + (h - 21.0) / 2.0, w, 17.0, i, 20.0, c, label),
            None => d.fit_center(Layer::Over, x + w / 2.0, y + (h - 22.0) / 2.0, 17.0, FontW::Bold, c, label, w - 24.0),
        }
    }

    fn title(&mut self, d: &mut Draw, y: f32, t: &str, sub: &str) -> f32 {
        let th = d.para(Layer::Scene, 24.0, y, 32.0, FontW::Black, rgba(INK, 1.0), t, self.w - 48.0);
        let y = y + th - 44.0; // extra title lines push the subtitle down
        let h = d.para(Layer::Scene, 24.0, y + 46.0, 15.0, FontW::Medium, rgba(MUTED, 1.0), sub, self.w - 48.0);
        y + 46.0 + h + 18.0
    }

    // ----- Setup -----

    fn setup(&mut self, d: &mut Draw, step: u8) {
        let sy = self.scroll[PAGE_SETUP].y;
        let y0 = self.top + 18.0 - sy;
        // Step indicator.
        let label = format!("Step {} of 4", step + 1);
        d.text(Layer::Scene, 24.0, y0, 13.0, FontW::Bold, rgba(MUTED, 1.0), &label);
        for i in 0..4 {
            let on = i <= step as usize;
            d.rect(Layer::Scene, self.w - 24.0 - 4.0 * 26.0 + i as f32 * 26.0, y0 + 5.0, 20.0, 5.0, 2.5, rgba(if on { GREEN } else { 0xFFFFFF }, if on { 1.0 } else { 0.18 }));
        }
        let y = y0 + 34.0;
        let x = 16.0;
        let w = self.w - 32.0;
        let end = match step {
            0 => self.setup_welcome(d, y, x, w),
            1 => self.setup_device(d, y, x, w),
            2 => self.setup_background(d, y, x, w),
            _ => self.setup_firmware(d, y, x, w),
        };
        let btn_y = self.h - self.bottom - 16.0 - 52.0;
        self.scroll[PAGE_SETUP].max = (end + sy - (btn_y - 20.0)).max(0.0);
        // Bottom buttons, fixed.
        let ready = self.device.verdict() != Level::Fail;
        match step {
            0 => self.button(d, 16.0, btn_y, w, "Get started", None, 0, Action::Next),
            1 => {
                let half = (w - 12.0) / 2.0;
                self.button(d, 16.0, btn_y, half, "Check again", Some("refresh-cw"), 1, Action::Recheck);
                self.button(d, 28.0 + half, btn_y, half, "Continue", None, if ready { 0 } else { 2 }, Action::Next);
            }
            2 => self.button(d, 16.0, btn_y, w, "Continue", None, 0, Action::Next),
            _ => self.button(d, 16.0, btn_y, w, if self.fw.ready() { "Finish" } else { "Finish later" }, None, if self.fw.ready() { 0 } else { 1 }, Action::Finish),
        }
    }

    fn setup_welcome(&mut self, d: &mut Draw, y: f32, x: f32, w: f32) -> f32 {
        let cx = self.w / 2.0;
        d.logo(Layer::Scene, cx - 60.0, y + 20.0, 120.0);
        d.text_center(Layer::Scene, cx, y + 160.0, 40.0, FontW::Black, rgba(INK, 1.0), "Androi");
        d.text_center(Layer::Scene, cx, y + 214.0, 17.0, FontW::Medium, rgba(MUTED, 1.0), "iOS on your Android phone.");
        d.text_center(Layer::Scene, cx, y + 238.0, 17.0, FontW::Medium, rgba(MUTED, 1.0), "No root. No flashing.");
        let cy = y + 290.0;
        let rows: [(&'static str, &str, &str); 3] = [
            ("smartphone", "Unmodified iOS", "Starting with iOS 18.7.2 for iPhone XR"),
            ("shield-check", "Your phone stays as it is", "No root, no unlocked bootloader, no flashing"),
            ("download", "Firmware from Apple", "Downloaded straight from Apple's servers"),
        ];
        let h = rows.len() as f32 * 68.0 + 12.0;
        self.card(d, x, cy, w, h);
        for (i, (ic, t, s)) in rows.iter().enumerate() {
            let ry = cy + 12.0 + i as f32 * 68.0;
            d.rect(Layer::Over, x + 16.0, ry + 8.0, 40.0, 40.0, 12.0, rgba(0xFFFFFF, 0.10));
            d.icon(Layer::Over, ic, x + 26.0, ry + 18.0, 20.0, rgba(GREEN, 1.0));
            d.fit(Layer::Over, x + 70.0, ry + 8.0, 16.0, FontW::Bold, rgba(INK, 1.0), t, w - 86.0);
            d.fit(Layer::Over, x + 70.0, ry + 30.0, 13.0, FontW::Medium, rgba(MUTED, 1.0), s, w - 86.0);
        }
        let ny = cy + h + 16.0;
        let nh = d.para(Layer::Scene, x + 8.0, ny, 12.0, FontW::Medium, rgba(MUTED, 0.8),
            "iOS is Apple's software. By downloading it you agree to use it under Apple's license. Androi contains no Apple code.", w - 16.0);
        ny + nh
    }

    fn check_list(&mut self, d: &mut Draw, y: f32, x: f32, w: f32) -> f32 {
        let rows = self.device.rows();
        let row_h = 70.0;
        let h = rows.len() as f32 * row_h + 8.0;
        self.card(d, x, y, w, h);
        for (i, r) in rows.iter().enumerate() {
            let ry = y + 4.0 + i as f32 * row_h;
            let (c, ic) = match r.level { Level::Ok => (GREEN, "circle-check"), Level::Warn => (AMBER, "circle-alert"), Level::Fail => (RED, "circle-x") };
            d.rect(Layer::Over, x + 16.0, ry + 15.0, 40.0, 40.0, 12.0, rgba(0xFFFFFF, 0.10));
            d.icon(Layer::Over, r.icon, x + 26.0, ry + 25.0, 20.0, rgba(INK, 0.92));
            d.text(Layer::Over, x + 70.0, ry + 14.0, 16.0, FontW::Bold, rgba(INK, 1.0), r.title);
            let vw = d.measure(15.0, FontW::Medium, &r.value).min(w * 0.45);
            d.text(Layer::Over, x + w - 50.0 - vw, ry + 15.0, 15.0, FontW::Medium, rgba(MUTED, 1.0), &r.value);
            d.icon(Layer::Over, ic, x + w - 38.0, ry + 15.0, 22.0, rgba(c, 1.0));
            d.fit(Layer::Over, x + 70.0, ry + 38.0, 12.5, FontW::Medium, rgba(c, 0.95), r.note, w - 84.0);
            if i + 1 < rows.len() { d.rect(Layer::Over, x + 70.0, ry + row_h - 0.5, w - 86.0, 1.0, 0.0, rgba(0xFFFFFF, 0.08)); }
        }
        let vy = y + h + 14.0;
        let (c, t) = match self.device.verdict() {
            Level::Ok => (GREEN, "This phone can run Androi."),
            Level::Warn => (AMBER, "This phone can run Androi, with the limits above."),
            Level::Fail => (RED, "This phone cannot run Androi."),
        };
        verdict(d, x, vy, c, t);
        vy + 24.0
    }

    fn setup_device(&mut self, d: &mut Draw, y: f32, x: f32, w: f32) -> f32 {
        let y = self.title(d, y, "Check your phone", "iOS needs an arm64 CPU, at least 4 GB of RAM and 50 GB of free storage.");
        self.check_list(d, y, x, w)
    }

    fn setup_background(&mut self, d: &mut Draw, y: f32, x: f32, w: f32) -> f32 {
        let y = self.title(d, y, "Allow background processes", "iOS runs as many processes. Android 12 and later stop apps that start too many, so lift that limit once.");
        let (c, t) = if self.device.limit { (AMBER, "Not lifted yet: Android would stop iOS.") } else { (GREEN, "Done: Android lets iOS run.") };
        verdict(d, x, y, c, t);
        let y = y + 32.0;
        // Android 14+: a switch in Developer options, which a phone hides until its build number is tapped.
        let steps = ["1. In About phone, tap the build number 7 times. On Xiaomi phones: OS version.",
            "2. In Developer options, turn on \"Disable child process restrictions\"."];
        let mut h1 = 38.0;
        for s in steps { h1 += d.wrap(15.0, FontW::Medium, s, w - 36.0).len() as f32 * 15.0 * 1.38 + 8.0; }
        self.card(d, x, y, w, h1 + 64.0);
        d.text(Layer::Over, x + 18.0, y + 16.0, 13.0, FontW::Bold, rgba(GREEN, 1.0), "ANDROID 14+");
        let mut sy = y + 38.0;
        for s in steps { sy += d.para(Layer::Over, x + 18.0, sy, 15.0, FontW::Medium, rgba(INK, 0.95), s, w - 36.0) + 8.0; }
        let half = (w - 48.0) / 2.0;
        self.small_button(d, x + 18.0, y + h1 + 6.0, half, "About", "smartphone", Action::AboutPhone);
        self.small_button(d, x + 30.0 + half, y + h1 + 6.0, half, "Options", "settings", Action::DevOptions);
        let h1 = h1 + 64.0;
        // Android 12-13: ADB.
        let y2 = y + h1 + 14.0;
        let h2 = 234.0;
        self.card(d, x, y2, w, h2);
        d.text(Layer::Over, x + 18.0, y2 + 16.0, 13.0, FontW::Bold, rgba(AMBER, 1.0), "ANDROID 12-13 · ADB");
        d.rect(Layer::Over, x + 14.0, y2 + 40.0, w - 28.0, 130.0, 14.0, rgba(0x000000, 0.35));
        for (i, l) in ADB.lines().enumerate() {
            let lines = d.wrap(11.5, FontW::Medium, l, w - 52.0);
            for (k, ln) in lines.iter().enumerate() {
                d.text(Layer::Over, x + 26.0, y2 + 50.0 + i as f32 * 38.0 + k as f32 * 15.0, 11.5, FontW::Medium, rgba(0xC9F7DC, 1.0), ln);
            }
        }
        let share = Action::ShareAdb;
        let p = self.pressed(share);
        pill(d, x + 18.0, y2 + 180.0, w - 36.0, 42.0, 21.0, 0x2C2C2E, p);
        d.labelled(x + w / 2.0, y2 + 191.5, w - 36.0, 15.0, "share-2", 18.0, rgba(INK, 1.0), "Share commands");
        self.hit(x + 18.0, y2 + 180.0, w - 36.0, 42.0, share);
        let ny = y2 + h2 + 14.0;
        let nh = d.para(Layer::Scene, x + 8.0, ny, 12.5, FontW::Medium, rgba(MUTED, 0.9),
            "Some phones (Xiaomi, OPPO, vivo, Huawei) also need Androi allowed to run in the background in their app settings.", w - 16.0);
        ny + nh
    }

    /// Firmware card: what it is, its state and the download/import buttons. Returns the bottom.
    fn firmware_card(&mut self, d: &mut Draw, y: f32, x: f32, w: f32) -> f32 {
        let st = self.fw.clone();
        let fw = firmware::current();
        let h = 250.0;
        self.card(d, x, y, w, h);
        d.logo(Layer::Over, x + 18.0, y + 18.0, 52.0);
        d.text(Layer::Over, x + 84.0, y + 18.0, 22.0, FontW::Black, rgba(INK, 1.0), &fw.name());
        if firmware::present().iter().any(|f| f.key() != fw.key()) {
            let a = Action::Pick(Pick::Firmware);
            let bw = d.measure(14.0, FontW::Bold, &tr("Change")) + 28.0;
            pill(d, x + w - 18.0 - bw, y + 18.0, bw, 34.0, 17.0, 0x2C2C2E, self.pressed(a));
            d.text_center(Layer::Over, x + w - 18.0 - bw / 2.0, y + 26.0, 14.0, FontW::Bold, rgba(INK, 1.0), "Change");
            self.hit(x + w - 24.0 - bw, y + 12.0, bw + 12.0, 46.0, a);
        }
        let bw = d.measure(12.0, FontW::Bold, fw.build) + 16.0;
        d.rect(Layer::Over, x + 84.0, y + 48.0, bw, 22.0, 11.0, rgba(GREEN, 0.18));
        d.text(Layer::Over, x + 92.0, y + 52.0, 12.0, FontW::Bold, rgba(GREEN, 1.0), fw.build);
        d.text(Layer::Over, x + 92.0 + bw, y + 52.0, 13.0, FontW::Medium, rgba(MUTED, 1.0), &format!("{} · {}", fw.device, fw.identifier));
        let info = [("Size", firmware::gb(fw.size)), ("Source", "updates.cdn-apple.com".to_string())];
        for (i, (k, v)) in info.iter().enumerate() {
            let ry = y + 86.0 + i as f32 * 24.0;
            d.text(Layer::Over, x + 18.0, ry, 14.0, FontW::Medium, rgba(MUTED, 1.0), k);
            let vw = d.measure(14.0, FontW::Bold, v);
            d.text(Layer::Over, x + w - 18.0 - vw, ry, 14.0, FontW::Bold, rgba(INK, 1.0), v);
        }
        let sy = y + 142.0;
        d.rect(Layer::Over, x + 18.0, sy - 6.0, w - 36.0, 1.0, 0.0, rgba(0xFFFFFF, 0.08));
        let half = (w - 48.0) / 2.0;
        match &st {
            State::Downloading { done, paused, waiting } => {
                let k = self.prog.clamp(0.0, 1.0);
                let shown = (k as f64 * fw.size as f64) as u64;
                let of = format!("{} of {}", firmware::gb(shown.min(*done)), firmware::gb(fw.size));
                let label = if *paused { format!("Stopped · {of}") } else if *waiting { "Waiting for the network".to_string() } else { format!("Downloading · {of}") };
                d.fit(Layer::Over, x + 18.0, sy + 6.0, 14.0, FontW::Bold, rgba(INK, 1.0), &label, w - 86.0);
                let pct = format!("{:.0}%", k * 100.0);
                let pw = d.measure(14.0, FontW::Bold, &pct);
                d.text(Layer::Over, x + w - 18.0 - pw, sy + 6.0, 14.0, FontW::Bold, rgba(GREEN, 1.0), &pct);
                d.rect(Layer::Over, x + 18.0, sy + 32.0, w - 36.0, 6.0, 3.0, rgba(0xFFFFFF, 0.12));
                d.rect(Layer::Over, x + 18.0, sy + 32.0, ((w - 36.0) * k).max(6.0), 6.0, 3.0, rgba(GREEN, 1.0));
                let (go, icon, a) = if *paused { ("Resume", "play", Action::Download) } else { ("Stop", "pause", Action::PauseDownload) };
                self.small_button(d, x + 18.0, sy + 50.0, half, go, icon, a);
                self.small_button(d, x + 30.0 + half, sy + 50.0, half, "Cancel", "x", Action::CancelDownload);
            }
            State::Downloaded | State::Imported { ok: true, .. } => {
                let phase = crate::ios::status().phase.clone();
                match phase {
                    Phase::Preparing { step, frac: k, left } => {
                        let bar_w = w - 36.0;
                        d.rect(Layer::Over, x + 18.0, sy + 32.0, bar_w, 6.0, 3.0, rgba(0xFFFFFF, 0.12));
                        let (label_w, bar_x, fill_w, hint) = if step == crate::prep::Step::Ramdisk {
                            // The overall percentage barely moves here, and opening the image has no progress estimate.
                            let segment = bar_w * 0.24;
                            let position = 0.5 - 0.5 * (self.time * std::f32::consts::PI).cos();
                            (bar_w, (bar_w - segment) * position, segment, tr("Keep Androi open.").into_owned())
                        } else {
                            let pct = format!("{:.0}%", k * 100.0);
                            let pw = d.measure(14.0, FontW::Bold, &pct);
                            d.text(Layer::Over, x + w - 18.0 - pw, sy + 6.0, 14.0, FontW::Bold, rgba(VIOLET_LIGHT, 1.0), &pct);
                            (w - 86.0, 0.0, (bar_w * k).max(6.0), format!("{} {}", tr(&time_left(left)), tr("Keep Androi open.")))
                        };
                        d.fit(Layer::Over, x + 18.0, sy + 6.0, 14.0, FontW::Bold, rgba(INK, 1.0), step_label(step), label_w);
                        d.rect(Layer::Over, x + 18.0 + bar_x, sy + 32.0, fill_w, 6.0, 3.0, rgba(VIOLET_LIGHT, 1.0));
                        d.fit(Layer::Over, x + 18.0, sy + 54.0, 12.5, FontW::Medium, rgba(MUTED, 1.0), &hint, bar_w);
                    }
                    _ if crate::ios::prepared() => {
                        d.icon(Layer::Over, "circle-check", x + 18.0, sy + 4.0, 20.0, rgba(GREEN, 1.0));
                        d.text(Layer::Over, x + 46.0, sy + 6.0, 14.0, FontW::Bold, rgba(INK, 1.0), "iOS is prepared");
                        d.text(Layer::Over, x + 46.0, sy + 28.0, 12.5, FontW::Medium, rgba(MUTED, 1.0), "Unpacked and ready for androk.");
                        self.small_button(d, x + 18.0, sy + 50.0, half, "Import IPSW", "file-up", Action::Import);
                        self.small_button(d, x + 30.0 + half, sy + 50.0, half, "Remove", "trash-2", Action::DeleteFirmware);
                    }
                    _ => {
                        let (icon, c, t) = match &phase {
                            Phase::Failed(_) => ("circle-x", RED, "Preparing failed. Try again.".to_string()),
                            _ => ("circle-check", GREEN, match &st { State::Imported { name, .. } => format!("Imported: {name}"), _ => "Downloaded from Apple".to_string() }),
                        };
                        d.icon(Layer::Over, icon, x + 18.0, sy + 4.0, 20.0, rgba(c, 1.0));
                        d.fit(Layer::Over, x + 46.0, sy + 6.0, 14.0, FontW::Bold, rgba(INK, 1.0), &t, w - 64.0);
                        let pa = Action::Prepare;
                        let p = self.pressed(pa);
                        pill(d, x + 18.0, sy + 34.0, half, 46.0, 23.0, GREEN, p);
                        d.labelled(x + 18.0 + half / 2.0, sy + 47.5, half, 15.0, "package", 18.0, rgba(0x06140C, 1.0), "Prepare iOS");
                        self.hit(x + 18.0, sy + 34.0, half, 46.0, pa);
                        self.small_button(d, x + 30.0 + half, sy + 36.0, half, "Remove", "trash-2", Action::DeleteFirmware);
                    }
                }
            }
            _ => {
                let note = match &st {
                    State::Failed => ("The download failed. Try again.", RED),
                    State::Imported { ok: false, .. } => ("That file is not this IPSW. Pick the right one.", AMBER),
                    _ => ("Download it, or import the .ipsw if you have it.", MUTED),
                };
                d.fit(Layer::Over, x + 18.0, sy + 6.0, 13.5, FontW::Medium, rgba(note.1, 1.0), note.0, w - 36.0);
                let dl = Action::Download;
                let p = self.pressed(dl);
                pill(d, x + 18.0, sy + 34.0, half, 46.0, 23.0, GREEN, p);
                d.labelled(x + 18.0 + half / 2.0, sy + 47.5, half, 15.0, "download", 18.0, rgba(0x06140C, 1.0), "Download");
                self.hit(x + 18.0, sy + 34.0, half, 46.0, dl);
                let im = Action::Import;
                let p = self.pressed(im);
                let ix = x + 30.0 + half;
                pill(d, ix, sy + 34.0, half, 46.0, 23.0, 0x2C2C2E, p);
                d.labelled(ix + half / 2.0, sy + 47.5, half, 15.0, "file-up", 18.0, rgba(INK, 1.0), "Import IPSW");
                self.hit(ix, sy + 34.0, half, 46.0, im);
            }
        }
        y + h
    }

    fn small_button(&mut self, d: &mut Draw, x: f32, y: f32, w: f32, label: &str, icon: &'static str, a: Action) {
        self.hit(x, y, w, 42.0, a);
        let p = self.pressed(a);
        let k = press_scale(w, 42.0, p);
        let (x, y, w) = (x - w * (k - 1.0) / 2.0, y - 42.0 * (k - 1.0) / 2.0, w * k);
        let p = p.clamp(0.0, 1.0);
        pill(d, x, y, w, 42.0, 21.0, 0x2C2C2E, p);
        d.labelled(x + w / 2.0, y + 12.0, w, 15.0, icon, 18.0, rgba(INK, 1.0), label);
    }

    /// The iOS versions that are not installed, each with its own way in, under the current one's card. Returns the bottom.
    fn other_firmwares(&mut self, d: &mut Draw, mut y: f32, x: f32, w: f32) -> f32 {
        for n in firmware::others() {
            let fw = &firmware::ALL[n];
            y += 12.0;
            let h = 158.0;
            self.card(d, x, y, w, h);
            d.logo(Layer::Over, x + 18.0, y + 16.0, 40.0);
            d.text(Layer::Over, x + 72.0, y + 14.0, 19.0, FontW::Black, rgba(INK, 1.0), &fw.name());
            d.text(Layer::Over, x + 72.0, y + 39.0, 13.0, FontW::Medium, rgba(MUTED, 1.0), &format!("{} · {}", fw.device, firmware::gb(fw.size)));
            d.fit(Layer::Over, x + 18.0, y + 70.0, 13.0, FontW::Medium, rgba(MUTED, 1.0), "Each iOS keeps its own apps and settings.", w - 36.0);
            let (icon, label) = match State::load(fw) {
                State::Downloading { .. } => ("play", "Resume"),
                s if s.ready() => ("package", "Prepare iOS"),
                _ => ("download", "Download"),
            };
            let half = (w - 48.0) / 2.0;
            let (get, by) = (Action::Get(n), y + 98.0);
            let p = self.pressed(get);
            pill(d, x + 18.0, by, half, 42.0, 21.0, GREEN, p);
            d.labelled(x + 18.0 + half / 2.0, by + 12.0, half, 15.0, icon, 18.0, rgba(0x06140C, 1.0), label);
            self.hit(x + 18.0, by, half, 42.0, get);
            self.small_button(d, x + 30.0 + half, by, half, "Import IPSW", "file-up", Action::Import);
            y += h;
        }
        y
    }

    fn setup_firmware(&mut self, d: &mut Draw, y: f32, x: f32, w: f32) -> f32 {
        let y = self.title(d, y, "iOS firmware", if firmware::current().duo() { "iPhone Duo · iOS 27.3" }
            else if firmware::current().ipad() { "iPadOS 18.7.13 for iPad (7th generation)." }
            else if firmware::current().build == "22H124" { "Androi runs the iOS 18.7.2 system of the iPhone XR. It is about 8.7 GB, so use Wi-Fi." }
            else { "Androi runs the iOS 27.3 system of the iPhone 18 Pro. It is about 14.1 GB, so use Wi-Fi." });
        let end = self.firmware_card(d, y, x, w);
        let end = self.other_firmwares(d, end, x, w);
        let nh = d.para(Layer::Scene, x + 8.0, end + 14.0, 12.5, FontW::Medium, rgba(MUTED, 0.9),
            "Leaving the app is fine: Android keeps downloading in the background and shows its progress in the notifications.", w - 16.0);
        end + 14.0 + nh
    }

    /// The boot screen, as iDroid does it: black, the logo plays its short story and holds, iOS's own
    /// boot logo never shows. Under it what is happening; at the end androk's output.
    fn boot(&mut self, d: &mut Draw) {
        let t = self.boot_t;
        let (w, h) = (self.w, self.h);
        d.rect(Layer::Scene, 0.0, 0.0, w, h, 0.0, rgba(0x000000, 1.0));
        if self.covered() { return; }
        let ease = |a: f32, b: f32| { let k = ((t - a) / (b - a)).clamp(0.0, 1.0); k * k * (3.0 - 2.0 * k) };
        // The story: the Android card comes in from the left, the iOS card from the right,
        // they settle into the icon and its screen lights up; then it breathes while it waits.
        let size = (w.min(h) * 0.34).min(150.0);
        let (lx, ly) = ((w - size) / 2.0, h * 0.40 - size / 2.0);
        let breath = 1.0 + 0.012 * (((t - 2.0).max(0.0)) * 2.2).sin();
        let s2 = size * breath;
        let (bx, by) = (lx - (s2 - size) / 2.0, ly - (s2 - size) / 2.0);
        let back = ease(0.25, 0.95);
        let front = ease(0.7, 1.4);
        let dots = ease(1.35, 1.75);
        d.icon(Layer::Scene, "logo-back", bx - (1.0 - back) * s2 * 0.5, by, s2, rgba(GREEN, back));
        d.icon(Layer::Scene, "logo-front", bx + (1.0 - front) * s2 * 0.5, by, s2, rgba(INK, front));
        d.icon(Layer::Scene, "logo-dots", bx + (1.0 - front) * s2 * 0.5, by, s2, rgba(0x000000, dots));
        d.icon(Layer::Scene, "logo-dots2", bx + (1.0 - front) * s2 * 0.5, by, s2, rgba(0x000000, 0.45 * dots));
        let told = ease(1.7, 2.3);
        if told <= 0.0 { return; }
        let st = crate::ios::status();
        let (phase, lines) = (st.phase.clone(), st.lines.clone());
        drop(st);
        // Killed from outside while Android still has its limit on processes.
        let by_android = phase == Phase::Ended(137) && self.device.limit;
        let title = match &phase {
            Phase::Booting | Phase::Idle if firmware::current().ipad() => "Starting iPadOS".to_string(),
            Phase::Booting | Phase::Idle => "Starting iOS".to_string(),
            Phase::Ended(0) => "androk finished".to_string(),
            Phase::Ended(_) if by_android => "Android stopped iOS".to_string(),
            Phase::Ended(c) => format!("androk stopped · exit code {c}"),
            Phase::Preparing { .. } => "Preparing iOS".to_string(),
            Phase::Failed(_) => "Preparing failed".to_string(),
        };
        let ty = ly + size + h * 0.07;
        d.text_center(Layer::Scene, w / 2.0, ty, 17.0, FontW::Bold, rgba(INK, 0.85 * told), &title);
        let ended = matches!(phase, Phase::Ended(_));
        if !ended {
            // A thin running bar, as on iOS's own boot; the log stays in Share logs.
            let (bw, by) = (120.0, ty + 36.0);
            d.rect(Layer::Scene, (w - bw) / 2.0, by, bw, 4.0, 2.0, rgba(INK, 0.15 * told));
            let seg = bw * 0.35;
            let k = (t * 0.6).fract();
            let sx = (w - bw) / 2.0 + (bw + seg) * k - seg;
            let (l, r) = (sx.max((w - bw) / 2.0), (sx + seg).min((w + bw) / 2.0));
            if r > l { d.rect(Layer::Scene, l, by, r - l, 4.0, 2.0, rgba(INK, 0.85 * told)); }
            let _ = &lines;
            if t > 25.0 && phase == Phase::Booting { d.text_center(Layer::Scene, w / 2.0, by + 24.0, 13.0, FontW::Medium, rgba(INK, 0.6 * ((t - 25.0) / 0.6).min(1.0)), "The first start takes a few minutes. Keep Androi open."); }
            return;
        }
        // The end: androk's output in a card, and the way back.
        let x = 16.0;
        let cw = w - 32.0;
        let cy = ty + 40.0;
        let shown: Vec<&String> = lines.iter().rev().take(if by_android { 0 } else { 10 }).collect();
        let mut ch = 24.0 + shown.len() as f32 * 18.0;
        if by_android {
            let why = "iOS runs more than 100 processes, and this phone lets an app run 32. Lift that limit once, then start iOS again. You do not need to prepare it again.";
            ch = 32.0 + d.wrap(15.0, FontW::Medium, why, cw - 36.0).len() as f32 * 15.0 * 1.38;
            d.para(Layer::Over, x + 18.0, cy + 16.0, 15.0, FontW::Medium, rgba(INK, 0.95), why, cw - 36.0);
            self.button(d, x, cy + ch + 14.0, cw, "Show how", None, 0, Action::LiftLimit);
        }
        self.card(d, x, cy, cw, ch);
        if by_android { ch += 66.0; }
        for (i, l) in shown.iter().rev().enumerate() {
            // A long path is a word of its own that hid what came after it: only its last part is of use here.
            let l: String = l.split(' ').map(|w| if w.starts_with('/') { w.trim_end_matches('/').rsplit('/').next().unwrap_or(w) } else { w }).collect::<Vec<_>>().join(" ");
            let ln = d.wrap(12.0, FontW::Medium, &l, cw - 32.0).into_iter().next().unwrap_or_default();
            d.text(Layer::Over, x + 16.0, cy + 12.0 + i as f32 * 18.0, 12.0, FontW::Medium, rgba(if l.starts_with('$') { GREEN } else { INK }, 0.9), &ln);
        }
        let by2 = (cy + ch + 18.0).min(h - self.bottom - 60.0);
        let half = (cw - 12.0) / 2.0;
        self.small_button(d, x, by2, half, "Back", "chevron-left", Action::CloseBoot);
        self.small_button(d, x + half + 12.0, by2, half, "Share logs", "share-2", Action::ShareLogs);
    }

    // ----- Main tabs -----

    fn home(&mut self, d: &mut Draw) {
        let sy = self.scroll[0].y;
        let x = 16.0;
        let w = self.w - 32.0;
        let mut y = self.top + 14.0 - sy;
        d.logo(Layer::Scene, 24.0, y + 4.0, 34.0);
        d.text(Layer::Scene, 68.0, y + 4.0, 30.0, FontW::Black, rgba(INK, 1.0), "Androi");
        y += 58.0;
        // Hero: the iOS system and the start button.
        let h = 248.0;
        self.card(d, x, y, w, h);
        let px = x + 20.0;
        // A small phone outline showing what will run.
        d.rect(Layer::Over, px, y + 20.0, 72.0, 140.0, 16.0, rgba(0x000000, 0.45));
        d.ring(Layer::Over, px, y + 20.0, 72.0, 140.0, 16.0, 1.5, rgba(0xFFFFFF, 0.35));
        d.rect(Layer::Over, px + 24.0, y + 26.0, 24.0, 6.0, 3.0, rgba(0xFFFFFF, 0.25));
        for i in 0..8 {
            let (cx, cy) = ((i % 4) as f32, (i / 4) as f32);
            d.rect(Layer::Over, px + 9.0 + cx * 14.5, y + 44.0 + cy * 15.0, 10.0, 10.0, 3.0, rgba(INK, if i % 3 == 0 { 0.9 } else { 0.35 }));
        }
        d.text(Layer::Over, px + 92.0, y + 24.0, 24.0, FontW::Black, rgba(INK, 1.0), &firmware::current().name());
        d.text(Layer::Over, px + 92.0, y + 56.0, 14.0, FontW::Medium, rgba(MUTED, 1.0), &format!("{} · {}", firmware::current().device, firmware::current().build));
        let (fc, ft) = if self.fw.ready() { (GREEN, "Firmware ready") } else if matches!(self.fw, State::Downloading { .. }) { (AMBER, "Downloading firmware") } else { (AMBER, "No firmware yet") };
        d.rect(Layer::Over, px + 92.0, y + 86.0, 8.0, 8.0, 4.0, rgba(fc, 1.0));
        d.text(Layer::Over, px + 106.0, y + 81.0, 14.0, FontW::Bold, rgba(fc, 1.0), ft);
        let ready = crate::ios::prepared();
        let (kc, kt) = if ready { (GREEN, "iOS prepared") } else { (MUTED, "Not prepared yet") };
        d.rect(Layer::Over, px + 92.0, y + 110.0, 8.0, 8.0, 4.0, rgba(kc, 1.0));
        d.text(Layer::Over, px + 106.0, y + 105.0, 14.0, FontW::Bold, rgba(kc, 1.0), kt);
        let by = y + 176.0;
        if crate::ios::running() {
            // iOS runs behind the app: go back to it, or stop it.
            let bw = (w - 52.0) / 2.0;
            for (i, (a, t)) in [(Action::Resume, "Return to iOS"), (Action::CloseBoot, "Stop iOS")].into_iter().enumerate() {
                let bx = x + 20.0 + i as f32 * (bw + 12.0);
                pill(d, bx, by, bw, 52.0, 26.0, 0x2C2C2E, self.pressed(a));
                d.fit_center(Layer::Over, bx + bw / 2.0, by + 16.0, 16.0, FontW::Bold, rgba(if i == 0 { INK } else { RED }, 1.0), t, bw - 20.0);
                self.hit(bx, by, bw, 52.0, a);
            }
        } else {
        let a = Action::Start;
        let p = self.pressed(a);
        pill(d, x + 20.0, by, w - 40.0, 52.0, 26.0, 0x2C2C2E, p);
        let ka = if ready { 1.0 } else { 0.45 };
        d.labelled(x + w / 2.0, by + 15.5, w - 40.0, 17.0, "play", 20.0, rgba(INK, ka), "Start iOS");
        self.hit(x + 20.0, by, w - 40.0, 52.0, a);
        }
        y += h + 26.0;
        d.text(Layer::Scene, 28.0, y, 13.0, FontW::Bold, rgba(MUTED, 1.0), "FIRMWARE");
        y = self.firmware_card(d, y + 24.0, x, w);
        y = self.other_firmwares(d, y, x, w) + 26.0;
        self.end_page(0, y + sy);
    }

    fn end_page(&mut self, page: usize, content_bottom: f32) {
        let visible = self.h - self.bottom - 110.0;
        self.scroll[page].max = (content_bottom - visible).max(0.0);
    }

    fn device_tab(&mut self, d: &mut Draw) {
        let sy = self.scroll[1].y;
        let y = self.title(d, self.top + 14.0 - sy, "Device", "What Androi needs, and what this phone has.");
        let x = 16.0;
        let w = self.w - 32.0;
        let end = self.check_list(d, y, x, w);
        self.small_button(d, x, end + 12.0, w, "Check again", "refresh-cw", Action::Recheck);
        let ny = end + 72.0;
        let nh = d.para(Layer::Scene, x + 8.0, ny, 12.5, FontW::Medium, rgba(MUTED, 0.9),
            "4 GB phones run in saver mode: a smaller iOS screen and fewer background daemons. Older chips without LSE atomics (ARMv8.0, such as Snapdragon 680 or Helio G37) cannot run iOS yet.", w - 16.0);
        self.end_page(1, ny + nh + sy);
    }

    fn settings(&mut self, d: &mut Draw) {
        let sy = self.scroll[2].y;
        let mut y = self.top + 14.0 - sy;
        d.text(Layer::Scene, 24.0, y, 34.0, FontW::Black, rgba(INK, 1.0), "Settings");
        y += 62.0;
        let x = 16.0;
        let w = self.w - 32.0;
        let serial = self.serial.clone();
        let mut ios = vec![
            Row::Value("smartphone", "Device", firmware::current().device.into(), Action::None),
            Row::Value("layers", "Version", format!("{} ({})", firmware::current().version, firmware::current().build), Action::None),
            Row::Value("package", "Serial number", serial, Action::Serial),
            Row::Value("package-plus", "Import IPA", String::new(), Action::ImportIpa),
            Row::Value("image", "Wallpapers", String::new(), Action::Wallpapers),
            Row::Value("wifi", "Wi-Fi name in iOS", if wifi_named() { "Real" } else { "Hidden" }.into(), Action::WifiName),
        ];
        if crate::ios::has_passcode() { ios.push(Row::Danger("trash-2", "Remove iOS passcode", Action::RemovePasscode)); }
        y = self.group(d, x, y, w, "iOS", &ios);
        let toggles = self.display_rows();
        y = self.group(d, x, y, w, "DISPLAY", &toggles);
        let root = self.root_row();
        y = self.group(d, x, y, w, "PERFORMANCE", &root);
        let gpu = self.gpu_rows();
        y = self.group(d, x, y, w, "GPU", &gpu);
        let sileo = self.sileo_rows();
        y = self.group(d, x, y, w, "SILEO", &sileo);
        let mut fw = vec![
            Row::Value("file-up", "Import IPSW", String::new(), Action::Import),
            Row::Danger("trash-2", "Remove firmware", Action::DeleteFirmware),
        ];
        if crate::ios::prepared() { fw.push(Row::Danger("trash-2", "Remove iOS", Action::DeleteIos)); }
        y = self.group(d, x, y, w, "FIRMWARE", &fw);
        y = self.group(d, x, y, w, "HELP", &[
            Row::Value("scroll-text", "Share logs", String::new(), Action::ShareLogs),
            Row::Value("download", "Check for updates", crate::VERSION.into(), Action::CheckUpdate),
            Row::Value("refresh-cw", "Run setup again", String::new(), Action::RedoSetup),
            Row::Value("github", "Source code", "GitHub".into(), Action::Source),
        ]);
        d.text_center(Layer::Scene, self.w / 2.0, y + 4.0, 12.5, FontW::Medium, rgba(MUTED, 0.85), &format!("Androi {} · build {} · GPL-3.0", crate::VERSION, crate::build()));
        self.end_page(2, y + 30.0 + sy);
    }

    fn display_rows(&self) -> Vec<Row> {
        let hz = crate::ios::refresh();
        let max_hz = crate::ios::max_refresh();
        let language = match crate::i18n::chosen() { Some(l) => LANGS[l].name.into(), None => format!("{} · {}", tr("Auto"), LANGS[crate::i18n::system()].name) };
        let mut rows = vec![Row::Value("languages", "Language", language, Action::Language), Row::Value("house", "Navigation", self.raise_name(crate::ios::raised()), Action::Navigation), Row::Choice("gauge", "Refresh rate", crate::ios::REFRESH.iter().filter(|&&h| h <= max_hz).map(|&h| (h.to_string(), h == hz, Action::Refresh(h))).collect())];
        for (ic, p) in [("smartphone", Pick::Size), ("monitor-smartphone", Pick::Quality), ("info", Pick::Island), ("smartphone", Pick::DisplayFit)] {
            let fw = firmware::current();
            let has_display_fit = fw.ipad() || fw.duo();
            if p == Pick::DisplayFit && !has_display_fit || p == Pick::Size && has_display_fit || p == Pick::Island && (has_display_fit || fw.island) { continue; }
            rows.push(Row::Value(ic, p.title(), p.value(), Action::Pick(p)));
        }
        // Only the GPU's frames are paced.
        if !crate::ios::cpu_chosen() {
            let n = crate::ios::smooth();
            rows.push(Row::Choice("layers", "Smooth frames", ["Off", "1", "2"].iter().zip(0..).map(|(l, i)| (l.to_string(), i == n, Action::Smooth(i))).collect()));
        }
        rows.extend(TOGGLES[..TWEAKS].iter().enumerate().skip(NAVIGATION).map(|(i, t)| Row::Toggle(t.1, t.2, self.toggles[i], Action::Toggle(i))));
        rows
    }

    /// The way back at the top of a page that Settings opened; returns where the page goes on.
    fn back_row(&mut self, d: &mut Draw, y: f32) -> f32 {
        let c = rgba(GREEN, 1.0 - 0.5 * self.pressed(Action::Back).clamp(0.0, 1.0));
        d.icon(Layer::Scene, "chevron-left", 14.0, y, 24.0, c);
        d.text(Layer::Scene, 38.0, y + 1.0, 17.0, FontW::Medium, c, "Settings");
        self.hit(8.0, y - 10.0, 120.0, 44.0, Action::Back);
        y + 34.0
    }

    fn language(&mut self, d: &mut Draw) {
        let sy = self.scroll[PAGE_LANGUAGE].y;
        let y = self.back_row(d, self.top + 14.0 - sy);
        let y = self.title(d, y, "Language", "For Androi, and for iOS from its next start.");
        let now = crate::i18n::chosen();
        let mut rows = vec![Row::Check("The phone's language", LANGS[crate::i18n::system()].name, now.is_none(), Action::SetLanguage(None))];
        rows.extend(LANGS.iter().enumerate().map(|(i, l)| Row::Check(l.name, if l.ios_only() { "iOS only" } else { "" }, now == Some(i), Action::SetLanguage(Some(i)))));
        let y = self.group(d, 16.0, y - 22.0, self.w - 32.0, "", &rows);
        self.end_page(PAGE_LANGUAGE, y + 30.0 + sy);
    }

    /// A choice of ios::RAISES in dp, as far as it goes on this phone.
    fn raise_dp(&self, n: usize) -> f32 { let k = crate::ios::density(); crate::ios::gap_for(n, (self.h * k) as u32) as f32 / k }
    fn raise_name(&self, n: usize) -> String {
        match n { 0 => tr("Off").into_owned(), 1 => format!("{} · {:.0} dp", tr("Auto"), self.raise_dp(1)), n => format!("{n} dp") }
    }

    /// Where iOS's home bar is and what Android's gestures do there, with a picture of it.
    fn navigation(&mut self, d: &mut Draw) {
        let sy = self.scroll[PAGE_NAVIGATION].y;
        let (x, w) = (16.0, self.w - 32.0);
        let y = self.back_row(d, self.top + 14.0 - sy);
        let y = self.title(d, y, "Navigation", "iOS ends a little higher, clear of Android's own swipe up");
        self.home_bar(d, x, y - 4.0, w);
        let y = y + HOME_BAR_H + 16.0;
        let now = crate::ios::raised();
        let rows: Vec<Row> = crate::ios::RAISES.iter().map(|&n| {
            let name = match n { 0 => "Off", 1 => "Auto", 16 => "16 dp", 24 => "24 dp", 32 => "32 dp", 40 => "40 dp", _ => "48 dp" };
            Row::Check(name, match n { 0 => "As on an iPhone", 1 => "Above Android's gestures", _ => "" }, n == now, Action::Raise(n))
        }).collect();
        let y = self.group(d, x, y, w, "Raise the home bar", &rows);
        let rows: Vec<Row> = (0..NAVIGATION).map(|i| Row::Toggle(TOGGLES[i].1, TOGGLES[i].2, self.toggles[i], Action::Toggle(i))).collect();
        let y = self.group(d, x, y, w, "Android", &rows);
        self.end_page(PAGE_NAVIGATION, y + 30.0 + sy);
    }

    /// The lower end of an iPhone with an app open, to scale: 414 points wide, iOS's tab bar of 49 points over the 34 that it keeps clear, in
    /// them the home bar, 148 by 5 points and 8 above the edge. What Androi leaves to Android is black under it.
    fn home_bar(&mut self, d: &mut Draw, x: f32, y: f32, w: f32) {
        self.card(d, x, y, w, HOME_BAR_H);
        let pw = (w - 72.0).min(320.0);
        let (k, gap) = (pw / 414.0, self.rise.x.max(0.0) * pw / self.w);
        let (px, py, ph) = (x + (w - pw) / 2.0, y + 20.0, HOME_BAR_H - 40.0);
        let end = py + ph - gap;
        d.rect(Layer::Over, px - 6.0, py - 6.0, pw + 12.0, ph + 12.0, 34.0, rgba(0x48484A, 1.0));
        d.rect(Layer::Over, px, py, pw, ph, 28.0, rgba(0x000000, 1.0));
        d.rect(Layer::Over, px, py, pw, ph - gap, 28.0, rgba(0xF7F7FA, 1.0));
        // A raised picture ends in a straight edge.
        d.rect(Layer::Over, px, end - 60.0, pw, 60.0, 28.0 * (1.0 - gap / 8.0).clamp(0.0, 1.0), rgba(0xF7F7FA, 1.0));
        d.rect(Layer::Over, px, end - 83.0 * k, pw, 0.5, 0.0, rgba(0x000000, 0.2));
        let bar = end - 83.0 * k;
        let rows = ((bar - py - 14.0) / (52.0 * k)).floor().max(0.0) as usize;
        for i in 0..rows {
            let ry = bar - (i as f32 + 1.0) * 52.0 * k;
            d.rect(Layer::Over, px + 18.0 * k, ry + 10.0 * k, 32.0 * k, 32.0 * k, 8.0 * k, rgba([0x34C759, 0x007AFF, 0xFF9500, 0xAF52DE][i % 4], 1.0));
            d.rect(Layer::Over, px + 64.0 * k, ry + 21.0 * k, (120.0 + 50.0 * (i % 3) as f32) * k, 10.0 * k, 5.0 * k, rgba(0x000000, 0.18));
        }
        for i in 0..4 {
            d.rect(Layer::Over, px + pw * (i as f32 + 0.5) / 4.0 - 13.0 * k, bar + 10.0 * k, 26.0 * k, 26.0 * k, 8.0 * k, rgba(if i == 0 { 0x007AFF } else { 0x8E8E93 }, 1.0));
        }
        d.rect(Layer::Over, px + (pw - 148.0 * k) / 2.0, end - 13.0 * k, 148.0 * k, 5.0 * k, 2.5 * k, rgba(0x000000, 1.0));
    }

    /// Wallpapers from the web, for iOS 18: a picture, its name and one button each.
    fn wallpapers(&mut self, d: &mut Draw) {
        use crate::gallery::{self, Step};
        self.frame += 1;
        for (id, px) in gallery::take_pics() {
            // In the place that was not drawn for the longest time.
            let n = (0..self.places.len()).min_by_key(|&n| self.places[n].1).unwrap();
            self.places[n] = (id, self.frame);
            d.f.pics.push((n, px));
        }
        let sy = self.scroll[PAGE_WALLPAPERS].y;
        let (x, w) = (16.0, self.w - 32.0);
        let y = self.top + 14.0 - sy;
        let c = rgba(GREEN, 1.0 - 0.5 * self.pressed(Action::ImportWallpaper).clamp(0.0, 1.0));
        let tw = d.measure(17.0, FontW::Medium, "Import tendies");
        d.text(Layer::Scene, self.w - 20.0 - tw, y + 1.0, 17.0, FontW::Medium, c, "Import tendies");
        d.icon(Layer::Scene, "file-up", self.w - 48.0 - tw, y + 1.0, 20.0, c);
        self.hit(self.w - 58.0 - tw, y - 10.0, tw + 58.0, 44.0, Action::ImportWallpaper);
        let y = self.back_row(d, y);
        let mut y = self.title(d, y, "Wallpapers", "From cowabun.ga, made by its users. Needs internet.");
        pill(d, x, y, w, 44.0, 22.0, 0x2C2C2E, self.pressed(Action::Search));
        d.icon(Layer::Over, "search", x + 14.0, y + 12.0, 20.0, rgba(MUTED, 1.0));
        let words = self.words.clone();
        d.fit(Layer::Over, x + 44.0, y + 12.0, 16.0, FontW::Medium, rgba(if words.is_empty() { MUTED } else { INK }, 1.0), if words.is_empty() { "Search" } else { &words }, w - 92.0);
        self.hit(x, y, w, 44.0, Action::Search);
        if !words.is_empty() {
            d.icon(Layer::Over, "x", x + w - 34.0, y + 12.0, 20.0, rgba(MUTED, 1.0));
            self.hit(x + w - 48.0, y, 48.0, 44.0, Action::SearchAll);
        }
        y += 60.0;
        let items = gallery::found(&words);
        if items.is_empty() {
            let (failed, busy) = (gallery::failed(), gallery::busy());
            d.text_center(Layer::Scene, self.w / 2.0, y + 40.0, 15.0, FontW::Medium, rgba(MUTED, 1.0), if failed { "The list could not be loaded. Check your internet." } else if busy { "Loading…" } else { "Nothing found" });
            if failed { self.small_button(d, x, y + 80.0, w, "Check again", "refresh-cw", Action::SearchAll); }
            return self.end_page(PAGE_WALLPAPERS, y + 130.0 + sy);
        }
        let gap = 12.0;
        let cols = ((w + gap) / 190.0).floor().max(2.0);
        let cw = (w - gap * (cols - 1.0)) / cols;
        let ph = cw * gallery::PIC.1 as f32 / gallery::PIC.0 as f32;
        let rh = ph + 98.0;
        for (n, item) in items.iter().enumerate() {
            let (cx, cy) = (x + (n as f32 % cols) * (cw + gap), y + (n as f32 / cols).floor() * rh);
            if cy + rh < 0.0 || cy > self.h { continue; }
            d.rect(Layer::Under, cx, cy, cw, ph, 22.0, rgba(0x1C1C1E, 1.0));
            if let Some(p) = self.places.iter().position(|p| p.0 == item.id) {
                self.places[p].1 = self.frame;
                d.picture(Layer::Under, cx, cy, cw, ph, 22.0, p);
            } else {
                d.icon(Layer::Over, "image", cx + cw / 2.0 - 14.0, cy + ph / 2.0 - 14.0, 28.0, rgba(MUTED, 0.6));
                gallery::want(item);
            }
            d.fit(Layer::Over, cx + 4.0, cy + ph + 8.0, 14.0, FontW::Bold, rgba(INK, 1.0), &item.name, cw - 8.0);
            d.fit(Layer::Over, cx + 4.0, cy + ph + 26.0, 12.0, FontW::Medium, rgba(MUTED, 1.0), &item.by, cw - 8.0);
            let (step, a) = (gallery::step(item.id), Action::Wallpaper(item.id));
            let (label, bg, ink) = match step {
                Step::Get => ("Download".into(), 0x2C2C2E, INK),
                Step::Getting(n) => (format!("{:.1} MB", n as f32 / 1e6), 0x2C2C2E, MUTED),
                Step::Ready => ("Apply".into(), GREEN, 0x000000),
                Step::Applied => ("Applied".into(), 0x1C1C1E, GREEN),
            };
            pill(d, cx, cy + ph + 46.0, cw, 36.0, 18.0, bg, self.pressed(a));
            d.fit_center(Layer::Over, cx + cw / 2.0, cy + ph + 55.0, 14.0, FontW::Bold, rgba(ink, 1.0), &label, cw - 16.0);
            self.hit(cx, cy + ph + 42.0, cw, 44.0, a);
        }
        self.end_page(PAGE_WALLPAPERS, y + (items.len() as f32 / cols).ceil() * rh + sy);
    }

    /// Opened from Settings; asks for root first. Without it there is nothing to choose.
    fn root(&mut self, d: &mut Draw) {
        use crate::root::{access, Access};
        let sy = self.scroll[PAGE_ROOT].y;
        let (x, w) = (16.0, self.w - 32.0);
        let mut y = self.top + 14.0 - sy;
        y = self.back_row(d, y);
        y = self.title(d, y, "Root", "Speed that Android withholds from iOS.");
        let access = access();
        let (icon, state) = match &access {
            Access::Yes(name) => ("shield-check", name.clone()),
            Access::No => ("circle-x", "Not given".into()),
            _ => ("shield-check", "Asking…".into()),
        };
        y = self.group(d, x, y, w, "ACCESS", &[Row::Value(icon, "Root access", state, Action::None), Row::Value("refresh-cw", "Check again", String::new(), Action::RootCheck)]);
        if !matches!(access, Access::Yes(_)) {
            let why = if access == Access::No { "This phone has no root, or Androi may not use it. Allow Androi in Magisk, KernelSU or APatch, then check again. Without root iOS runs as before." } else { "Answer the question of your root manager." };
            y += d.para(Layer::Scene, x + 8.0, y, 13.5, FontW::Medium, rgba(MUTED, 1.0), why, w - 16.0);
            return self.end_page(PAGE_ROOT, y + 30.0 + sy);
        }
        let want = crate::root::wanted();
        let clock = |now: usize, a: fn(usize) -> Action| ["Auto", "Full", "Max"].iter().enumerate().map(|(i, l)| (l.to_string(), i == now, a(i))).collect();
        let t = TOGGLES[CORES];
        y = self.group(d, x, y, w, "SPEED", &[
            Row::Value("gauge", "Fix lag and fps drops", if want == crate::root::BEST { "On" } else { "Off" }.into(), Action::RootBest),
            Row::Choice("cpu", "CPU clock", clock(want.0, Action::RootCpu)),
            Row::Choice("monitor-smartphone", "GPU clock", clock(want.1, Action::RootGpu)),
            Row::Toggle(t.1, t.2, self.toggles[CORES], Action::Toggle(CORES)),
        ]);
        let limit = self.device.limit;
        y = self.group(d, x, y, w, "MEMORY AND PROGRAMS", &[
            Row::Value("layers", "Limit on processes", if limit { "Lift it" } else { "Lifted" }.into(), if limit { Action::RootLimit } else { Action::None }),
            Row::Value("memory-stick", "Close background apps", String::new(), Action::RootApps),
        ]);
        let (cpu, battery) = crate::root::readings();
        y = self.group(d, x, y, w, "NOW", &[Row::Value("cpu", "CPU may run at", cpu, Action::None), Row::Value("info", "Battery", battery, Action::None)]);
        y += d.para(Layer::Scene, x + 8.0, y - 6.0, 12.5, FontW::Medium, rgba(MUTED, 0.9),
            "Full takes away the cap that Android puts on the clock. Max also holds the clock at the top: it drains the battery and heats the phone. Both work only while iOS runs. From 41 °C the clock steps down a little at a time, and at 45 °C Android decides alone.", w - 16.0);
        self.end_page(PAGE_ROOT, y + 30.0 + sy);
    }

    fn root_row(&self) -> [Row; 1] {
        [Row::Value("shield-check", "Root", if crate::root::wanted() != (0, 0, false) { "On" } else { "" }.into(), Action::Root)]
    }

    fn sileo_rows(&self) -> [Row; 2] {
        let now = crate::sileo::step().unwrap_or_else(|| if crate::sileo::on() { "On" } else { "Off" }.into());
        let t = TOGGLES[TWEAKS];
        [Row::Value("package", "Sileo and bootstrap", now, Action::Sileo), Row::Toggle(t.1, t.2, self.toggles[TWEAKS], Action::Toggle(TWEAKS))]
    }

    fn gpu_rows(&self) -> Vec<Row> {
        let cpu = crate::ios::cpu_chosen();
        let mut gpu = vec![Row::Choice("monitor-smartphone", "Renderer", vec![("GPU".into(), !cpu, Action::Renderer(false)), ("CPU".into(), cpu, Action::Renderer(true))])];
        if !cpu {
            gpu.push(Row::Value("cpu", "Driver", crate::ios::DRIVER_MODES[crate::ios::driver_mode() as usize].into(), Action::DriverMode));
            gpu.push(Row::Value("download", "Import driver", crate::ios::driver().map_or("None".into(), |d| d.0), Action::ImportDriver));
            if crate::ios::driver().is_some() { gpu.push(Row::Danger("trash-2", "Remove driver", Action::RemoveDriver)); }
        }
        gpu
    }

    fn group(&mut self, d: &mut Draw, x: f32, y: f32, w: f32, title: &str, rows: &[Row]) -> f32 {
        d.text(Layer::Scene, x + 12.0, y, 13.0, FontW::Bold, rgba(MUTED, 1.0), title);
        let y = y + 22.0;
        let hs: Vec<f32> = rows.iter().map(|r| if matches!(r, Row::Toggle(..)) { 66.0 } else { 52.0 }).collect();
        let h: f32 = hs.iter().sum::<f32>() + 4.0;
        self.card(d, x, y, w, h);
        let mut ry = y + 2.0;
        for (i, r) in rows.iter().enumerate() {
            let rh = hs[i];
            match r {
                Row::Value(..) | Row::Danger(..) => {
                    let (ic, t, val, a, danger) = match r {
                        Row::Value(ic, t, v, a) => (*ic, *t, v.clone(), *a, false),
                        Row::Danger(ic, t, a) => (*ic, *t, String::new(), *a, true),
                        _ => unreachable!(),
                    };
                    let pa = self.pressed(a).clamp(0.0, 1.0);
                    if pa > 0.01 { d.rect(Layer::Over, x + 4.0, ry + 2.0, w - 8.0, rh - 4.0, 20.0, rgba(0xFFFFFF, 0.08 * pa)); }
                    let c = if danger { RED } else { INK };
                    d.icon(Layer::Over, ic, x + 18.0, ry + 15.0, 20.0, rgba(c, 0.95));
                    let chev = a != Action::None;
                    let vx = x + w - 18.0 - if chev { 20.0 } else { 0.0 };
                    let room = vx - x - 62.0;
                    let vw = d.measure(15.0, FontW::Medium, &val).min((room - d.measure(16.0, FontW::Medium, t)).max(room * 0.4));
                    d.fit(Layer::Over, x + 52.0, ry + 15.0, 16.0, FontW::Medium, rgba(c, 1.0), t, room - vw);
                    d.fit(Layer::Over, vx - vw, ry + 16.0, 15.0, FontW::Medium, rgba(MUTED, 1.0), &val, vw + 0.5);
                    if chev { d.icon(Layer::Over, "chevron-right", x + w - 34.0, ry + 16.0, 18.0, rgba(MUTED, 0.8)); self.hit(x, ry, w, rh, a); }
                }
                Row::Choice(ic, t, sides) => {
                    d.icon(Layer::Over, ic, x + 18.0, ry + 15.0, 20.0, rgba(INK, 0.95));
                    // iOS segmented control: 128 dp wide (a third side: 144), the chosen side on a raised pill.
                    let sw = if sides.len() > 2 { 144.0 } else { 128.0 };
                    d.fit(Layer::Over, x + 52.0, ry + 15.0, 16.0, FontW::Medium, rgba(INK, 1.0), t, w - 80.0 - sw);
                    let (sx, sy, one) = (x + w - 18.0 - sw, ry + 10.0, sw / sides.len() as f32);
                    d.rect(Layer::Over, sx, sy, sw, 32.0, 9.0, rgba(0x767680, 0.24));
                    for (j, (lab, on, a)) in sides.iter().enumerate() {
                        let px = sx + j as f32 * one;
                        if *on { d.rect(Layer::Over, px + 2.0, sy + 2.0, one - 4.0, 28.0, 7.0, rgba(0x636366, 1.0)); }
                        d.fit_center(Layer::Over, px + one / 2.0, sy + 7.0, 14.0, FontW::Bold, rgba(INK, if *on { 1.0 } else { 0.6 }), lab, one - 6.0);
                        self.hit(px, ry, one, rh, *a);
                    }
                }
                Row::Check(t, note, on, a) => {
                    let pa = self.pressed(*a).clamp(0.0, 1.0);
                    if pa > 0.01 { d.rect(Layer::Over, x + 4.0, ry + 2.0, w - 8.0, rh - 4.0, 20.0, rgba(0xFFFFFF, 0.08 * pa)); }
                    let nw = d.measure(14.0, FontW::Medium, note);
                    d.fit(Layer::Over, x + 18.0, ry + 15.0, 16.0, if *on { FontW::Bold } else { FontW::Medium }, rgba(INK, 1.0), t, w - 76.0 - nw);
                    d.text(Layer::Over, x + w - 50.0 - nw, ry + 16.0, 14.0, FontW::Medium, rgba(MUTED, 1.0), note);
                    if *on { d.icon(Layer::Over, "check", x + w - 38.0, ry + 16.0, 20.0, rgba(GREEN, 1.0)); }
                    self.hit(x, ry, w, rh, *a);
                }
                Row::Toggle(t, s, on, a) => {
                    d.fit(Layer::Over, x + 18.0, ry + 13.0, 16.0, FontW::Medium, rgba(INK, 1.0), t, w - 108.0);
                    d.fit(Layer::Over, x + 18.0, ry + 36.0, 12.5, FontW::Medium, rgba(MUTED, 1.0), s, w - 108.0);
                    // iOS 27 switch: 63x28 track, 37x24 thumb travelling 22 dp; held, the thumb
                    // lifts into a 58x38 glass lens (Glasmio GlassControls / DampedDragAnimation).
                    let (tx, ty) = (x + w - 18.0 - 63.0, ry + (rh - 28.0) / 2.0);
                    let (kn, kv, lift) = match a { Action::Toggle(i) => (self.knobs[*i].x, self.knobs[*i].v, self.knob_lift[*i].x), _ => (*on as u8 as f32, 0.0, 0.0) };
                    let f = kn.clamp(0.0, 1.0);
                    d.rect(Layer::Over, tx, ty, 63.0, 28.0, 14.0, rgba(0x59595E, 1.0 - f));
                    d.rect(Layer::Over, tx, ty, 63.0, 28.0, 14.0, rgba(GREEN, f));
                    let vel = kv / 50.0;
                    let sx = 1.0 / (1.0 - (vel * 0.75).clamp(-0.2, 0.2));
                    let sy = 1.0 - (vel * 0.25).clamp(-0.2, 0.2);
                    let l = lift.clamp(0.0, 1.2);
                    let kw = (37.0 + (58.0 - 37.0) * l) * sx;
                    let kh = (24.0 + (38.333 - 24.0) * l) * sy;
                    let (cx, cy) = (tx + 2.0 + 18.5 + 22.0 * kn, ty + 14.0);
                    let solid = (1.0 - l).clamp(0.0, 1.0);
                    d.shadow(Layer::Over, cx - kw / 2.0, cy - kh / 2.0 + 2.0, kw, kh, kh / 2.0, 4.0, rgba(0x000000, 0.25 * solid));
                    d.rect(Layer::Over, cx - kw / 2.0, cy - kh / 2.0, kw, kh, kh / 2.0, rgba(0xFFFFFF, solid));
                    if l > 0.01 {
                        let ta = d.top_alpha;
                        d.top_alpha = l.min(1.0) * d.alpha;
                        d.glass_top(cx - kw / 2.0, cy - kh / 2.0, kw, kh, kh / 2.0, GlassStyle { tint: rgba(0xFFFFFF, 0.06), refract: 10.0, frost: 0.2, bevel: 12.0, dispersion: 0.8, spec: 1.4, press: 1.0 });
                        d.top_alpha = ta;
                    }
                    self.hit(x, ry, w, rh, *a);
                }
            }
            if i + 1 < rows.len() { d.rect(Layer::Over, x + 18.0, ry + rh - 0.5, w - 36.0, 1.0, 0.0, rgba(0xFFFFFF, 0.08)); }
            ry += rh;
        }
        y + h + 24.0
    }

    /// iOS 27 alert: scales 1.2 -> 1 while fading in over 0.404 s; dismissal only fades.
    fn dialog(&mut self, d: &mut Draw) {
        let k = self.dlg.value().clamp(0.0, 1.0);
        if let Confirm::Pick(p) = self.shown { return self.picker(d, p, k); }
        let newer = format!("Androi {} is out", self.newer);
        let gone = format!("The {:.1} GB file is deleted. You need to download it again.", firmware::current().size as f64 / 1e9);
        let ios_gone = format!("iOS {} is deleted with its apps, photos and settings. To use it again, prepare it again.", firmware::current().version);
        let (no, no_act, main) = match self.shown {
            Confirm::Update => ("Later", Action::CloseDialog, GREEN),
            Confirm::Limit => ("Start anyway", Action::Start, GREEN),
            _ => ("Cancel", Action::CloseDialog, RED),
        };
        let (title, msg, yes) = match self.shown {
            Confirm::Pick(_) => unreachable!(),
            Confirm::Update => (newer.as_str(), "GitHub has the APK. Install it over this one: iOS, your apps and settings stay.", "Download"),
            Confirm::Limit => ("Android would stop iOS", "This phone lets an app run 32 processes, and iOS runs more than 100. Lift that limit once, then start iOS.", "Show how"),
            Confirm::RemoveFirmware => ("Remove firmware?", gone.as_str(), "Remove"),
            Confirm::RemoveIos => ("Remove iOS", ios_gone.as_str(), "Remove"),
            Confirm::CancelDownload => ("Delete the download?", "What is downloaded so far is deleted. The next download starts from 0%. Use Stop to pause it instead.", "Delete"),
            Confirm::NewSerial => ("New serial number?", "iOS will see a different iPhone, so it may need to be activated and signed in again.", "Change"),
            Confirm::InstallSileo => ("Install Sileo?", "Sileo, dpkg and apt are downloaded from Procursus, and ElleKit, which loads tweaks, from its own site (24 MB), under their own licenses. Packages can change or break iOS in Androi, so install only what you trust.", "Install"),
            Confirm::RemoveSileo => ("Remove Sileo?", "The bootstrap goes with every package and tweak that was installed through it.", "Remove"),
            Confirm::RemovePasscode => ("Remove iOS passcode?", "For when you forgot it. iOS asks for none from its next start; your apps and settings stay.", "Remove"),
            Confirm::RemoveDriver => ("Remove GPU driver?", "iOS uses the phone's own GPU driver from the next start.", "Remove"),
        };
        // While open, only the alert takes taps; a tap outside is Cancel.
        if self.confirm.is_some() { self.hits.clear(); self.hit(0.0, 0.0, self.w, self.h, Action::CloseDialog); }
        d.rect(Layer::TopUnder, 0.0, 0.0, self.w, self.h, 0.0, rgba(0x000000, 0.45 * k));
        let w = (self.w - 64.0).min(320.0);
        let lines = d.wrap(14.0, FontW::Medium, msg, w - 48.0);
        let h = 124.0 + 20.0 * lines.len() as f32;
        let sc = self.dlg_scale.value();
        let (dw, dh) = (w * sc, h * sc);
        let (x, y) = ((self.w - dw) / 2.0, (self.h - dh) / 2.0);
        let ta = d.top_alpha;
        d.top_alpha = k;
        d.glass_top(x, y, dw, dh, 32.0 * sc, GlassStyle { frost: 1.0, ..GlassStyle::tinted(0x1C1C1E, 0.96) });
        let cx = self.w / 2.0;
        let oy = (self.h - h) / 2.0; // layout in unscaled space, then scale about the centre
        let hh = self.h / 2.0;
        let at = move |v: f32| hh + (v - hh) * sc;
        d.fit_center(Layer::Top, cx, at(oy + 22.0), 17.0 * sc, FontW::Bold, rgba(INK, 1.0), title, (w - 36.0) * sc);
        for (i, l) in lines.iter().enumerate() {
            d.text_center(Layer::Top, cx, at(oy + 52.0 + 20.0 * i as f32), 14.0 * sc, FontW::Medium, rgba(MUTED, 1.0), l);
        }
        let bw = (w - 48.0) / 2.0;
        let by = oy + h - 64.0;
        for (i, (label, c, a)) in [(no, INK, no_act), (yes, main, Action::Yes)].into_iter().enumerate() {
            let bx0 = (self.w - w) / 2.0 + 18.0 + i as f32 * (bw + 12.0);
            if self.confirm.is_some() { self.hit(bx0, by, bw, 46.0, a); }
            let p = self.pressed(a);
            let g = press_scale(bw, 46.0, p) * sc;
            let (bcx, bcy) = (cx + (bx0 + bw / 2.0 - cx) * sc, at(by + 23.0));
            let st = if i == 1 { GlassStyle::tinted(main, 0.3) } else { GlassStyle::tinted(0xFFFFFF, 0.1) };
            d.glass_top(bcx - bw * g / 2.0, bcy - 23.0 * g, bw * g, 46.0 * g, 23.0 * g, GlassStyle { press: p.clamp(0.0, 1.0), ..st });
            d.fit_center(Layer::Top, bcx, bcy - 9.5 * sc, 15.5 * sc, FontW::Bold, rgba(c, 1.0), label, (bw - 16.0) * sc);
        }
        d.top_alpha = ta;
    }

    /// The same alert with a list to choose from.
    fn picker(&mut self, d: &mut Draw, p: Pick, k: f32) {
        const ROW: f32 = 46.0;
        let (list, now) = (p.choices(), p.now());
        if self.confirm.is_some() { self.hits.clear(); self.hit(0.0, 0.0, self.w, self.h, Action::CloseDialog); }
        d.rect(Layer::TopUnder, 0.0, 0.0, self.w, self.h, 0.0, rgba(0x000000, 0.45 * k));
        let sc = self.dlg_scale.value();
        let (w, h) = ((self.w - 48.0).min(340.0), 92.0 + ROW * list.len() as f32);
        let (cx, cy) = (self.w / 2.0, self.h / 2.0);
        let at = |x: f32, y: f32| (cx + (x - w / 2.0) * sc, cy + (y - h / 2.0) * sc); // from the panel's corner
        let ta = d.top_alpha;
        d.top_alpha = k;
        let (x0, y0) = at(0.0, 0.0);
        d.glass_top(x0, y0, w * sc, h * sc, 32.0 * sc, GlassStyle { frost: 1.0, ..GlassStyle::tinted(0x1C1C1E, 0.96) });
        d.text_center(Layer::Top, cx, at(0.0, 20.0).1, 17.0 * sc, FontW::Bold, rgba(INK, 1.0), p.title());
        d.fit_center(Layer::Top, cx, at(0.0, 46.0).1, 14.0 * sc, FontW::Medium, rgba(MUTED, 1.0), p.note(), (w - 36.0) * sc);
        for (i, (n, label, px)) in list.iter().enumerate() {
            let (a, y) = (Action::Choose(p, *n), 78.0 + ROW * i as f32);
            if self.confirm.is_some() { let (hx, hy) = at(0.0, y); self.hit(hx, hy, w * sc, ROW * sc, a); }
            let held = self.pressed(a).clamp(0.0, 1.0);
            let (rx, ry) = at(10.0, y + 1.0);
            if held > 0.01 { d.rect(Layer::Top, rx, ry, (w - 20.0) * sc, (ROW - 2.0) * sc, 14.0 * sc, rgba(0xFFFFFF, 0.08 * held)); }
            let on = *n == now;
            let (tx, ty) = at(24.0, y + 13.0);
            d.text(Layer::Top, tx, ty, 16.0 * sc, if on { FontW::Bold } else { FontW::Medium }, rgba(INK, 1.0), label);
            let (ex, _) = at(w - 56.0, 0.0);
            let pw = d.measure(14.0 * sc, FontW::Medium, px);
            d.text(Layer::Top, ex - pw, ty + 1.0 * sc, 14.0 * sc, FontW::Medium, rgba(MUTED, 1.0), px);
            if on { d.icon(Layer::Top, "check", at(w - 44.0, 0.0).0, ty, 20.0 * sc, rgba(GREEN, 1.0)); }
        }
        d.top_alpha = ta;
    }

    /// iOS 27 tab bar (Glasmio GlassBottomBar / NavigationTabMotion): a glass lens slides between
    /// tabs, lifts and grows while held, stretches with its speed; scrolling down minimises the bar
    /// to a circle with the current tab.
    fn tab_bar(&mut self, d: &mut Draw) {
        let c = self.compact.x;
        let cc = c.clamp(0.0, 1.0);
        let full = self.bar_full();
        let bw = self.bar_w();
        let bh = 66.0 + (54.0 - 66.0) * c;
        let lift = self.lift.x.clamp(0.0, 1.2);
        let grow = press_scale(bw, bh, lift * (1.0 - cc));
        // Minimised, the bar moves to the leading edge.
        let x0 = (self.w - full) / 2.0 + (24.0 - (self.w - full) / 2.0) * cc;
        let y0 = self.h - self.bottom - 12.0 - 66.0 + (66.0 - bh) / 2.0;
        let (gw, gh) = (bw * grow, bh * grow);
        let (x, y) = (x0 - (gw - bw) / 2.0, y0 - (gh - bh) / 2.0);
        d.shadow(Layer::TopUnder, x, y + 8.0, gw, gh, gh / 2.0, 22.0, rgba(0x000000, 0.4));
        d.glass_top(x, y, gw, gh, gh / 2.0, GlassStyle::bar());
        let slot = full / 3.0;
        let fx = (self.w - full) / 2.0;
        let vis = 1.0 - cc; // the lens and the other tabs fade out as the bar minimises
        if vis > 0.01 {
            let v = (self.lens.v * slot).abs() / 1100.0;
            let sx = 1.0 / (1.0 - (v * 0.75).min(0.2));
            let sy = 1.0 - (v * 0.25).min(0.2);
            let lw = (slot - 8.0 + 16.0 * lift) * sx;
            let lh = (bh - 10.0 + 16.0 * lift) * sy;
            let lx = fx + self.lens.x * slot + (slot - lw) / 2.0;
            let ly = y0 + (bh - lh) / 2.0;
            let ta = d.top_alpha;
            d.top_alpha *= vis;
            d.glass_top(lx, ly, lw, lh, lh / 2.0, GlassStyle::lens(lift.min(1.0)));
            d.top_alpha = ta;
        }
        let items: [(&'static str, &str); 3] = [("house", "Home"), ("cpu", "Device"), ("settings", "Settings")];
        for (i, (ic, t)) in items.iter().enumerate() {
            let near = 1.0 - (self.lens.x - i as f32).abs().min(1.0);
            let col = mix(rgba(INK, 0.85), rgba(GREEN, 1.0), near);
            let sel = i == self.tab;
            let a = if sel { 1.0 } else { vis };
            if a < 0.01 { continue; }
            // The selected icon moves into the circle; labels fade first.
            let cx_full = fx + slot * (i as f32 + 0.5);
            let cx = if sel { cx_full + (x0 + bw / 2.0 - cx_full) * cc } else { cx_full };
            let isz = 24.0 + 4.0 * cc;
            let iy = y0 + bh / 2.0 - isz / 2.0 - 9.0 * (1.0 - cc);
            d.icon(Layer::Top, ic, cx - isz / 2.0, iy, isz, [col[0], col[1], col[2], col[3] * a]);
            if cc < 0.95 { d.text_center(Layer::Top, cx, iy + 29.0, 11.5, FontW::Bold, [col[0], col[1], col[2], col[3] * (1.0 - cc) * a], t); }
            if cc < 0.5 { self.hit(fx + slot * i as f32, y0, slot, bh, Action::Tab(i)); }
        }
        if cc >= 0.5 { self.hit(x0, y0, bw, bh, Action::ExpandBar); }
    }
}

/// Choice: a segmented control of (label, chosen, action).
enum Row { Check(&'static str, &'static str, bool, Action), Choice(&'static str, &'static str, Vec<(String, bool, Action)>), Value(&'static str, &'static str, String, Action), Danger(&'static str, &'static str, Action), Toggle(&'static str, &'static str, bool, Action) }

fn dt_ok(t: f32) -> bool { t > 0.0 }

/// iOS is told the name of the phone's Wi-Fi, not "Android Wi-Fi".
fn wifi_named() -> bool {
    #[cfg(target_os = "android")]
    return crate::android::wifi_named();
    #[cfg(not(target_os = "android"))]
    false
}

fn step_label(s: crate::prep::Step) -> &'static str {
    match s {
        crate::prep::Step::Ramdisk => "Unpacking the restore ramdisk",
        crate::prep::Step::Decrypt => "Decrypting the system",
        crate::prep::Step::System => "Unpacking the system",
        crate::prep::Step::Cryptex => "Decrypting the cryptexes",
        crate::prep::Step::Apps => "Unpacking the cryptexes",
        crate::prep::Step::Done => "Done",
    }
}

/// "About 4 min left." Counted from the time so far, like a download.
fn time_left(left: Option<u32>) -> String {
    match left {
        None => "Working out the time left.".into(),
        Some(s) if s < 60 => "Less than a minute left.".into(),
        Some(s) => format!("About {} min left.", s.div_ceil(60)),
    }
}

/// A coloured dot and a line: how a check ended.
fn verdict(d: &mut Draw, x: f32, y: f32, c: u32, t: &str) {
    d.rect(Layer::Scene, x + 8.0, y + 5.0, 8.0, 8.0, 4.0, rgba(c, 1.0));
    d.text(Layer::Scene, x + 24.0, y, 14.0, FontW::Bold, rgba(c, 1.0), t);
}

/// A solid control (buttons inside cards): darker while pressed.
fn pill(d: &mut Draw, x: f32, y: f32, w: f32, h: f32, r: f32, c: u32, p: f32) {
    d.rect(Layer::Under, x, y, w, h, r, mix(rgba(c, 1.0), rgba(0x000000, 1.0), 0.18 * p.clamp(0.0, 1.0)));
}

fn mix(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t) }

/// Commands that lift Android 12-13's phantom process limit over ADB.
pub const ADB: &str = "adb shell device_config set_sync_disabled_for_tests persistent\nadb shell device_config put activity_manager max_phantom_processes 2147483647\nadb shell settings put global settings_enable_monitor_phantom_procs false";

/// Plain black, as iOS's dark system background.
fn wallpaper(d: &mut Draw, w: f32, h: f32) {
    d.rect(Layer::Scene, 0.0, 0.0, w, h, 0.0, rgba(BG, 1.0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ios_motion() {
        // Alert curve: starts at 0, is near 1 just before 404 ms, exact at the end.
        let mut f = Fade::new(0.0);
        f.set(1.0);
        assert_eq!(f.value(), 0.0);
        f.t = 0.40;
        assert!(f.value() > 0.99 && f.value() < 1.0);
        f.step(0.01);
        assert_eq!(f.value(), 1.0);
        // A 52 dp button grows about 15 dp when fully pressed; nothing at rest.
        assert_eq!(press_scale(300.0, 52.0, 0.0), 1.0);
        assert!((press_scale(300.0, 52.0, 1.0) - (1.0 + 15.172 / 300.0)).abs() < 0.001);
        // Response 0.3 s spring settles from 0 to 1 within half a second.
        let mut s = Spring::ios(0.0, 1.0, 0.3);
        s.target = 1.0;
        for _ in 0..30 { s.step(1.0 / 60.0); }
        assert!((s.x - 1.0).abs() < 0.01);
    }
}
