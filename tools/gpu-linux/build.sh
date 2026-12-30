#!/bin/bash
# Builds the GPU host (androgpu/reims) for this Linux machine into tools/gpu-linux/out, where
# tools/ui_test.py runs it on lavapipe: iOS's GPU path without a phone. The NDK calls of its
# display link are stubs here (android/ndk_stub.h), so its pictures go over androk's panel socket.
set -eu
cd "$(dirname "$0")/../.."
G=$PWD/androgpu/reims R=$PWD/androgpu/reims/work/src/reims-vgpu O=$PWD/tools/gpu-linux/out
$G/scripts/gpu-sources.sh reims-vgpu metal2vulkan
mkdir -p "$O"
(cd "$R" && cargo rustc --release -p reims-vgpu-c --lib --crate-type cdylib --no-default-features -- \
    -C link-arg=-Wl,-soname,libreims_vgpu.so)
cp "$R/target/release/libreims_vgpu_c.so" "$O/libreims_vgpu.so"
strip --strip-debug "$O/libreims_vgpu.so"
# metal2vulkan's own test driver: lavapipe without the extensions named in M2V_SHIM_HIDE (here a list), for ui_test.py's GPU_HIDE.
M=$G/work/src/metal2vulkan
sed -i "s/&& (also.is_none() || name.and_then(|n| n.to_str().ok()) != also.as_deref())/\&\& !also.iter().flat_map(|a| a.split(',')).any(|a| name.and_then(|n| n.to_str().ok()) == Some(a))/" \
    "$M/crates/metal2vulkan-devtools/examples/icd_shim/hide.rs"
# Its driver with a type that only says it is not coherent becomes one whose missed flushes show.
cp tools/gpu-linux/incoherent_icd.rs "$M/crates/metal2vulkan-devtools/examples/cached_types_incoherent_icd.rs"
(cd "$R" && cargo build --manifest-path "$M/Cargo.toml" --target-dir "$R/target" -p metal2vulkan-devtools --example no_feedback_loop_icd --example cached_types_incoherent_icd)
cp "$R/target/debug/examples/libno_feedback_loop_icd.so" "$R/target/debug/examples/libcached_types_incoherent_icd.so" "$O/"
g++ -std=c++20 -O2 -g -Wall -Wextra -Wno-unused-parameter -I tools/gpu-linux -I "$R/crates/reims-vgpu-graphics/include" \
    -I "$R/crates/reims-vgpu-c/include" -I "$R/guest/kext/src" -I "$G/kernel" "$G/gpu/host/gpu-host.cpp" \
    -o "$O/gpu-host" -L "$O" -lreims_vgpu -Wl,-rpath,'$ORIGIN'
