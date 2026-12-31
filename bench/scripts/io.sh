P=$PPID; (sleep .4; python3 -I $S/io.py $P $1 > $S/io.$1.$2) & cat $S/bench/plain.txt $S/bench/plain.txt $S/bench/plain.txt $S/bench/plain.txt $S/bench/plain.txt $S/bench/plain.txt; wait
