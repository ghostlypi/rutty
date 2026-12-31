printf '\e[c'; IFS= read -rs -d c _; echo $(( ($(date +%s%N)-$2)/1000000 )) >> $O/st.$1
