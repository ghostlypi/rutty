# zm.sh tag mode(log|live) step gap : flood in a pane of the bundled zellij, switched with the real key
T=$1; . $S/env.sh; start $T; R=$S/inst/bin/rutty; Z=$S/inst/lib/rutty/zellij
export ZELLIJ_SOCKET_DIR=$S/sk$T XDG_CACHE_HOME=$S/zx/cache XDG_DATA_HOME=$S/zx/data XDG_CONFIG_HOME=$S/zx/config; mkdir -p $ZELLIJ_SOCKET_DIR
timeout 30 $R --config $S/q0.toml --screenshot $S/$T.ppm 13000 -e $Z -s $T & sleep 2.5
$Z -s $T action write-chars "exec python3 -I $S/seqn.py $S/$T.n $3 $4 60
" ; sleep 1
[ $2 = log ] && inj key:29+42+50 sleep:.1 key:29+42+50
c() { cat $S/$T.n; }; top() { $Z -s $T action dump-screen --path $S/$T.d >/dev/null; [ -s $S/$T.d ] || $Z -s $T action dump-screen > $S/$T.d; head -1 $S/$T.d; }
a=$(c); sleep .5; echo "$T running +$(( $(c)-a ))/.5s"
inj move:899,599 move:900,600 wheel:-1 wheel:-1 wheel:-1; sleep .5; t1=$(top); a=$(c); sleep 2; echo "$T scrolled: top '$t1' -> '$(top)'; program +$(( $(c)-a )) in 2 s"
inj move:899,599 move:900,600 wheel:1 wheel:1 wheel:1 wheel:1 wheel:1 wheel:1 wheel:1 wheel:1; sleep .3; t3=$(top); sleep .6; echo "$T 8 notches down: '$t3' -> '$(top)'"
$Z -s $T action scroll-to-bottom; sleep .4; a=$(c); t4=$(top); sleep .5; echo "$T bottom: '$t4' -> '$(top)'; program +$(( $(c)-a ))/.5s"
$Z -s $T action list-panes >/dev/null; for i in $(seq 40); do [ -s $S/$T.ppm ] && break; sleep .25; done; $Z kill-session $T; $Z delete-session --force $T; stop $T; png $S/$T.ppm $S/$T.png
