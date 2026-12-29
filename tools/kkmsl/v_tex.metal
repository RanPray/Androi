// Written after what Mesa's KosmicKrisp compiler prints (nir_to_msl.c, MIT).
#include <metal_stdlib>
using namespace metal;
struct VertexOut { float4 gl_Position [[position]]; float4 vary_00 [[user(vary_00)]]; };
struct FragmentIn { float4 vary_00 [[user(vary_00)]]; };
struct FragmentOut { float4 color_0 [[color(0)]]; };
struct Buffer { uint64_t contents[1]; };
struct SamplerTable { sampler handles[4096]; };
vertex VertexOut main_entrypoint(
uint gl_VertexID [[vertex_id]],
constant Buffer &buf0 [[buffer(0)]],
constant SamplerTable &sampler_table [[buffer(1)]]
)
{
VertexOut out = {};
ulong t0 = (ulong)&buf0.contents[0];
ulong t2 = *(constant ulong*)(t0 + 192ul);
ulong t3 = *(constant ulong*)(t0 + 64ul);
float4 t4 = float4(*(constant packed_float4*)(t3 + ulong(gl_VertexID * 16u)));
texture2d<float> t5 = *(constant texture2d<float>*)(t2 + 64ul); sampler t7 = sampler_table.handles[*(constant ushort*)(t2 + 72ul)]; out.gl_Position = t4; out.vary_00 = t5.sample(t7, t4.xy, level(0.0)); return out;
}
