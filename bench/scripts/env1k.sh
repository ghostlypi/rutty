export S=/tmp/claude-1000/s/399291058989/scratchpad
unset ZELLIJ ZELLIJ_SESSION_NAME ZELLIJ_PANE_ID
R=/home/pi/Sandbox/rutty/target/release/rutty
start() { export WAYLAND_DISPLAY=rt-$1; dbus-run-session -- sh -c 'echo $DBUS_SESSION_BUS_ADDRESS > $S/bus.'$1'; exec mutter --headless --wayland --no-x11 --virtual-monitor 1920x1200@1000 --wayland-display rt-'$1 > $S/mutter.$1.log 2>&1 &
  for i in $(seq 60); do [ -S $XDG_RUNTIME_DIR/rt-$1 ] && break; sleep .1; done; sleep .3; BUS=$(cat $S/bus.$1); }
stop() { pkill -f "wayland-display rt-$1\$"; }
inj() { DBUS_SESSION_BUS_ADDRESS=$BUS timeout 20 /usr/bin/python3 -I $S/inject.py "$@"; }
png() { python3 -I -c 'import sys;from PIL import Image;Image.open(sys.argv[1]).save(sys.argv[2])' $1 $2; }
