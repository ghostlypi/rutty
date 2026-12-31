# drag.sh <label> <zellij binary>: every drag, with proof that the pane was held
S=/tmp/claude-1000/s/399291058989/scratchpad; cd $S
export ZBIN=$2 XDG_CACHE_HOME=$S/zx/cache XDG_DATA_HOME=$S/zx/data XDG_CONFIG_HOME=$S/zx/config
echo "== $1 $($ZBIN --version)"; T=$1
p() { timeout 28 python3 -I replay2.py $T"$@" 2>&1 | tail -n 1; }
p A 58 mraw.rutty .0025 & p B 58 mraw.rutty .02 & p C 50 mraw.ala .0025 & p D 58 edge1 .1 & p E 50 edge1 .1 & p F 58 slow .01 & p G 58 inside .0025 & wait
echo "left: $(pgrep -fc ruttyrep)"
