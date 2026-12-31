#!/bin/bash
# Composes Chinese, Korean and Japanese in rutty with a real input method (fcitx5), on a desktop of
# its own (sway) in a container: tests/composing/run.sh. Needs podman. RUTTY: another rutty to test.
# Pictures end up in target/composing/. Not part of ci.sh, since JitHub's jobs cannot start containers.
set -u
cd "$(dirname "$0")/../.."
rutty=$(realpath "${RUTTY:-target/ci/build/release/rutty}") out=$PWD/target/composing
mkdir -p target; podman build -q -t localhost/rutty-composing tests/composing > "$out.build" 2>&1 || { cat "$out.build"; exit 1; }
# language, engine, keys, what the program must get, what must have been shown on the way
one() {
  mkdir -p "$out/$1"; rm -f "$out/$1/"*
  podman run --rm --security-opt label=disable -v "$rutty:/rutty:ro" -v "$PWD/tests/composing/inside.sh:/inside.sh:ro" -v "$out/$1:/out" \
    localhost/rutty-composing bash /inside.sh "$2" $3 > "$out/$1/log" 2>&1
  got=$(tr -d '\r' < "$out/$1/got")
  if [ "$got" = "$4" ] && grep -qF "preedit_string(\"$5\"" "$out/$1/log" && grep -q 'set_cursor_rectangle([1-9]' "$out/$1/log"; then
    echo "ok      $1: $got"
  else
    echo "FAILED  $1: got '$got', want '$4', see $out/$1/"; return 1
  fi
}
one zh pinyin "nihao shot key:space shot" 你好 "ni hao" & a=$!
one ko hangul "gksrmf shot key:Return shot" 한글 글 & b=$!
one ja anthy "nihongo shot key:space shot key:Return shot" 日本語 にほんご & c=$!
failed=0; for p in $a $b $c; do wait $p || failed=1; done
exit $failed
