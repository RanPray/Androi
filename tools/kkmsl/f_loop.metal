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
ulong t0; ulong t1; ulong t2; ulong t3; ulong t4; ushort t6; sampler t7; float4 t8; float4 t9; texture2d<float> t5; int t30; float4 t31;
t0 = (ulong)&buf0.contents[0];
t1 = t0 + as_type<ulong>(ulong(192ul));
t2 = *(constant ulong*)(t1);
t30 = 0; t31 = float4(0.0);
for (;;) {
if (t30 >= *(constant int*)((t2 + 16ul))) break;
t3 = t2 + 64ul;
t5 = *(constant texture2d<float>*)t3;
t6 = *(constant ushort*)((t2 + 72ul));
t7 = sampler_table.handles[t6];
t8 = t5.sample(t7, in.vary_00.xy);
t31 = t31 + t8;
t30 = t30 + 1;
}
out.color_0 = t31;
return out;
}
