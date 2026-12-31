# ms from argv[1] (epoch) to the first commit of a surface with a picture on it
import re,sys,time
t0=float(sys.argv[1]); lt=time.localtime(t0); base=lt.tm_hour*3600+lt.tm_min*60+lt.tm_sec+t0%1; att=False; done=False
for l in sys.stdin:
    if done: continue
    if re.search(r'-> wl_surface[#@]\d+\.attach\((?!nil)',l): att=True
    m=re.search(r'\[\s*(?:(\d+):(\d+):)?([\d.]+)\].*-> wl_surface[#@]\d+\.commit',l)
    if m and att:
        done=True
        if m[1]: s=int(m[1])*3600+int(m[2])*60+float(m[3])
        else:
            us=float(m[3])*1000; w=(t0*1e6)%(2**32); print(round(((us-w)%2**32)/1000,1)); continue
        print(round((s-base)*1000%3600000,1))  # its clock is UTC
