import numpy as n,sys
a=n.fromfile('a.raw','u1').astype(int).reshape(-1,3)
for x in sys.argv[2:]:
    b=n.fromfile(x,'u1').astype(int).reshape(-1,4)[:,:3]; print(sys.argv[1],x,'cpu',a.mean(0).round(1),'gpu',b.mean(0).round(1),'diff',abs(a-b).mean().round(2) if len(a)==len(b) else 'SIZE')
