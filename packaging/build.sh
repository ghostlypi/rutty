#!/bin/bash
# Builds rutty, rutty-view and the bundled Zellij for one kind of processor and puts them into
# dist/ as .tar.gz, .deb and .rpm: packaging/build.sh amd64|arm64|riscv64
#
# Runs as root in a throwaway ubuntu:22.04 container, on amd64: ./package.sh starts one, and so does
# JitHub. That system is old on purpose: programs run on the glibc they were built with, or a newer one.
# KEEP: a directory for what can be used again. JOBS: how many compilers to run at once.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
arch=${1:?which processor?}
case $arch in
  amd64) cpu=x86_64 rust=x86_64-unknown-linux-gnu ;;
  arm64) cpu=aarch64 rust=aarch64-unknown-linux-gnu ;;
  riscv64) cpu=riscv64 rust=riscv64gc-unknown-linux-gnu ;;
  *) echo "cannot build for $arch" >&2; exit 1 ;;
esac
tools=$cpu-linux-gnu
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
keep=${KEEP:-$root/target/packages}
export CARGO_BUILD_JOBS=${JOBS:-$(nproc)} CMAKE_BUILD_PARALLEL_LEVEL=${JOBS:-$(nproc)} DEBIAN_FRONTEND=noninteractive LANG=C.UTF-8
step() { echo "== $arch: $*"; }

step tools
apt-get -qq update
[ "$arch" = amd64 ] && more=() || more=("crossbuild-essential-$arch" qemu-user)
apt-get -qq install --no-install-recommends build-essential ca-certificates curl cmake perl pkg-config rpm desktop-file-utils "${more[@]}" > /dev/null
export CARGO_HOME=$keep/cargo RUSTUP_HOME=$keep/rustup PATH=$keep/cargo/bin:$PATH
mkdir -p "$keep"
zellij_rust=$(sed -n 's/^channel = "\(.*\)"/\1/p' zellij/rust-toolchain.toml)
RUST=1.100.1
( flock 9
  command -v rustup > /dev/null || curl -sSf https://sh.rustup.rs | sh -s -- -qy --no-modify-path --profile minimal --default-toolchain none
  for r in "$RUST" "$zellij_rust"; do rustup -q toolchain install --no-self-update --profile minimal --target "$rust" "$r"; done
) 9> "$keep/lock" 2> "$keep/rustup-$arch.log" || { cat "$keep/rustup-$arch.log"; exit 1; }

name=$(echo "$rust" | tr a-z- A-Z_)
export "CARGO_TARGET_${name}_LINKER=$tools-gcc" CARGO_TARGET_DIR=$keep/$arch
if [ "$arch" != amd64 ]; then
  # An emulator of the processor runs the tests.
  export "CARGO_TARGET_${name}_RUNNER=qemu-$cpu -L /usr/$tools"
  run=("qemu-$cpu" -L "/usr/$tools")
else
  run=()
fi
export RUSTFLAGS="--remap-path-prefix=$root=/usr/src/rutty --remap-path-prefix=$CARGO_HOME=/usr/src/cargo"

step rutty and rutty-view
cargo "+$RUST" build --release --locked --target "$rust"
step tests
# The emulator and the viewer here; rutty's own need fonts and a screen, see ci.sh.
cargo "+$RUST" test --locked --target "$rust" -p rutty-term -p rutty-view --no-fail-fast > "$keep/tests-$arch.log" 2>&1 || { tail -60 "$keep/tests-$arch.log"; echo "$arch: tests FAILED"; exit 1; }
grep '^test result' "$keep/tests-$arch.log"
step Zellij
(cd zellij && CARGO_TARGET_DIR=$keep/$arch-zellij cargo "+$zellij_rust" build --release --locked --target "$rust")

step packages
stage=$keep/stage-$arch
rm -rf "$stage"
u=$stage/usr
install -Dpm755 -t "$u/bin" "$keep/$arch/$rust/release/"{rutty,rutty-view}
install -Dpm755 -t "$u/lib/rutty" "$keep/$arch-zellij/$rust/release/zellij"
"$tools-strip" "$u/bin/"* "$u/lib/rutty/zellij"
install -Dpm644 -t "$u/share/applications" assets/rutty.desktop
install -Dpm644 assets/rutty-circle.svg "$u/share/icons/hicolor/scalable/apps/rutty.svg"
install -Dpm644 -t "$u/share/metainfo" assets/rutty.metainfo.xml
install -Dpm644 -t "$u/share/doc/rutty" README.md docs/*.md LICENSE
install -Dpm644 zellij/LICENSE.md "$u/share/doc/rutty/LICENSE-zellij.md"
desktop-file-validate "$u/share/applications/rutty.desktop"
for p in bin/rutty bin/rutty-view lib/rutty/zellij; do "${run[@]}" "$u/$p" --version; done
# What it was built with is what it needs at least.
glibc=$("$tools-objdump" -T "$u/bin/"* "$u/lib/rutty/zellij" | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1 | cut -d_ -f2)

mkdir -p dist
dist=$root/dist
tar czf "$dist/rutty-$version-linux-$arch.tar.gz" -C "$u" --owner=0 --group=0 --transform "s,^\.,rutty-$version-linux-$arch," .

deb=$stage/deb
mkdir -p "$deb/DEBIAN"
cp -a "$u" "$deb/usr"
sed -e "s/@VERSION@/$version/; s/@ARCH@/$arch/; s/@GLIBC@/$glibc/; s/@SIZE@/$(du -sk "$u" | cut -f1)/" packaging/debian/control > "$deb/DEBIAN/control"
install -Dpm644 packaging/debian/copyright "$deb/usr/share/doc/rutty/copyright"
dpkg-deb --root-owner-group -Zxz --build "$deb" "$dist/rutty_${version}-1_$arch.deb" > /dev/null

rpmbuild -bb --quiet --target "$cpu" --define "_topdir $stage/rpm" --define "_rpmdir $dist" --define "_rpmfilename %%{NAME}-%%{VERSION}-%%{RELEASE}.%%{ARCH}.rpm" \
  --define "rutty_version $version" --define "rutty_tree $u" packaging/rutty.spec
rm -rf "$stage"
step "done, for glibc $glibc and later"
ls -lh "$dist" | grep -E "$version.*($arch|$cpu)"
