#!/bin/sh
# Builds an RPM into dist/. Needs rpm-build, cargo and, for the first time, ./bundle-zellij.sh.
set -eu
cd "$(dirname "$0")"
[ -x bundle/zellij ] || { echo "run ./bundle-zellij.sh first" >&2; exit 1; }
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
top=$PWD/target/rpm
rm -rf "$top/BUILD" "$top/SOURCES" "$top/RPMS"
mkdir -p "$top/SOURCES" dist
cargo fetch --locked # the build itself is offline
tar czf "$top/SOURCES/rutty-$version.tar.gz" --transform "s,^,rutty-$version/," --owner=0 --group=0 \
    --exclude=target --exclude=.git --exclude=term/compare --exclude=term/tests Cargo.toml Cargo.lock build.rs README.md LICENSE docs src term view assets bundle
CARGO_TARGET_DIR=$top/cargo rpmbuild -bb --quiet --define "_topdir $top" --define "rutty_version $version" packaging/rutty.spec
cp "$top"/RPMS/x86_64/rutty-"$version"-*.rpm dist/
ls -lh dist/rutty-"$version"-*.rpm
