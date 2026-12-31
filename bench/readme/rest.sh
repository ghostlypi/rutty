#!/bin/bash
. "$(dirname "$0")/lib.sh"; rm -f $O/mem.* $O/wd.*; start rm2
pss() { awk '/^Pss:/{print $2/1024}' /proc/$1/smaps_rollup; }; ticks() { awk '{s+=$14+$15}END{print s*10}' /proc/$1/task/*/stat; }
commits() { grep -cE -- '-> wl_surface[#@][0-9]+\.commit' $1; }
for i in 1 2 3; do for t in $(order $i); do
 WAYLAND_DEBUG=1 run $t -c 'sleep 30' > $O/wd.$t 2>&1 & j=$!; sleep 3; p=$(mine $t $j) || exit 1; a=$(ticks $p); c=$(commits $O/wd.$t); pss $p >> $O/mem.$t.idle; sleep 4
 echo $(( $(ticks $p)-a )) >> $O/mem.$t.cpu; echo $(( $(commits $O/wd.$t)-c )) >> $O/mem.$t.frames; kill $p; wait $j 2>/dev/null
 run $t -c 'for i in 1 2 3 4; do cat $S/bench/plain.txt $S/bench/color.txt; done; sleep 30' >/dev/null 2>&1 & j=$!; sleep .4; p=$(mine $t $j) || exit 1; m=0
 for k in $(seq 22); do sleep .25; m=$(echo "$m $(pss $p)" | awk '{print ($1>$2)?$1:$2}'); done; echo $m >> $O/mem.$t.peak; pss $p >> $O/mem.$t.after; kill $p; wait $j 2>/dev/null
done; done
for t in $T; do for k in idle peak after cpu frames; do echo "$t $k: $(med < $O/mem.$t.$k)"; done; done
stop
