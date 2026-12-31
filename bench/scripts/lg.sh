# lg.sh tag mode keyswitch
T=$1; . $S/env.sh; start $T; printf '[scrolling]\nhistory=10000\n' > $S/lg.toml
timeout 20 $R --config $S/lg.toml --output $2 --screenshot $S/$T.ppm 11500 -e python3 -I $S/w.py $S/$T.n & p=$!
c() { cat $S/$T.n; }; sleep 2; [ "$3" ] && inj key:29+42+50 key:29+42+50
a=$(c); sleep .5; b=$(c); inj key:42+104; sleep .7; d=$(c); sleep 1; e=$(c); echo "$T running: +$((b-a)) lines in .5 s; scrolled back: +$((e-d)) in 1 s"
inj key:42+109 key:42+109 key:42+104; sleep .3; f=$(c); sleep .5; g=$(c); echo "$T after page down/up: moved on $((f-e)), then +$((g-f))"
inj key:42+107; sleep .5; h=$(c); sleep .5; i=$(c); echo "$T after Shift+End: +$((i-h)) in .5 s; cpu ticks $(for q in $(pgrep -f $T.ppm); do [ $(cat /proc/$q/comm) = rutty ] && awk '{print $14+$15}' /proc/$q/stat; done)"
kill $p; stop $T
