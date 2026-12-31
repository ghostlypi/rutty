#!/bin/sh
# Builds the packages into dist/, with podman: ./package.sh [amd64] [arm64] [riscv64], or all three.
# The first time takes a while; target/packages keeps what can be used again.
set -eu
cd "$(dirname "$0")"
[ -e term/Cargo.toml ] && [ -e view/Cargo.toml ] && [ -e zellij/Cargo.toml ] || { echo "run: git submodule update --init" >&2; exit 1; }
[ $# -gt 0 ] || set -- amd64 arm64 riscv64
mkdir -p dist target/packages
for arch; do
    # The build may write into its copy of the source, but not into yours.
    podman run --rm --security-opt label=disable -v "$PWD:/src:O" -v "$PWD/dist:/src/dist" -v "$PWD/target/packages:/keep" \
        -e KEEP=/keep -e JOBS="${JOBS:-}" docker.io/library/ubuntu:22.04 /src/packaging/build.sh "$arch"
done
