// Liquid Glass lens, ported to WGSL from the AGSL lens of QWEA0/Liquid-Glass-Android (MIT,
// Copyright (c) 2025-2026 pandadog): SDF bevel with an inverse-power slope, inward refraction,
// per-channel dispersion, vibrancy, per-pixel adaptive tint and the two-lobe rim specular.
struct Globals { size: vec2<f32>, srgb: f32, scale: f32 };
@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var blurred: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var sharp: texture_2d<f32>;

struct Inst {
  @location(0) rect: vec4<f32>,    // x, y, w, h in pixels
  @location(1) tint: vec4<f32>,    // glass body colour, alpha = amount (0 = adaptive tint)
  @location(2) params: vec4<f32>,  // radius, refraction (px), frost (0 sharp .. 1 blurred), opacity
  @location(3) extra: vec4<f32>,   // bevel (px), dispersion, specular, press
};

struct VOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) local: vec2<f32>,
  @location(1) half: vec2<f32>,
  @location(2) tint: vec4<f32>,
  @location(3) params: vec4<f32>,
  @location(4) extra: vec4<f32>,
};

@vertex
fn vs(@builtin(vertex_index) vi: u32, i: Inst) -> VOut {
  var corners = array<vec2<f32>, 6>(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0));
  let p = i.rect.xy + corners[vi] * i.rect.zw;
  var o: VOut;
  o.pos = vec4(p.x / g.size.x * 2.0 - 1.0, 1.0 - p.y / g.size.y * 2.0, 0.0, 1.0);
  o.half = i.rect.zw * 0.5;
  o.local = p - (i.rect.xy + o.half);
  o.tint = i.tint;
  o.params = i.params;
  o.extra = i.extra;
  return o;
}

fn sdbox(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
  let q = abs(p) - b + vec2(r);
  return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn backdrop(px: vec2<f32>, frost: f32) -> vec3<f32> {
  let uv = clamp(px / g.size, vec2(0.0), vec2(1.0));
  let b = textureSampleLevel(blurred, samp, uv, 0.0).rgb;
  let s = textureSampleLevel(sharp, samp, uv, 0.0).rgb;
  return mix(s, b, frost);
}

fn luma(c: vec3<f32>) -> f32 { return dot(c, vec3(0.2126, 0.7152, 0.0722)); }

@fragment
fn fs(v: VOut) -> @location(0) vec4<f32> {
  let r = min(v.params.x, min(v.half.x, v.half.y));
  let d = sdbox(v.local, v.half, r);
  // Coverage: 1.5 px anti-aliased edge.
  let cov = clamp(0.5 - d / 1.5, 0.0, 1.0);
  if (cov <= 0.004) { discard; }

  // Outward normal from the SDF gradient.
  var n = vec2(sdbox(v.local + vec2(1.0, 0.0), v.half, r) - sdbox(v.local - vec2(1.0, 0.0), v.half, r),
               sdbox(v.local + vec2(0.0, 1.0), v.half, r) - sdbox(v.local - vec2(0.0, 1.0), v.half, r));
  let nl = length(n);
  n = select(vec2(0.0, -1.0), n / nl, nl > 0.0001);

  // Thickness profile: t = 1 flat middle, 0 at the rim. Inverse-power slope (falloff 2):
  // most of the bending sits in the outer pixels, with a soft magnifying tail inside.
  let press = v.extra.w;
  let bevel = max(v.extra.x, 1.0);
  let t = clamp(-d / bevel, 0.0, 1.0);
  let gB = pow(5.0, -2.0);
  let slope = (pow(1.0 + 4.0 * t, -2.0) - gB) / (1.0 - gB);

  // Inward refraction like iOS: the rim shows a compressed mirror of what lies inside.
  let refr = v.params.y * (1.0 + 0.6 * press);
  let offset = n * (-slope * refr);
  // Dispersion: blue bends most, so the rim gets spectral fringes.
  let disp = v.extra.y;
  let base = v.pos.xy;
  let frost = v.params.z;
  var col = vec3(backdrop(base + offset * (1.0 - disp * slope), frost).r,
                 backdrop(base + offset, frost).g,
                 backdrop(base + offset * (1.0 + disp * slope), frost).b);

  // Vibrancy: low-saturation pixels gain more, bright ones are protected.
  let sat = 1.45;
  let lum = luma(col);
  let satNow = max(col.r, max(col.g, col.b)) - min(col.r, min(col.g, col.b));
  let room = 1.0 - smoothstep(0.2, 0.85, satNow);
  let hl = 1.0 - smoothstep(0.75, 0.98, lum);
  col = clamp(mix(vec3(lum), col, 1.0 + (sat - 1.0) * mix(0.3, 1.0, room * hl)), vec3(0.0), vec3(1.0));

  // Regular material: per-pixel adaptive tint (lighten on dark, darken on light).
  let e = smoothstep(0.35, 0.75, luma(col));
  col = mix(col, vec3(1.0 - e), 0.14 + 0.08 * e);
  // Tinted glass as a coloured medium: absorption plus a little scattering.
  if (v.tint.a > 0.002) {
    let lt = luma(col);
    let absorbed = col * mix(vec3(1.0), v.tint.rgb, 0.85);
    let scattered = v.tint.rgb * (0.38 * (1.0 - lt));
    col = mix(col, clamp(absorbed + scattered, vec3(0.0), vec3(1.0)), v.tint.a);
    // Prominent glass (strong tint, like iOS filled buttons): the colour itself glows through.
    col = mix(col, v.tint.rgb, max(v.tint.a - 0.5, 0.0) * 1.3);
  }

  // Specular: two symmetric lobes along the light direction (lit side and inner wall),
  // a 1 px hairline on the rim and a soft inward glow on the lit side only.
  let light = normalize(vec2(0.45, 0.89)); // light from the top-left
  let facing = dot(n, -light);
  let lobeF = pow(max(facing, 0.0), 4.5);
  let lobeB = pow(max(-facing, 0.0), 4.5);
  let s = g.scale;
  let bandW = clamp(bevel * 0.3, 2.0 * s, 6.0 * s);
  let glowIn = clamp((-d - 1.0 * s) / (2.0 * s), 0.0, 1.0);
  let glow = glowIn * pow(clamp(1.0 - (-d - 3.0 * s) / bandW, 0.0, 1.0), 1.5) * cov;
  let hair = clamp(1.0 - abs(d + 1.0 * s) / (2.0 * s), 0.0, 1.0) * cov;
  let spec = (hair * 0.70 * (lobeF + lobeB) + glow * 0.10 * lobeF) * v.extra.z * (1.0 - 0.35 * press);
  col = clamp(col + vec3(spec), vec3(0.0), vec3(1.0));

  let a = cov * v.params.w;
  return vec4(col * a, a);
}
