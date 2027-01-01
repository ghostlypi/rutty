#!/bin/bash
# Builds the Mac app into dist/, as an .app in a .dmg. See BUILD.md.
#
#   ./package-mac.sh [kosmickrisp] [moltenvk]     both, unless named
#
#   kosmickrisp   Apple silicon, macOS 26 and later
#   moltenvk      Intel and Apple silicon, macOS 12 and later
#
# SIGN: a "Developer ID Application" identity; without it the app is only signed for this Mac.
# NOTARY: a profile saved with `xcrun notarytool store-credentials`, to have Apple notarize it.
# ZELLIJ=0: leave Zellij out. JOBS: how many compilers to run at once. KEEP: what can be used again.
set -euo pipefail
cd "$(dirname "$0")"
root=$PWD
die() { echo "package-mac.sh: $*" >&2; exit 1; }
step() { echo "== $*"; }

[ "$(uname -s)" = Darwin ] || die "this needs a Mac; ./package.sh makes the Linux packages"
xcode-select -p > /dev/null 2>&1 || die "run: xcode-select --install"
drivers=("$@")
[ $# -gt 0 ] || drivers=(kosmickrisp moltenvk)
zellij=${ZELLIJ:-1} sign=${SIGN:--} notary=${NOTARY:-}
[ -z "$notary" ] || [ "$sign" != - ] || die "NOTARY needs SIGN as well"
archs=(arm64)
for d in "${drivers[@]}"; do
  case $d in
    kosmickrisp) ;;
    moltenvk) archs=(arm64 x86_64) ;;
    *) die "what is $d? kosmickrisp or moltenvk" ;;
  esac
done
parts=(term view)
[ "$zellij" = 0 ] || parts+=(zellij)
for p in "${parts[@]}"; do [ -e "$p/Cargo.toml" ] || die "run: git submodule update --init ${parts[*]}"; done

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
keep=${KEEP:-$root/target/packages}
mkdir -p "$keep/downloads" dist
export CARGO_HOME=$keep/cargo RUSTUP_HOME=$keep/rustup PATH=$keep/cargo/bin:$PATH
export MACOSX_DEPLOYMENT_TARGET=12.0
export RUSTFLAGS="--remap-path-prefix=$root=/usr/src/rutty --remap-path-prefix=$CARGO_HOME=/usr/src/cargo"
RUST=1.100.1 # as in packaging/build.sh
zellij_rust=
[ "$zellij" = 0 ] || zellij_rust=$(sed -n 's/^channel = "\(.*\)"/\1/p' zellij/rust-toolchain.toml)
triple() { [ "$1" = arm64 ] && echo aarch64-apple-darwin || echo x86_64-apple-darwin; }

step tools
[ -x "$CARGO_HOME/bin/rustup" ] || curl -sSf https://sh.rustup.rs | sh -s -- -qy --no-modify-path --profile minimal --default-toolchain none
for r in $RUST $zellij_rust; do
  have=$(rustup target list --installed --toolchain "$r" 2> /dev/null || true)
  for a in "${archs[@]}"; do
    grep -qx "$(triple "$a")" <<< "$have" || rustup -q toolchain install --no-self-update --profile minimal --target "$(triple "$a")" "$r"
  done
done

# One build for each program and processor, side by side.
count=$((${#archs[@]} * (zellij == 0 ? 1 : 2)))
jobs=$(((${JOBS:-$(sysctl -n hw.ncpu)} + count - 1) / count))
build() { # program, processor
  local t; t=$(triple "$2")
  if [ "$1" = rutty ]; then
    CARGO_TARGET_DIR=$keep/mac-$2 cargo "+$RUST" build --release --locked -j "$jobs" --target "$t"
  else
    # What its own `strip = true` makes of procedural macros does not load on macOS 27.
    cd zellij && CARGO_PROFILE_RELEASE_STRIP=none CARGO_TARGET_DIR=$keep/mac-$2-zellij cargo "+$zellij_rust" build --release --locked -j "$jobs" --target "$t"
  fi
}
pids=() names=()
for a in "${archs[@]}"; do
  for p in rutty zellij; do
    [ "$p$zellij" != zellij0 ] || continue
    step "$p for $a (log: $keep/mac-$a-$p.log)"
    build $p "$a" > "$keep/mac-$a-$p.log" 2>&1 &
    pids+=($!) names+=("mac-$a-$p")
  done
done
failed=
for i in "${!pids[@]}"; do
  wait "${pids[i]}" || { failed=1; echo "== ${names[i]} FAILED"; tail -30 "$keep/${names[i]}.log"; }
done
[ -z "$failed" ] || exit 1

fetch() { # file, SHA-256, address, further curl options
  local f=$keep/downloads/$1 sum=$2 url=$3
  shift 3
  if ! shasum -a 256 -c - <<< "$sum  $f" > /dev/null 2>&1; then
    curl -fsSL "$@" -o "$f.part" "$url"
    shasum -a 256 -c - <<< "$sum  $f.part" > /dev/null || die "$url is not what it was"
    mv "$f.part" "$f"
  fi
}

# Homebrew's builds for macOS 26, which run on later ones too. Nothing gets installed.
kosmickrisp() { # Contents
  local name sum lib tmp=$stage/krisp fw=$1/Frameworks
  mkdir -p "$tmp"
  while read -r name sum; do
    fetch "$name.tar.gz" "$sum" "https://ghcr.io/v2/homebrew/core/$name/blobs/sha256:$sum" -H "Authorization: Bearer QQ=="
    tar xzf "$keep/downloads/$name.tar.gz" -C "$tmp"
    for lib in "$tmp/$name"/*/{LICENSE,COPYING,license.rst}; do
      [ ! -f "$lib" ] || cp "$lib" "$1/Resources/licenses/$name-$(basename "$lib")"
    done
  done < packaging/mac/kosmickrisp.txt
  # The driver and what it needs, and what that needs, each finding the others beside it.
  local todo=(mesa/lib/libvulkan_kosmickrisp.dylib) dep from
  while [ ${#todo[@]} -gt 0 ]; do
    from=${todo[0]} todo=(${todo[@]+"${todo[@]:1}"})
    lib=$fw/$(basename "$from")
    [ ! -e "$lib" ] || continue
    cp -L "$tmp/${from%%/*}"/*/"${from#*/}" "$lib"
    chmod u+w "$lib"
    install_name_tool -id "@rpath/$(basename "$lib")" "$lib" 2> /dev/null
    for dep in $(otool -L "$lib" | sed -n 's/^[[:space:]]*\(@@HOMEBREW[^ ]*\).*/\1/p'); do
      install_name_tool -change "$dep" "@loader_path/$(basename "$dep")" "$lib" 2> /dev/null
      # @@HOMEBREW_PREFIX@@/opt/NAME/lib/FILE or @@HOMEBREW_CELLAR@@/NAME/VERSION/lib/FILE
      todo+=("$(sed -E 's,^@@HOMEBREW_PREFIX@@/opt/,,; s,^@@HOMEBREW_CELLAR@@/([^/]*)/[^/]*/,\1/,' <<< "$dep")")
    done
  done
}

moltenvk() { # Contents
  local tag sum
  read -r tag sum < packaging/mac/moltenvk.txt
  fetch "MoltenVK-$tag.tar" "$sum" "https://github.com/KhronosGroup/MoltenVK/releases/download/$tag/MoltenVK-macos.tar"
  tar xf "$keep/downloads/MoltenVK-$tag.tar" -C "$stage"
  cp "$stage/MoltenVK/MoltenVK/dynamic/dylib/macOS/libMoltenVK.dylib" "$1/Frameworks/"
  cp "$stage/MoltenVK/LICENSE" "$1/Resources/licenses/MoltenVK-LICENSE"
}

package() { # driver, oldest macOS, processors
  local driver=$1 oldest=$2 cpus=("${@:3}") app c p a from
  step "app with $driver"
  stage=$keep/mac-stage-$driver
  rm -rf "$stage"
  app=$stage/dmg/Rutty.app c=$stage/dmg/Rutty.app/Contents
  mkdir -p "$c"/{MacOS,Helpers,Frameworks,Resources/licenses}
  for p in MacOS/rutty MacOS/rutty-view Helpers/zellij; do
    from=()
    for a in "${cpus[@]}"; do
      if [ $p != Helpers/zellij ]; then
        from+=("$keep/mac-$a/$(triple "$a")/release/$(basename $p)")
      elif [ "$zellij" != 0 ]; then
        from+=("$keep/mac-$a-zellij/$(triple "$a")/release/zellij")
      fi
    done
    [ ${#from[@]} -gt 0 ] || continue
    lipo -create "${from[@]}" -output "$c/$p"
    strip -x "$c/$p" 2> /dev/null
  done
  sed -e "s/@VERSION@/$version/g; s/@OLDEST@/$oldest/" packaging/mac/Info.plist > "$c/Info.plist"
  plutil -lint -s "$c/Info.plist"
  cp packaging/mac/rutty.icns "$c/Resources/"
  cp LICENSE "$c/Resources/licenses/rutty-LICENSE"
  [ "$zellij" = 0 ] && rmdir "$c/Helpers" || cp zellij/LICENSE.md "$c/Resources/licenses/zellij-LICENSE.md"
  "$driver" "$c"

  # From the inside out.
  local how=(--force --sign "$sign")
  [ "$sign" = - ] || how+=(--options runtime --timestamp)
  codesign "${how[@]}" "$c"/Frameworks/*.dylib 2> /dev/null
  for p in "$c"/Helpers/zellij "$c"/MacOS/rutty-view; do
    [ ! -f "$p" ] || codesign "${how[@]}" --entitlements packaging/mac/entitlements.plist "$p" 2> /dev/null
  done
  codesign "${how[@]}" --entitlements packaging/mac/entitlements.plist "$app" 2> /dev/null
  codesign --verify --deep --strict "$app"

  # It has to start, and everything it loads has to be in the app or part of macOS.
  "$c/MacOS/rutty" --version
  "$c/MacOS/rutty-view" --version > /dev/null
  [ "$zellij" = 0 ] || "$c/Helpers/zellij" --version
  if otool -L "$c"/MacOS/* "$c"/Frameworks/* "$c"/Helpers/* 2> /dev/null | grep '^[[:space:]]' | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/|@loader_path/|@rpath/)'; then
    die "needs something that is not in the app"
  fi

  local label=arm64
  [ ${#cpus[@]} = 1 ] || label=universal
  local out=$root/dist/rutty-$version-macos-$label-$driver
  rm -rf "$out.app.zip" "$out.dmg"
  if [ -n "$notary" ]; then
    ditto -c -k --keepParent "$app" "$stage/app.zip"
    xcrun notarytool submit "$stage/app.zip" --keychain-profile "$notary" --wait
    xcrun stapler staple "$app"
  fi
  ln -s /Applications "$stage/dmg/Applications"
  hdiutil create -quiet -fs HFS+ -volname Rutty -srcfolder "$stage/dmg" -format ULFO "$out.dmg"
  [ "$sign" = - ] || codesign --sign "$sign" --timestamp "$out.dmg"
  rm -rf "$root/dist/$driver"
  mkdir -p "$root/dist/$driver"
  mv "$app" "$root/dist/$driver/"
  rm -rf "$stage"
}

for d in "${drivers[@]}"; do
  case $d in
    kosmickrisp) package kosmickrisp 26.0 arm64 ;;
    moltenvk) package moltenvk 12.0 arm64 x86_64 ;;
  esac
done
step "done"
du -sh dist/*.dmg $(printf 'dist/%s/Rutty.app ' "${drivers[@]}")
