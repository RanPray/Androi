// Written after what Mesa's KosmicKrisp compiler prints (nir_to_msl.c, MIT).
#include <metal_stdlib>
using namespace metal;
struct VertexOut { float4 gl_Position [[position]]; float4 vary_00 [[user(vary_00)]]; };
struct FragmentIn { float4 vary_00 [[user(vary_00)]]; };
struct FragmentOut { float4 color_0 [[color(0)]]; };
struct Buffer { uint64_t contents[1]; };
struct SamplerTable { sampler handles[4096]; };
fragment FragmentOut main_entrypoint(
float4 gl_FragCoord [[position]],
FragmentIn in [[stage_in]],
constant Buffer &buf0 [[buffer(0)]],
constant SamplerTable &sampler_table [[buffer(1)]]
)
{
FragmentOut out = {};
ulong t0; ulong t1; ulong t2; ulong t3; ulong t4; ushort t6; sampler t7; float4 t8; float4 t9; texture2d<float> t5; texture_buffer<uint> t63; uint4 t64;
t0 = (ulong)&buf0.contents[0];
t1 = t0 + as_type<ulong>(ulong(192ul));
t2 = *(constant ulong*)(t1);
t3 = t2 + 64ul;
t63 = *(constant texture_buffer<uint>*)t3;
t64 = t63.read(uint(gl_FragCoord.x));
out.color_0 = float4(t64);
return out;
}
