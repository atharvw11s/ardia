#!/usr/bin/env bash
set -uo pipefail
out=0
no-vertex-storage/run.sh
cargo clippy --locked -p gpui_linux --all-targets -- -D warnings > clippy.log 2>&1 || out=1
grep -E "^(error|warning: unused)|gpui_wgpu/src" clippy.log | head -30
cargo test --locked -p gpui_linux > gpui.log 2>&1 || out=1
grep -E "^error|FAILED|panicked|test result" gpui.log | head -30
(cd third_party/gpui/gpui_wgpu && cargo test --lib vertex_storage) > wgpu.log 2>&1 || echo "gpui_wgpu's own tests: $(tail -1 wgpu.log)"
grep -E "^error|vertex_storage|test result" wgpu.log | head
lib=$(CARGO_INCREMENTAL=0 scripts/linux/build-gpui.sh app-lib --cpu x64 --profile ci-package --target-dir "$PWD/target" 2> build.log | tail -1); tail -3 build.log
echo "built $lib"
mkdir -p bins; cp "$lib" bins/libardia_app.so; tar -C bins --zstd -cf bins.tar.zst libardia_app.so
AFTER_BINS=$PWD/bins.tar.zst no-vertex-storage/run.sh
cp bins.tar.zst no-vertex-storage/out/; cp clippy.log gpui.log wgpu.log no-vertex-storage/out/; tar -C no-vertex-storage -czf no-vertex-storage/out.tgz out
echo "checks result $out"
