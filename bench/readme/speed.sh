#!/bin/bash
. "$(dirname "$0")/lib.sh"; rm -f $O/*; start rm1
for i in 1 2 3 4 5 6 7 8 9 10; do for t in $(order $i); do run $t $B/start1.sh $t $(date +%s%N) >/dev/null 2>&1; done; done
for i in 1 2 3 4 5 6; do for t in $(order $i); do a=$(date +%s.%N); WAYLAND_DEBUG=1 run $t -c 'sleep .5' 2>&1 | python3 -I $B/first.py $a >> $O/win.$t; done; done
for i in 1 2 3 4 5; do for t in $(order $i); do run $t $B/speed1.sh $t free >/dev/null 2>&1; done; done
taskset -apc $SPARE $M >/dev/null
for i in 1 2 3 4 5; do for t in $(order $i); do systemd-run --user --scope -q -p MemoryMax=1G -p MemorySwapMax=0 -E WAYLAND_DISPLAY=$WAYLAND_DISPLAY taskset -c $FAST bash -c "run $t $B/speed1.sh $t same" >/dev/null 2>&1; done; done
stop
for t in $T; do echo "$t: answer ms $(med < $O/st.$t) | window ms $(med < $O/win.$t)"; for k in same free; do for f in color plain; do echo "   $k cores $f MB/s $(med < $O/$k.$t.$f)"; done; done; done
