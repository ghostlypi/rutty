# cmpx.sh <hz> <rounds> <terminals...>
HZ=$1; N=$2; shift 2; . <(sed "s/@165/@$HZ/" $S/env.sh); . $S/gh.sh
eval "$(declare -f run | sed 's#rutty)#new) $S/rel/release/rutty --config $S/q0.toml -e bash "$@";; old) $S/rutty-preplain --config $S/q0.toml -e bash "$@";; unc) $S/rel/release/rutty --fps uncapped --config $S/q0.toml -e bash "$@";; rutty)#')"
start cx$HZ; sed "s/tput.res/tput$HZ.res/" $S/tput.sh > $S/tput$HZ.sh; : > $S/tput$HZ.res
for i in $(seq $N); do for t in $*; do run $t $S/tput$HZ.sh $t >/dev/null 2>&1; done; done
for t in $*; do for k in plain color; do echo "$HZ Hz $t $k: $(grep "^$t $k" $S/tput$HZ.res | awk '{print $3}' | sort -n | tr '\n' ' ')"; done; done; stop cx$HZ
