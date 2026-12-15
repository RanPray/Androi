// Full-screen passes: downsample, separable Gaussian blur, and the final copy to the screen.
struct Pass { dir: vec2<f32>, srgb: f32, _pad: f32 };
@group(0) @binding(0) var<uniform> u: Pass;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct VOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex
fn vs(@builtin(vertex_index) vi: u32) -> VOut {
  let x = f32((vi << 1u) & 2u);
  let y = f32(vi & 2u);
  var o: VOut;
  o.pos = vec4(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
  o.uv = vec2(x, y);
  return o;
}

// 9-tap Gaussian folded into 5 bilinear taps.
@fragment
fn fs_blur(v: VOut) -> @location(0) vec4<f32> {
  let t = u.dir / vec2<f32>(textureDimensions(src));
  var c = textureSampleLevel(src, samp, v.uv, 0.0) * 0.2270270270;
  c += textureSampleLevel(src, samp, v.uv + t * 1.3846153846, 0.0) * 0.3162162162;
  c += textureSampleLevel(src, samp, v.uv - t * 1.3846153846, 0.0) * 0.3162162162;
  c += textureSampleLevel(src, samp, v.uv + t * 3.2307692308, 0.0) * 0.0702702703;
  c += textureSampleLevel(src, samp, v.uv - t * 3.2307692308, 0.0) * 0.0702702703;
  return c;
}

// 4x downsample: average of four bilinear taps = a 4x4 box, so thin text never aliases into blocks.
@fragment
fn fs_down(v: VOut) -> @location(0) vec4<f32> {
  let t = 1.0 / vec2<f32>(textureDimensions(src));
  var c = textureSampleLevel(src, samp, v.uv + t * vec2(-1.0, -1.0), 0.0);
  c += textureSampleLevel(src, samp, v.uv + t * vec2(1.0, -1.0), 0.0);
  c += textureSampleLevel(src, samp, v.uv + t * vec2(-1.0, 1.0), 0.0);
  c += textureSampleLevel(src, samp, v.uv + t * vec2(1.0, 1.0), 0.0);
  return c * 0.25;
}

// Copy; when the target stores sRGB, undo the encoding the hardware will apply.
@fragment
fn fs_copy(v: VOut) -> @location(0) vec4<f32> {
  let c = textureSampleLevel(src, samp, v.uv, 0.0);
  if (u.srgb > 0.5) { return vec4(pow(c.rgb, vec3(2.2)), c.a); }
  return c;
}
