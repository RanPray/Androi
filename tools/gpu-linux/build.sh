#!/bin/bash
# Builds the GPU host (androgpu/reims) for this Linux machine into tools/gpu-linux/out, where
# tools/ui_test.py runs it on lavapipe: iOS's GPU path without a phone. The NDK calls of its
# display link are stubs here (android/ndk_stub.h), so its pictures go over androk's panel socket.
set -eu
cd "$(dirname "$0")/../.."
G=$PWD/androgpu/reims R=$PWD/androgpu/reims/work/src/reims-vgpu O=$PWD/tools/gpu-linux/out
$G/scripts/gpu-sources.sh reims-vgpu metal2vulkan
mkdir -p "$O"
(cd "$R" && cargo rustc --release -p reims-vgpu-c --lib --crate-type cdylib --no-default-features --features vulkan -- \
    -C link-arg=-Wl,-soname,libreims_vgpu.so)
cp "$R/target/release/libreims_vgpu_c.so" "$O/libreims_vgpu.so"
strip --strip-debug "$O/libreims_vgpu.so"
g++ -std=c++20 -O2 -g -Wall -Wextra -Wno-unused-parameter -I tools/gpu-linux -I "$R/crates/reims-vgpu-graphics/include" \
    -I "$R/crates/reims-vgpu-c/include" -I "$R/guest/kext/src" -I "$G/kernel" "$G/gpu/host/gpu-host.cpp" \
    -o "$O/gpu-host" -L "$O" -lreims_vgpu -Wl,-rpath,'$ORIGIN'
