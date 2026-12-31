T=$1; . $S/env.sh; start $T; export TAG=$T PATH=$S/fakebin:$PATH; rm -f $S/opened.$T
timeout 14 $R --config $S/$2 -e python3 -I $S/raw.py $S/$T.raw $3 & p=$!; sleep 1.5
# ctrl+q, ctrl+shift+m, ctrl+shift+c, alt+shift+l, ctrl+=, then clicks: ctrl, ctrl+shift
inj key:29+16 sleep:.1 key:29+42+50 sleep:.1 key:29+42+46 sleep:.1 key:56+42+38 sleep:.1 key:29+13 sleep:.3
echo "$T keys reaching the program: $(cat $S/$T.raw)"; : > $S/$T.raw
/usr/bin/python3 -I - <<P
s=open('$S/inject.py').read()
open('$S/inject2.py','w').write(s.replace("    if k=='key':","    if k=='down': key(int(v),True); time.sleep(.05)\n    elif k=='up': key(int(v),False); time.sleep(.05)\n    elif k=='key':",1))
P
X="${4}"; DBUS_SESSION_BUS_ADDRESS=$BUS timeout 15 /usr/bin/python3 -I $S/inject2.py move:899,599 move:900,600 down:29 btn:272,1 btn:272,0 up:29 sleep:.3 2>&1 | tail -n 1; echo "$T ctrl+click: sent=$(tail -c 60 $S/$T.raw) opened=$(cat $S/opened.$T 2>/dev/null)"; rm -f $S/opened.$T
DBUS_SESSION_BUS_ADDRESS=$BUS timeout 15 /usr/bin/python3 -I $S/inject2.py move:899,599 move:900,600 down:29 down:42 btn:272,1 btn:272,0 up:42 up:29 sleep:.3 2>&1 | tail -n 1; echo "$T ctrl+shift+click: opened=$(cat $S/opened.$T 2>/dev/null)"
kill $p; stop $T
