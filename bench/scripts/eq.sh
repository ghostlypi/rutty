for f in plain color; do t0=$(date +%s%N); cat $S/bench/$f.txt $S/bench/$f.txt; printf '\e[c'; IFS= read -rs -d c _; t1=$(date +%s%N); echo "$1 $f $((100000*1000/((t1-t0)/1000)))" >> $S/eq.res; done
{ grep Cpus_allowed_list /proc/self/status; cat /sys/fs/cgroup$(cut -d: -f3 /proc/self/cgroup)/memory.max; cat /sys/fs/cgroup$(cut -d: -f3 /proc/self/cgroup)/cpu.stat | awk '/usage/{print "cpu_s",$2/1e6}'; } | tr '\n' ' ' > $S/eq.lim.$1
awk '/usage/{print $2}' /sys/fs/cgroup$(cut -d: -f3 /proc/self/cgroup)/cpu.stat >> $S/eq.cpu.$1
