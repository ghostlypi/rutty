# zj.sh tag mode : dump 100 MB in a pane; count rutty's frames, read the title, scroll back
T=$1; . $S/env.sh; start $T; R=$S/inst/bin/rutty; Z=$S/inst/lib/rutty/zellij
export ZELLIJ_SOCKET_DIR=$S/sk$T XDG_CACHE_HOME=$S/zx/cache XDG_DATA_HOME=$S/zx/data XDG_CONFIG_HOME=$S/zx/config; mkdir -p $ZELLIJ_SOCKET_DIR
WAYLAND_DEBUG=1 timeout 25 $R --config $S/q0.toml --output $2 --stats --screenshot $S/$T.ppm 12000 -e $Z -s $T > $S/$T.log 2>&1 & sleep 3
$Z -s $T action write-chars "clear; t0=\$(date +%s%N); cat $S/bench/plain.txt $S/bench/plain.txt; echo; echo took \$(((\$(date +%s%N)-t0)/1000000)) ms END
"; f() { grep -c 'wl_surface#[0-9]*.commit' $S/$T.log; }; a=$(f); sleep 5; b=$(f)
$Z -s $T action dump-screen > $S/$T.d; echo "$T commits during dump: $((b-a)); $(grep -a took $S/$T.d | tail -1)"
grep -oE 'set_title\(.*' $S/$T.log | tail -1 | sed "s/^/$T /"
inj move:899,599 move:900,600 wheel:-1 wheel:-1; sleep .4; $Z -s $T action dump-screen > $S/$T.e; cmp -s $S/$T.d $S/$T.e && echo "$T scrollback BAD" || echo "$T scrolls back"
for i in $(seq 40); do [ -s $S/$T.ppm ] && break; sleep .25; done; $Z kill-session $T; $Z delete-session --force $T; stop $T
