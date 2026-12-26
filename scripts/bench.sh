#!/bin/sh
cd "$(dirname "$0")/.." || exit 1
RUSTFLAGS="-C target-cpu=native" cargo +nightly bench --features "simd" --bench tokeniser
