import os,sys,time,glob
ppid=int(sys.argv[1]); 
def snap():
    r={}
    for d in glob.glob(f'/proc/{ppid}/task/*'):
        try:
            io=dict(l.split(': ') for l in open(d+'/io').read().split('\n') if l); s=open(d+'/stat').read().rsplit(')',1)[1].split(); st=open(d+'/status').read()
            r[d.split('/')[-1]]=(open(d+'/comm').read().strip(),int(io['rchar']),int(io['syscr']),int(s[11]),int(s[12]),int(st.split('voluntary_ctxt_switches:')[1].split()[0]),int(s[36]))
        except Exception: pass
    return r
a=snap(); time.sleep(1); b=snap()
for k,v in b.items():
    o=a.get(k,(0,)*7); d=[v[i]-(o[i] or 0) for i in range(1,6)]
    if d[2]+d[3]>2: print(f"{sys.argv[2]:8} {v[0]:16} read {d[0]/1e6:6.0f} MB in {d[1]:7} calls ({d[0]//max(d[1],1):6} B each), user {d[2]*10:4} ms, kernel {d[3]*10:4} ms, sleeps {d[4]:6}, cpu {v[6]}")
