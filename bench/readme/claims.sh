#!/bin/bash
. "$(dirname "$0")/lib.sh"; start rm3; rm -f $O/cl.*
# modes: frames drawn and time for the same 400 MB
for m in live jump log; do WAYLAND_DEBUG=1 $RUTTY --config $S/q0.toml --output $m -e bash -c 't0=$(date +%s%N); for i in 1 2 3 4; do cat $S/bench/plain.txt $S/bench/color.txt; done; echo $(( ($(date +%s%N)-t0)/1000000 )) > $O/cl.t; sleep .5' > $O/cl.wd 2>&1; echo "$m: $(grep -cE -- '-> wl_surface[#@][0-9]+\.commit' $O/cl.wd) frames, $(cat $O/cl.t) ms, $(( $(stat -c %s $S/bench/plain.txt $S/bench/color.txt | paste -sd+ | bc)*4/1000000 )) MB"; done
# text with a picture every megabyte
python3 -I - <<'P'
import os,base64
S=os.environ['S'];O=os.environ['O'];w,h=320,200
b=base64.b64encode(bytes([200,90,40])*(w*h)).decode();c=[b[i:i+4096] for i in range(0,len(b),4096)]
pic=''.join('\x1b_G'+('a=T,q=2,f=24,s=320,v=200,' if i==0 else '')+f'm={int(i<len(c)-1)};{x}\x1b\\' for i,x in enumerate(c)).encode()+b'\r\n'
t=open(S+'/bench/plain.txt','rb').read();out=open(O+'/pics.txt','wb')
step=1<<20
i=0
while i<len(t):
    j=t.find(b'\n',i+step)+1 or len(t); out.write(t[i:j]+pic); i=j
P
for r in 1 2 3 4 5; do for k in bench/plain.txt readme/pics.txt; do run rutty -c 't0=$(date +%s%N); for i in 1 2 3; do cat '$S/$k'; done; printf "\e[c"; IFS= read -rs -d c _; echo $(( $(stat -c %s $S/bench/plain.txt)*3000/($(date +%s%N)-t0) )) >> $O/cl.'$(basename $k) >/dev/null 2>&1; done; done
echo "plain text alone $(med < $O/cl.plain.txt) MB/s, with $(grep -c a=T $O/pics.txt) pictures in it $(med < $O/cl.pics.txt) MB/s of text"
V=$S/uhd.mp4; [ -s $V ] || ffmpeg -v error -f lavfi -i testsrc2=s=3840x2160:r=60:d=5 -c:v libopenh264 -b:v 40M -pix_fmt yuv420p $V
echo '{"window":{"dimensions":{"columns":200,"lines":50}}}' > $S/large.json
PATH=$(dirname $(command -v $RUTTY)):$PATH $RUTTY --config $S/large.json -e bash --norc -c "rutty-view -m --stats $V > $O/cl.v 2>&1"; cat $O/cl.v
stop
