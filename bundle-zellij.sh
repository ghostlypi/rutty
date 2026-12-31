#!/bin/sh
# Builds the Zellij that rutty bundles, from the submodule zellij/, into bundle/, for running rutty
# from the source tree. The packages build their own, see packaging/build.sh.
# Can be dropped, along with bundle/ and zellij/, once a Zellij release has what we added.
set -eu
cd "$(dirname "$0")"
root=$PWD
perl -MIPC::Cmd -MFindBin -MTime::Piece -MExtUtils::MM::Utils -e 1 2>/dev/null || {
    echo "Perl modules for building OpenSSL are missing. On Fedora: sudo dnf install perl-core" >&2
    exit 1
}
[ -e zellij/Cargo.toml ] || { echo "run: git submodule update --init zellij" >&2; exit 1; }
cd zellij
target=${CARGO_TARGET_DIR:-$root/target/zellij}
CARGO_TARGET_DIR=$target cargo build --release --locked
mkdir -p "$root/bundle"
install -m755 "$target/release/zellij" "$root/bundle/zellij.new"
mv "$root/bundle/zellij.new" "$root/bundle/zellij" # safe while the old one is running
cp LICENSE.md "$root/bundle/LICENSE-zellij.md"
echo "bundled $("$root/bundle/zellij" --version), $(git describe --tags --always)"
