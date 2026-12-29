// Written after what Mesa's KosmicKrisp compiler prints (nir_to_msl.c, MIT).
#include <metal_stdlib>
using namespace metal;
struct VertexOut { float4 gl_Position [[position]]; float4 vary_00 [[user(vary_00)]]; };
struct FragmentIn { float4 vary_00 [[user(vary_00)]]; };
struct FragmentOut { float4 color_0 [[color(0)]]; };
struct Buffer { uint64_t contents[1]; };
struct SamplerTable { sampler handles[4096]; };
kernel void main_entrypoint(
uint3 gl_GlobalInvocationID [[thread_position_in_grid]],
constant Buffer &buf0 [[buffer(0)]],
constant SamplerTable &sampler_table [[buffer(1)]]
)
{
ulong t0 = (ulong)&buf0.contents[0];
ulong t2 = *(constant ulong*)(t0 + 192ul);
texture2d<float> t5; texture2d<float, access::read_write, memory_coherence_device> t6;
t5 = *(constant texture2d<float>*)(t2 + 64ul);
t6 = *(constant texture2d<float, access::read_write, memory_coherence_device>*)(t2 + 128ul);
sampler t7 = sampler_table.handles[*(constant ushort*)(t2 + 72ul)];
t6.write(t5.sample(t7, float2(gl_GlobalInvocationID.xy) * 0.01, level(0.0)), gl_GlobalInvocationID.xy);
}
