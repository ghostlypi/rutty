# m.sh tag binary args...: 1.2 GB-ish of colour text, how many frames and how fast
T=$1; B=$2; shift 2; . $S/env.sh; start $T
timeout 20 $B --config $S/q0.toml --stats "$@" -e bash -c 't0=$(date +%s%N); for i in 1 2 3 4 5 6 7 8; do cat $S/bench/color.txt; done; printf "\e[c"; IFS= read -rs -d c _; t1=$(date +%s%N); echo $((400000*1000/((t1-t0)/1000))) > $S/'$T'.mbs; sleep .5' 2>&1 | grep -E 'frames,|between|GPU ms' | sed "s/build.*worst/worst/" | tr '\n' ' '; echo "| $T: $(cat $S/$T.mbs) MB/s"; stop $T
