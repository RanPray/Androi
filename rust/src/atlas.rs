//! One R8 texture holding every glyph and icon drawn so far, rasterised on demand at the exact pixel size.
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use std::collections::HashMap;

pub const SIZE: u32 = 2048;

pub static INTER_MEDIUM: &[u8] = include_bytes!("../assets/fonts/Inter-500.ttf");
pub static INTER_BOLD: &[u8] = include_bytes!("../assets/fonts/Inter-700.ttf");
pub static INTER_BLACK: &[u8] = include_bytes!("../assets/fonts/Inter-800.ttf");

/// Phone fonts tried, in order, for characters Inter does not have (path, index in a collection).
const FALLBACK: &[(&str, u32)] = &[
    ("/system/fonts/NotoSansThai-Regular.ttf", 0),
    ("/system/fonts/NotoSansDevanagari-Regular.otf", 0),
    ("/system/fonts/NotoSansDevanagariUI-VF.ttf", 0),
    ("/system/fonts/NotoSansCJK-Regular.ttc", 0),
    ("/system/fonts/NotoSansKR-Regular.otf", 0),
    ("/system/fonts/DroidSansFallback.ttf", 0),
    ("/system/fonts/DroidSansFallbackFull.ttf", 0),
    ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 0),
    ("/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf", 0),
    ("/usr/share/fonts/truetype/noto/NotoSansDevanagari-Regular.ttf", 0),
    ("/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc", 0),
];

#[derive(Clone, Copy, Debug, Default)]
pub struct Glyph {
    pub uv: [f32; 4],
    pub w: f32,
    pub h: f32,
    pub ox: f32, // offset from pen position (x) and baseline (y) to the bitmap's top-left
    pub oy: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontW { Medium = 0, Bold = 1, Black = 2 }

pub struct Atlas {
    pub data: Vec<u8>,
    pub dirty: bool,
    x: u32,
    y: u32,
    row_h: u32,
    fonts: [FontArc; 3],
    /// Phone fonts for scripts Inter lacks (Thai, Devanagari, CJK, Korean), loaded on first need.
    fallback: Vec<FontArc>,
    tried: usize,
    /// The language's forms of the Chinese characters (i18n::cjk_face).
    face: u32,
    glyphs: HashMap<(u8, u16, u32), Glyph>,
    icons: HashMap<(&'static str, u32), Glyph>,
}

macro_rules! icon_src {
    ($($name:literal),*) => {
        fn icon_svg(name: &str) -> Option<&'static str> {
            match name {
                "logo-back" => Some(include_str!("../assets/logo/logo-back.svg")),
                "logo-front" => Some(include_str!("../assets/logo/logo-front.svg")),
                "logo-dots" => Some(include_str!("../assets/logo/logo-dots.svg")),
                "logo-dots2" => Some(include_str!("../assets/logo/logo-dots2.svg")),
                $($name => Some(include_str!(concat!("../assets/icons/", $name, ".svg"))),)*
                _ => None,
            }
        }
    };
}
icon_src!("package-plus", "cpu", "hard-drive", "memory-stick", "smartphone", "shield-check", "download", "file-up", "settings", "house", "share-2", "info", "github", "check", "x", "triangle-alert", "chevron-right", "chevron-left", "play", "languages", "trash-2", "scroll-text", "terminal", "circle-check", "circle-x", "circle-alert", "layers", "folder-open", "monitor-smartphone", "package", "refresh-cw", "pause", "gauge", "wifi");

impl Atlas {
    pub fn new() -> Self {
        let f = |b: &'static [u8]| FontArc::try_from_slice(b).expect("bundled font");
        Atlas {
            data: vec![0; (SIZE * SIZE) as usize],
            dirty: true,
            x: 1,
            y: 1,
            row_h: 0,
            fonts: [
                f(INTER_MEDIUM),
                f(INTER_BOLD),
                f(INTER_BLACK),
            ],
            fallback: Vec::new(),
            tried: 0,
            face: 0,
            glyphs: HashMap::new(),
            icons: HashMap::new(),
        }
    }

    /// Another language may want other fonts.
    pub fn set_face(&mut self, face: u32) {
        if std::mem::replace(&mut self.face, face) == face { return; }
        self.fallback.clear();
        self.tried = 0;
        self.glyphs.retain(|k, _| k.0 < 3);
    }

    /// Font (0..3 Inter weights, 3.. fallbacks) and glyph id for `c`.
    fn pick(&mut self, f: FontW, c: char) -> (usize, ab_glyph::GlyphId) {
        let id = self.fonts[f as usize].glyph_id(c);
        if id.0 != 0 || c.is_whitespace() || c.is_control() { return (f as usize, id); }
        loop {
            if let Some((k, g)) = self.fallback.iter().enumerate().map(|(k, ft)| (k, ft.glyph_id(c))).find(|(_, g)| g.0 != 0) { return (3 + k, g); }
            if self.tried >= FALLBACK.len() { return (f as usize, id); }
            let (path, index) = FALLBACK[self.tried];
            self.tried += 1;
            let index = if path.contains("CJK") { self.face } else { index };
            if let Ok(b) = std::fs::read(path) {
                if let Ok(ft) = ab_glyph::FontVec::try_from_vec_and_index(b, index) { self.fallback.push(FontArc::new(ft)); }
            }
        }
    }

    fn font(&self, i: usize) -> &FontArc { if i < 3 { &self.fonts[i] } else { &self.fallback[i - 3] } }

    // Shelf packing; when full, start over (everything is re-rasterised next frame).
    fn alloc(&mut self, w: u32, h: u32) -> (u32, u32) {
        if self.x + w + 1 > SIZE { self.x = 1; self.y += self.row_h + 1; self.row_h = 0; }
        if self.y + h + 1 > SIZE {
            self.glyphs.clear(); self.icons.clear();
            self.data.fill(0);
            self.x = 1; self.y = 1; self.row_h = 0;
        }
        let at = (self.x, self.y);
        self.x += w + 1;
        self.row_h = self.row_h.max(h);
        at
    }

    fn uv(x: u32, y: u32, w: u32, h: u32) -> [f32; 4] {
        let s = SIZE as f32;
        [x as f32 / s, y as f32 / s, (x + w) as f32 / s, (y + h) as f32 / s]
    }

    pub fn ascent(&self, f: FontW, px: f32) -> f32 { self.fonts[f as usize].as_scaled(PxScale::from(px)).ascent() }

    pub fn measure(&mut self, f: FontW, px: f32, text: &str) -> f32 {
        let mut w = 0.0;
        let mut prev: Option<(usize, ab_glyph::GlyphId)> = None;
        for c in text.chars() {
            let (fi, id) = self.pick(f, c);
            let sf = self.font(fi).as_scaled(PxScale::from(px));
            if let Some((pf, p)) = prev { if pf == fi { w += sf.kern(p, id); } }
            w += sf.h_advance(id);
            prev = Some((fi, id));
        }
        w
    }

    /// Glyphs of `text` at pen position (x, baseline) in pixels.
    pub fn layout(&mut self, f: FontW, px: f32, text: &str, x: f32, base: f32, out: &mut Vec<(f32, f32, Glyph)>) -> f32 {
        let key_px = (px * 4.0).round() as u32;
        let mut pen = x;
        let mut prev: Option<(usize, ab_glyph::GlyphId)> = None;
        for c in text.chars() {
            let (fi, id) = self.pick(f, c);
            let font = self.font(fi).clone();
            let sf = font.as_scaled(PxScale::from(px));
            if let Some((pf, p)) = prev { if pf == fi { pen += sf.kern(p, id); } }
            prev = Some((fi, id));
            let key = (fi as u8, id.0, key_px);
            let g = match self.glyphs.get(&key) {
                Some(g) => *g,
                None => {
                    let gl = id.with_scale_and_position(PxScale::from(px), ab_glyph::point(0.0, 0.0));
                    let g = if let Some(o) = font.outline_glyph(gl) {
                        let b = o.px_bounds();
                        let (w, h) = (b.width().ceil() as u32 + 1, b.height().ceil() as u32 + 1);
                        let (ax, ay) = self.alloc(w, h);
                        o.draw(|gx, gy, cov| {
                            let i = ((ay + gy) * SIZE + ax + gx) as usize;
                            if let Some(d) = self.data.get_mut(i) { *d = (cov * 255.0).round() as u8; }
                        });
                        self.dirty = true;
                        Glyph { uv: Self::uv(ax, ay, w, h), w: w as f32, h: h as f32, ox: b.min.x, oy: b.min.y }
                    } else {
                        Glyph::default()
                    };
                    self.glyphs.insert(key, g);
                    g
                }
            };
            if g.w > 0.0 { out.push((pen.round(), base.round(), g)); }
            pen += sf.h_advance(id);
        }
        pen - x
    }

    /// A Lucide icon (or a layer of the Androi logo) rendered as an alpha mask, `px` pixels square.
    pub fn icon(&mut self, name: &'static str, px: f32) -> Glyph {
        let size = px.round().max(4.0) as u32;
        if let Some(g) = self.icons.get(&(name, size)) { return *g; }
        let Some(svg) = icon_svg(name) else { return Glyph::default() };
        let opt = resvg::usvg::Options::default();
        let Ok(tree) = resvg::usvg::Tree::from_str(svg, &opt) else { return Glyph::default() };
        let Some(mut pix) = resvg::tiny_skia::Pixmap::new(size, size) else { return Glyph::default() };
        let s = tree.size();
        let tf = resvg::tiny_skia::Transform::from_scale(size as f32 / s.width(), size as f32 / s.height());
        resvg::render(&tree, tf, &mut pix.as_mut());
        let (ax, ay) = self.alloc(size, size);
        for y in 0..size {
            for x in 0..size {
                let a = pix.data()[((y * size + x) * 4 + 3) as usize];
                self.data[((ay + y) * SIZE + ax + x) as usize] = a;
            }
        }
        self.dirty = true;
        let g = Glyph { uv: Self::uv(ax, ay, size, size), w: size as f32, h: size as f32, ox: 0.0, oy: 0.0 };
        self.icons.insert((name, size), g);
        g
    }
}
