. $S/${ENVF:-env.sh}; . $S/gh.sh; eval "$(declare -f run | sed "s#/home/pi/Sandbox/rutty/target/release/rutty#$S/rel/release/rutty $X#")"; start ge
for t in rutty alacritty ghostty; do
 run $t $S/idle.sh >/dev/null 2>&1 & j=$!; sleep 3.5
 p=$(pgrep -n -x $t); st() { cat /proc/$p/task/*/stat | awk '{s+=$14+$15}END{print s}'; }; cs() { cat /proc/$p/task/*/status | awk '/ctxt/{s+=$2}END{print s}'; }
 a=$(st); c=$(cs); sleep 5; echo "$t idle 5 s: cpu $(( ($(st)-a)*10 )) ms, wakeups $(( $(cs)-c )); memory $(awk '/^Pss:/{print int($2/1024)}' /proc/$p/smaps_rollup) MB, threads $(ls /proc/$p/task | wc -l)"
 kill $p; wait $j 2>/dev/null
done
for t in rutty alacritty ghostty; do
 WAYLAND_DEBUG=1 run $t -c 'for i in 1 2 3 4 5 6; do cat $S/bench/color.txt $S/bench/color.txt; done; sleep .2' > $S/wd.$t 2>&1 & j=$!; sleep .8
 sleep 1.5; p=$(pgrep -n -x $t); echo "$t memory in flood $(awk '/^Pss:/{print int($2/1024)}' /proc/$p/smaps_rollup) MB"; wait $j
 python3 -I - $t <<'P'
import re,sys
t=[]
for l in open(f"{__import__('os').environ['S']}/wd.{sys.argv[1]}",errors='replace'):
    m=re.search(r'\[\s*(?:(\d+):(\d+):)?([\d.]+)\].*-> wl_surface[#@]\d+\.commit',l)
    if m: t.append((int(m[1])*3600+int(m[2])*60+float(m[3]))*1e3 if m[1] else float(m[3]))
t=t[20:-5]; d=sorted(b-a for a,b in zip(t,t[1:]))
print(sys.argv[1],'flood:',len(t),'frames, fps %.0f'%(1000*len(d)/(t[-1]-t[0])),'gap ms p50 %.1f p95 %.1f p99 %.1f max %.1f'%tuple(d[int(len(d)*q)] for q in (.5,.95,.99,.9999)))
P
done; stop ge
