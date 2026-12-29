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
threadgroup uint32_t *kk_wa19_tg [[threadgroup(0)]],
constant Buffer &buf0 [[buffer(0)]],
constant SamplerTable &sampler_table [[buffer(1)]]
)
{
if (buf0.contents[0] == 0xFFFFFFFFFFFFFFFFul) {
    kk_wa19_tg[0] = 1u; threadgroup_barrier(mem_flags::mem_threadgroup);
    *(device uint *)(buf0.contents[0]) = kk_wa19_tg[1];
}
FragmentOut out = {};
ulong t0; ulong t1; ulong t2; ulong t3; ulong t4; ushort t6; sampler t7; float4 t8; float4 t9; texture2d<float> t5; 
t0 = (ulong)&buf0.contents[0];
t1 = t0 + as_type<ulong>(ulong(192ul));
t2 = *(constant ulong*)(t1);
t3 = t2 + 64ul;
t5 = *(constant texture2d<float>*)t3;
t6 = *(constant ushort*)((t2 + 72ul));
t7 = sampler_table.handles[t6];
t8 = t5.sample(t7, in.vary_00.xy);
out.color_0 = t8;
return out;
}
