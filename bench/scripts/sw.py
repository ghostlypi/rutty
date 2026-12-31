import subprocess,random,sys
from concurrent.futures import ThreadPoolExecutor
random.seed(3)
def up(a,t): return max(t,-(-a//3)) if a>t*3.5 else t
def go(j):
    f,w,h=j; a=(3840,2160); s=''
    while a!=(w,h): a=(up(a[0],w),up(a[1],h)); s+=f'scale_vaapi={a[0]}:{a[1]}:format=nv12,'
    if not s: s='scale_vaapi=format=nv12,'
    n=len(subprocess.run(['ffmpeg','-v','quiet','-hwaccel','vaapi','-hwaccel_device','/dev/dri/renderD128','-hwaccel_output_format','vaapi','-i',f,'-frames:v','3','-vf',s+'hwdownload,format=nv12','-pix_fmt','rgb24','-f','rawvideo','-'],stdout=-1).stdout)
    return None if n==w*h*9 else (f,w,h,n)
jobs=[(random.choice(['hw_h264.mp4','hw_hevc.mp4','hw_av1.mp4','hw_vp9.webm']),*(lambda w:(w,max(1,round(w*9/16))))(random.randint(16,3840))) for _ in range(90)]+[(random.choice(['hw_h264.mp4','hw_av1.mp4']),random.randint(16,1200),random.randint(16,2160)) for _ in range(60)]
with ThreadPoolExecutor(3) as p: bad=[r for r in p.map(go,jobs) if r]
print(len(jobs),'sizes, failures:',bad)
