#!/usr/bin/env bash
# Standalone compiler experiment. The shipping workspace does not link
# against any foreign objects or the Halide runtime from this directory.
set -euo pipefail
root=$PWD
source_dir="$root/crates/canvas/lab"
mkdir -p "$RUNNER_TEMP/lab"
{
  echo 'Unpaced single-threaded CPU kernels, synthetic data, shared Linux VM'
  git rev-parse HEAD
  rustc -Vv
  clang++-18 --version
  ispc --version
  lscpu | grep -E '^(Architecture|Model name|CPU\(s\)|CPU max MHz):'
} | tee environment.txt
cd "$RUNNER_TEMP/lab"
flags=(-O3 -std=c++17 -fno-exceptions -fno-rtti)
link=(--cfg lab_spmd -C link-arg="$RUNNER_TEMP/lab/cpp.o" -C link-arg="$RUNNER_TEMP/lab/spmd.o")
if [[ $(uname -m) == x86_64 ]]; then
  grep -qw avx2 /proc/cpuinfo
  flags+=(-mavx2)
  ispc_target=avx2-i32x8
else
  ispc_target=neon-i32x4
fi
clang++-18 "${flags[@]}" -c "$source_dir/compare.cpp" -o cpp.o
ispc -O3 --pic --target="$ispc_target" "$source_dir/compare.ispc" -o spmd.o
if [[ $(uname -m) == x86_64 ]]; then
  inc=$(dirname "$(find "$RUNNER_TEMP/halide" -name Halide.h -print -quit)")
  lib=$(dirname "$(find "$RUNNER_TEMP/halide" -name libHalide.so -print -quit)")
  test -f "$inc/Halide.h" && test -e "$lib/libHalide.so"
  clang++-18 -std=c++17 -O2 "$source_dir/schedule.cpp" -I"$inc" -L"$lib" \
    -Wl,-rpath,"$lib" -lHalide -lpthread -ldl -o schedule
  ./schedule
  clang++-18 -std=c++17 -O3 -I. -I"$inc" -c "$source_dir/bridge.cpp" -o bridge.o
  link+=(--cfg lab_full -C link-arg="$RUNNER_TEMP/lab/bridge.o" -C link-arg="$RUNNER_TEMP/lab/halide_filter.a")
  echo 'Halide 19.0.0 AOT, host feature detection' >> "$root/environment.txt"
fi
cd "$root"
for config in baseline native; do
  opt=(-C opt-level=3 -C codegen-units=1)
  if [[ $config == native ]]; then opt+=(-C target-cpu=native); fi
  rustc --edition=2024 "$source_dir/compare.rs" "${opt[@]}" \
    "${link[@]}" -C link-arg=-lstdc++ -C link-arg=-lpthread -C link-arg=-ldl \
    -o "$RUNNER_TEMP/comparison"
  "$RUNNER_TEMP/comparison" | tee "$config.tsv"
done
rustfmt --edition=2024 crates/canvas/lab/compare.rs
git diff -- crates/canvas > laboratory.patch
