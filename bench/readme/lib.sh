# The README's numbers. Everything runs one after another, on a hidden screen, on Linux.
# Settings: RUTTY, the binary to test; S, a scratch folder; SPARE, cores for the hidden screen;
# FAST, two cores for the "same two cores" test.
: ${S:=${TMPDIR:-/tmp}/rutty-bench}; : ${RUTTY:=rutty}; : ${SPARE:=8-11}; : ${FAST:=2,3}; export S RUTTY
B=$(cd "$(dirname "${BASH_SOURCE[0]}")"; pwd); export B; O=$S/readme; mkdir -p $O $S/bench; export O
for c in mutter dbus-run-session python3 $RUTTY alacritty ghostty; do command -v $c >/dev/null || { echo "needs $c" >&2; exit 1; }; done
[ -s $S/bench/color.txt ] || python3 -I $B/../../term/compare/gen.py $S/bench
: > $S/q0.toml # default settings
unset ZELLIJ ZELLIJ_SESSION_NAME ZELLIJ_PANE_ID
# start <name>, stop: a hidden 165 Hz screen
start() { export WAYLAND_DISPLAY=rt-$1; dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1920x1200@${HZ:-165} --wayland-display rt-$1 > $S/mutter.$1.log 2>&1 & SCREEN=$!
  for i in $(seq 60); do [ -S $XDG_RUNTIME_DIR/rt-$1 ] && break; sleep .1; done; sleep .3; M=$(pgrep -f "wayland-display rt-$1\$" | tail -1); }
stop() { kill $M; wait $SCREEN 2>/dev/null; }
T="rutty alacritty ghostty"
run() { local t=$1; shift; case $t in
 rutty) $RUTTY --config $S/q0.toml -e bash "$@";;
 alacritty) alacritty --config-file $B/ala.toml -e bash "$@";;
 ghostty) ghostty --config-default-files=false --gtk-single-instance=false --window-width=100 --window-height=30 -e bash "$@";; esac; }
export -f run
order() { [ $(($1 % 2)) = 0 ] && echo "$T" || echo "ghostty alacritty rutty"; }
med() { sort -n | awk '{a[NR]=$1}END{print (NR%2?a[(NR+1)/2]:(a[NR/2]+a[NR/2+1])/2)"  ["a[1]".."a[NR]", n="NR"]"}'; }
# mine <terminal> <job>: the terminal that this shell started, and never another one
mine() { local p; for p in $(pgrep -x "$1"); do local q=$p; while [ "$q" -gt 1 ] 2>/dev/null; do [ "$q" = "$2" ] && { echo $p; return; }; q=$(awk '/^PPid/{print $2}' /proc/$q/status 2>/dev/null); done; done; echo "$1 did not start" >&2; return 1; }
