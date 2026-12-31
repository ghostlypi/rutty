#!/bin/bash
# Every check: ./ci.sh [SESSIONS]. Two to three minutes once built.
#   units    tests of rutty and rutty-view
#   window   rutty itself on a hidden screen, with real keys and exact pixels (tests/window/)
#   measure  its speed, memory, start and idling; only with MEASURE=1, on an idle computer
# and those of the emulator: see term/ci.sh.
set -uo pipefail
cd "$(dirname "$0")"
[ -e term/Cargo.toml ] && [ -e view/Cargo.toml ] || { echo "run: git submodule update --init term view" >&2; exit 1; }
export OUT=$PWD/target/ci
out=$OUT
mkdir -p "$out"
export CARGO_TARGET_DIR=$out/build
failed=0
report() { if [ "$2" = 0 ]; then echo "ok      $1"; else echo "FAILED  $1, see $out/$1.txt"; tail -n "${3:-40}" "$out/$1.txt"; failed=1; fi; }

# Building first, so that nothing is timed or timed out while the compiler runs.
cargo test -p rutty -p rutty-view --no-run --locked > "$out/build.txt" 2>&1; report build $?
cargo build --release --locked > "$out/build-release.txt" 2>&1; report build-release $?
[ $failed = 0 ] || exit 1

cargo test -p rutty -p rutty-view --locked --no-fail-fast > "$out/units.txt" 2>&1; report units $? 80
export RUTTY=$CARGO_TARGET_DIR/release/rutty
if command -v mutter > /dev/null && /usr/bin/python3 -c 'import gi' 2> /dev/null; then
  tests/window/run.py > "$out/window.txt" 2>&1; report window $?
  grep -hE '^-|fine$' "$out/window.txt" | sed 's/^/        /'
  if [ "${MEASURE:-0}" = 1 ]; then tests/window/run.py --measure > "$out/measure.txt" 2>&1; report measure $?; sed 's/^/        /' "$out/measure.txt"; fi
else
  echo "-       window: needs mutter and python3-gobject"
fi

term/ci.sh "$@" || failed=1
exit $failed
