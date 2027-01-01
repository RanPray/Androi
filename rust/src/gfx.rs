//! GPU renderer. Each frame: content -> `scene`; `scene` blurred at quarter size; then `final` =
//! scene + Liquid Glass panels + everything drawn on top of the glass; `final` is copied to the screen.
use crate::atlas::{self, Atlas};
use bytemuck::{Pod, Zeroable};

pub const WORK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct Quad {
    pub rect: [f32; 4],
    pub uv: [f32; 4],
    pub color: [f32; 4],
    pub color2: [f32; 4],
    pub params: [f32; 4], // radius, kind (0 fill, 1 glyph, 2 gradient, 3 shadow, 4 picture), softness, border
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct Glass {
    pub rect: [f32; 4],
    pub tint: [f32; 4],
    pub params: [f32; 4], // radius, refraction (px), frost, opacity
    pub extra: [f32; 4],  // bevel (px), dispersion, specular, press
}

#[derive(Default)]
pub struct Frame {
    pub clear: [f32; 4],
    pub scene: Vec<Quad>,
    pub under: Vec<Quad>, // drawn on `final` before the glass (shadows of glass panels)
    pub glass: Vec<Glass>,
    pub over: Vec<Quad>,
    /// A second glass layer above everything else (tab bar, toasts): it refracts the finished frame.
    pub under2: Vec<Quad>,
    pub glass2: Vec<Glass>,
    pub top: Vec<Quad>,
    /// New pictures (RGBA, gallery::PIC) for these places.
    pub pics: Vec<(usize, Vec<u8>)>,
}

/// Places for pictures, in columns and rows of one texture that every phone can have.
const PICS: (u32, u32) = (6, 3);
pub const PLACES: usize = (PICS.0 * PICS.1) as usize;

/// Where a place is in the texture, half a pixel in: its neighbours do not show.
pub fn pic_uv(place: usize) -> [f32; 4] {
    let ((w, h), (x, y)) = (crate::gallery::PIC, (place as u32 % PICS.0, place as u32 / PICS.0));
    let (tw, th) = ((w * PICS.0) as f32, (h * PICS.1) as f32);
    [((x * w) as f32 + 0.5) / tw, ((y * h) as f32 + 0.5) / th, (((x + 1) * w) as f32 - 0.5) / tw, (((y + 1) * h) as f32 - 0.5) / th]
}


#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals { size: [f32; 2], srgb: f32, scale: f32 }

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PassU { dir: [f32; 2], srgb: f32, _pad: f32 }

struct Tex { tex: wgpu::Texture, view: wgpu::TextureView }

fn tex(device: &wgpu::Device, w: u32, h: u32, format: wgpu::TextureFormat, label: &str) -> Tex {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&Default::default());
    Tex { tex, view }
}

struct Targets {
    w: u32,
    h: u32,
    scene: Tex,
    quarter: Tex,
    tmp: Tex,
    blurred: Tex,
    final_: Tex,
    bg_down: wgpu::BindGroup,
    bg_blur_h: wgpu::BindGroup,
    bg_blur_v: wgpu::BindGroup,
    bg_blur_h2: wgpu::BindGroup,
    bg_glass: wgpu::BindGroup,
    bg_present: wgpu::BindGroup,
    bg_final: wgpu::BindGroup,
}

pub struct Renderer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    sampler: wgpu::Sampler,
    globals: wgpu::Buffer,
    u_down: wgpu::Buffer,
    u_h: wgpu::Buffer,
    u_v: wgpu::Buffer,
    u_present: wgpu::Buffer,
    atlas_tex: wgpu::Texture,
    pics: Tex,
    glass_bgl: wgpu::BindGroupLayout,
    blit_bgl: wgpu::BindGroupLayout,
    shape_bg: wgpu::BindGroup,
    shape_pipe: wgpu::RenderPipeline,
    glass_pipe: wgpu::RenderPipeline,
    blur_pipe: wgpu::RenderPipeline,
    copy_pipe: wgpu::RenderPipeline,
    down_pipe: wgpu::RenderPipeline,
    blit_shader: wgpu::ShaderModule,
    blit_layout: wgpu::PipelineLayout,
    present_pipe: Option<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    targets: Option<Targets>,
    /// iOS's newest frame and its bind group, shown by `present` in place of the UI.
    screen: Option<(Tex, wgpu::BindGroup)>,
    /// The app UI is shown over a running iOS: present it, not the iOS frame.
    pub hide_screen: bool,
    bufs: [Option<(wgpu::Buffer, u64)>; 7],
}

const PREMUL: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
    alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
};

fn attrs(n: u32) -> Vec<wgpu::VertexAttribute> {
    (0..n).map(|i| wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 16 * i as u64, shader_location: i }).collect()
}

fn entry_tex(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}
fn entry_uniform() -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None }
}
fn entry_sampler() -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None }
}

impl Renderer {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let uniform = |label: &str, size: u64| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let globals = uniform("globals", 16);
        let (u_down, u_h, u_v, u_present) = (uniform("down", 16), uniform("blur h", 16), uniform("blur v", 16), uniform("present", 16));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let atlas_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("atlas"),
            size: wgpu::Extent3d { width: atlas::SIZE, height: atlas::SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let atlas_view = atlas_tex.create_view(&Default::default());
        let pics = tex(&device, crate::gallery::PIC.0 * PICS.0, crate::gallery::PIC.1 * PICS.1, WORK_FORMAT, "pictures");

        let shape_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("shape"), entries: &[entry_uniform(), entry_tex(1), entry_sampler(), entry_tex(3)] });
        let glass_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("glass"), entries: &[entry_uniform(), entry_tex(1), entry_sampler(), entry_tex(3)] });
        let blit_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("blit"), entries: &[entry_uniform(), entry_tex(1), entry_sampler()] });
        let shape_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shape"),
            layout: &shape_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&atlas_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&pics.view) },
            ],
        });

        let module = |label: &str, src: &str| device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(src.into()) });
        let shape_shader = module("shape", include_str!("shaders/shape.wgsl"));
        let glass_shader = module("glass", include_str!("shaders/glass.wgsl"));
        let blit_shader = module("blit", include_str!("shaders/blit.wgsl"));
        let layout = |bgl: &wgpu::BindGroupLayout| device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(bgl)], immediate_size: 0 });
        let shape_layout = layout(&shape_bgl);
        let glass_layout = layout(&glass_bgl);
        let blit_layout = layout(&blit_bgl);

        let quad_attrs = attrs(5);
        let glass_attrs = attrs(4);
        let instanced = |shader: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, stride: u64, a: &[wgpu::VertexAttribute], label: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout { array_stride: stride, step_mode: wgpu::VertexStepMode::Instance, attributes: a })],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: WORK_FORMAT, blend: Some(PREMUL), write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let shape_pipe = instanced(&shape_shader, &shape_layout, std::mem::size_of::<Quad>() as u64, &quad_attrs, "shape");
        let glass_pipe = instanced(&glass_shader, &glass_layout, std::mem::size_of::<Glass>() as u64, &glass_attrs, "glass");
        let blur_pipe = Self::blit_pipe(&device, &blit_shader, &blit_layout, "fs_blur", WORK_FORMAT, None);
        let copy_pipe = Self::blit_pipe(&device, &blit_shader, &blit_layout, "fs_copy", WORK_FORMAT, None);
        let down_pipe = Self::blit_pipe(&device, &blit_shader, &blit_layout, "fs_down", WORK_FORMAT, None);

        Renderer {
            device, queue, sampler, globals, u_down, u_h, u_v, u_present, atlas_tex, pics,
            glass_bgl, blit_bgl, shape_bg, shape_pipe, glass_pipe, blur_pipe, copy_pipe, down_pipe,
            blit_shader, blit_layout, present_pipe: None, targets: None, screen: None, hide_screen: false, bufs: Default::default(),
        }
    }

    fn blit_pipe(device: &wgpu::Device, shader: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, fs: &str, format: wgpu::TextureFormat, blend: Option<wgpu::BlendState>) -> wgpu::RenderPipeline {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(fs),
            layout: Some(layout),
            vertex: wgpu::VertexState { module: shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState { module: shader, entry_point: Some(fs), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })] }),
            multiview_mask: None,
            cache: None,
        })
    }

    fn blit_bg(&self, u: &wgpu::Buffer, src: &wgpu::TextureView) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.blit_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(src) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        })
    }

    fn ensure_targets(&mut self, w: u32, h: u32) {
        if matches!(&self.targets, Some(t) if t.w == w && t.h == h) { return; }
        let d = &self.device;
        let (qw, qh) = ((w / 4).max(1), (h / 4).max(1));
        let scene = tex(d, w, h, WORK_FORMAT, "scene");
        let quarter = tex(d, qw, qh, WORK_FORMAT, "quarter");
        let tmp = tex(d, qw, qh, WORK_FORMAT, "tmp");
        let blurred = tex(d, qw, qh, WORK_FORMAT, "blurred");
        let final_ = tex(d, w, h, WORK_FORMAT, "final");
        let bg_down = self.blit_bg(&self.u_down, &scene.view);
        let bg_blur_h = self.blit_bg(&self.u_h, &quarter.view);
        let bg_blur_v = self.blit_bg(&self.u_v, &tmp.view);
        let bg_blur_h2 = self.blit_bg(&self.u_h, &blurred.view);
        let bg_present = self.blit_bg(&self.u_present, &final_.view);
        let bg_final = self.blit_bg(&self.u_down, &final_.view);
        let bg_glass = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glass"),
            layout: &self.glass_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.globals.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&quarter.view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&scene.view) },
            ],
        });
        self.targets = Some(Targets { w, h, scene, quarter, tmp, blurred, final_, bg_down, bg_blur_h, bg_blur_v, bg_blur_h2, bg_glass, bg_present, bg_final });
    }

    fn upload<T: Pod>(&mut self, slot: usize, data: &[T]) -> Option<wgpu::Buffer> {
        if data.is_empty() { return None; }
        let bytes: &[u8] = bytemuck::cast_slice(data);
        let need = bytes.len() as u64;
        let fits = matches!(&self.bufs[slot], Some((_, cap)) if *cap >= need);
        if !fits {
            let cap = need.next_power_of_two().max(4096);
            let b = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("instances"), size: cap, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            self.bufs[slot] = Some((b, cap));
        }
        let (b, _) = self.bufs[slot].as_ref().unwrap();
        self.queue.write_buffer(b, 0, bytes);
        Some(b.clone())
    }

    fn sync_atlas(&mut self, atlas: &mut Atlas) {
        if !atlas.dirty { return; }
        atlas.dirty = false;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &self.atlas_tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &atlas.data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(atlas::SIZE), rows_per_image: Some(atlas::SIZE) },
            wgpu::Extent3d { width: atlas::SIZE, height: atlas::SIZE, depth_or_array_layers: 1 },
        );
    }

    /// Draws `frame` into the internal `final` texture (w x h pixels).
    pub fn render(&mut self, frame: &Frame, atlas: &mut Atlas, w: u32, h: u32, scale: f32) {
        self.ensure_targets(w, h);
        self.sync_atlas(atlas);
        let (pw, ph) = crate::gallery::PIC;
        for (n, px) in &frame.pics {
            let mut to = self.pics.tex.as_image_copy();
            to.origin = wgpu::Origin3d { x: *n as u32 % PICS.0 * pw, y: *n as u32 / PICS.0 * ph, z: 0 };
            self.queue.write_texture(to, px, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(pw * 4), rows_per_image: Some(ph) }, wgpu::Extent3d { width: pw, height: ph, depth_or_array_layers: 1 });
        }
        self.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&Globals { size: [w as f32, h as f32], srgb: 0.0, scale }));
        // Blur radius follows screen density so the frost looks the same on every phone.
        let spread = (scale * 0.9).max(1.0);
        self.queue.write_buffer(&self.u_down, 0, bytemuck::bytes_of(&PassU { dir: [0.0, 0.0], srgb: 0.0, _pad: 0.0 }));
        self.queue.write_buffer(&self.u_h, 0, bytemuck::bytes_of(&PassU { dir: [spread, 0.0], srgb: 0.0, _pad: 0.0 }));
        self.queue.write_buffer(&self.u_v, 0, bytemuck::bytes_of(&PassU { dir: [0.0, spread], srgb: 0.0, _pad: 0.0 }));
        let scene_b = self.upload(0, &frame.scene);
        let under_b = self.upload(1, &frame.under);
        let glass_b = self.upload(2, &frame.glass);
        let over_b = self.upload(3, &frame.over);
        let under2_b = self.upload(4, &frame.under2);
        let glass2_b = self.upload(5, &frame.glass2);
        let top_b = self.upload(6, &frame.top);
        let t = self.targets.as_ref().unwrap();
        let mut enc = self.device.create_command_encoder(&Default::default());
        let c = frame.clear;
        let clear = wgpu::Color { r: c[0] as f64, g: c[1] as f64, b: c[2] as f64, a: 1.0 };
        let pass = |enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, load: wgpu::LoadOp<wgpu::Color>| -> wgpu::RenderPass<'static> {
            enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            }).forget_lifetime()
        };
        {
            let mut p = pass(&mut enc, &t.scene.view, wgpu::LoadOp::Clear(clear));
            if let Some(b) = &scene_b {
                p.set_pipeline(&self.shape_pipe);
                p.set_bind_group(0, &self.shape_bg, &[]);
                p.set_vertex_buffer(0, b.slice(..));
                p.draw(0..6, 0..frame.scene.len() as u32);
            }
        }
        if !frame.glass.is_empty() {
            // Two blur rounds, ping-ponging; the result ends in `quarter`.
            let passes = [
                (&t.quarter.view, &t.bg_down, &self.down_pipe),
                (&t.tmp.view, &t.bg_blur_h, &self.blur_pipe),
                (&t.blurred.view, &t.bg_blur_v, &self.blur_pipe),
                (&t.tmp.view, &t.bg_blur_h2, &self.blur_pipe),
                (&t.quarter.view, &t.bg_blur_v, &self.blur_pipe),
            ];
            for (view, bg, pipe) in passes {
                let mut p = pass(&mut enc, view, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
                p.set_pipeline(pipe);
                p.set_bind_group(0, bg, &[]);
                p.draw(0..3, 0..1);
            }
        }
        {
            let mut p = pass(&mut enc, &t.final_.view, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
            p.set_pipeline(&self.copy_pipe);
            p.set_bind_group(0, &t.bg_down, &[]);
            p.draw(0..3, 0..1);
            p.set_pipeline(&self.shape_pipe);
            p.set_bind_group(0, &self.shape_bg, &[]);
            if let Some(b) = &under_b { p.set_vertex_buffer(0, b.slice(..)); p.draw(0..6, 0..frame.under.len() as u32); }
            if let Some(b) = &glass_b {
                p.set_pipeline(&self.glass_pipe);
                p.set_bind_group(0, &t.bg_glass, &[]);
                p.set_vertex_buffer(0, b.slice(..));
                p.draw(0..6, 0..frame.glass.len() as u32);
            }
            if let Some(b) = &over_b {
                p.set_pipeline(&self.shape_pipe);
                p.set_bind_group(0, &self.shape_bg, &[]);
                p.set_vertex_buffer(0, b.slice(..));
                p.draw(0..6, 0..frame.over.len() as u32);
            }
        }
        if !frame.glass2.is_empty() || !frame.top.is_empty() {
            // The finished frame becomes the backdrop of the top glass: copy, blur, then draw on top.
            let passes = [
                (&t.scene.view, &t.bg_final, &self.copy_pipe),
                (&t.quarter.view, &t.bg_down, &self.down_pipe),
                (&t.tmp.view, &t.bg_blur_h, &self.blur_pipe),
                (&t.blurred.view, &t.bg_blur_v, &self.blur_pipe),
                (&t.tmp.view, &t.bg_blur_h2, &self.blur_pipe),
                (&t.quarter.view, &t.bg_blur_v, &self.blur_pipe),
            ];
            for (view, bg, pipe) in passes {
                let mut p = pass(&mut enc, view, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
                p.set_pipeline(pipe);
                p.set_bind_group(0, bg, &[]);
                p.draw(0..3, 0..1);
            }
            let mut p = pass(&mut enc, &t.final_.view, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
            p.set_pipeline(&self.copy_pipe);
            p.set_bind_group(0, &t.bg_down, &[]);
            p.draw(0..3, 0..1);
            p.set_pipeline(&self.shape_pipe);
            p.set_bind_group(0, &self.shape_bg, &[]);
            if let Some(b) = &under2_b { p.set_vertex_buffer(0, b.slice(..)); p.draw(0..6, 0..frame.under2.len() as u32); }
            if let Some(b) = &glass2_b {
                p.set_pipeline(&self.glass_pipe);
                p.set_bind_group(0, &t.bg_glass, &[]);
                p.set_vertex_buffer(0, b.slice(..));
                p.draw(0..6, 0..frame.glass2.len() as u32);
            }
            if let Some(b) = &top_b {
                p.set_pipeline(&self.shape_pipe);
                p.set_bind_group(0, &self.shape_bg, &[]);
                p.set_vertex_buffer(0, b.slice(..));
                p.draw(0..6, 0..frame.top.len() as u32);
            }
        }
        self.queue.submit([enc.finish()]);
    }

    /// iOS's frame (RGBA, `w` x `h`), shown from the next `present` on.
    pub fn set_screen(&mut self, w: u32, h: u32, px: &[u8]) {
        if !matches!(&self.screen, Some((t, _)) if t.tex.width() == w && t.tex.height() == h) {
            let t = tex(&self.device, w, h, WORK_FORMAT, "ios screen");
            let bg = self.blit_bg(&self.u_present, &t.view);
            self.screen = Some((t, bg));
        }
        let t = &self.screen.as_ref().unwrap().0;
        self.queue.write_texture(t.tex.as_image_copy(), px, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) }, t.tex.size());
    }

    pub fn clear_screen(&mut self) { self.screen = None; }

    /// Copies the last rendered frame to a screen (swapchain) view.
    pub fn present(&mut self, view: &wgpu::TextureView, format: wgpu::TextureFormat) {
        if !matches!(&self.present_pipe, Some((f, _)) if *f == format) {
            let p = Self::blit_pipe(&self.device, &self.blit_shader, &self.blit_layout, "fs_copy", format, None);
            self.present_pipe = Some((format, p));
        }
        self.queue.write_buffer(&self.u_present, 0, bytemuck::bytes_of(&PassU { dir: [0.0, 0.0], srgb: if format.has_srgb_suffix() { 1.0 } else { 0.0 }, _pad: 0.0 }));
        let Some(t) = &self.targets else { return };
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            p.set_pipeline(&self.present_pipe.as_ref().unwrap().1);
            let screen = self.screen.as_ref().filter(|_| !self.hide_screen);
            if screen.is_some() && (crate::firmware::current().ipad() || crate::firmware::current().duo()) {
                let (x, y, w, h) = crate::ios::ipad_viewport(t.w as i32, t.h as i32);
                p.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
            }
            p.set_bind_group(0, screen.map_or(&t.bg_present, |s| &s.1), &[]);
            p.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
    }

    /// Reads the last rendered frame back as RGBA8 (for screenshots).
    pub fn read_final(&self) -> (u32, u32, Vec<u8>) {
        let t = self.targets.as_ref().expect("render first");
        let row = (t.w * 4).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * t.h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &t.final_.tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(t.h) } },
            wgpu::Extent3d { width: t.w, height: t.h, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let data = buf.slice(..).get_mapped_range().expect("map");
        let mut out = Vec::with_capacity((t.w * t.h * 4) as usize);
        for y in 0..t.h { out.extend_from_slice(&data[(y * row) as usize..(y * row + t.w * 4) as usize]); }
        (t.w, t.h, out)
    }
}
