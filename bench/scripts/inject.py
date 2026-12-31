# Drives the headless mutter on the current session bus. argv: list of actions
# key:<evdev codes joined by +> | type:<text> | move:x,y | btn:code,1/0 | wheel:n | sleep:s
import gi,sys,time
gi.require_version('Gio','2.0')
from gi.repository import Gio,GLib
bus=Gio.bus_get_sync(Gio.BusType.SESSION)
def call(name,path,iface,m,args=None):
    return bus.call_sync(name,path,iface,m,args,None,0,5000,None)
RD='org.gnome.Mutter.RemoteDesktop'; SC='org.gnome.Mutter.ScreenCast'
p=call(RD,'/org/gnome/Mutter/RemoteDesktop',RD,'CreateSession')[0]
sid=call(RD,p,'org.freedesktop.DBus.Properties','Get',GLib.Variant('(ss)',(RD+'.Session','SessionId')))[0]
sp=call(SC,'/org/gnome/Mutter/ScreenCast',SC,'CreateSession',GLib.Variant('(a{sv})',({'remote-desktop-session-id':GLib.Variant('s',sid)},)))[0]
st=call(SC,sp,SC+'.Session','RecordMonitor',GLib.Variant('(sa{sv})',('Meta-0',{})))[0]
S=RD+'.Session'
call(RD,p,S,'Start')
def key(c,d): call(RD,p,S,'NotifyKeyboardKeycode',GLib.Variant('(ub)',(c,d)))
rows={'1234567890-=':2,'qwertyuiop[]':16,"asdfghjkl;'":30,'zxcvbnm,./':44,' ':57,'\n':28}
code={ch:b+i for r,b in rows.items() for i,ch in enumerate(r)}
def chord(cs):
    for c in cs: key(c,True)
    time.sleep(.01)
    for c in reversed(cs): key(c,False)
    time.sleep(.01)
call(RD,p,S,'NotifyPointerMotionAbsolute',GLib.Variant('(sdd)',(st,900.,600.))); key(42,True); key(42,False); time.sleep(.4)
for a in sys.argv[1:]:
    k,_,v=a.partition(':')
    if k=='key': chord([int(x) for x in v.split('+')])
    elif k=='type':
        for ch in v.replace('\\n','\n'): chord([42,code[ch.lower()]] if ch.isupper() else [code[ch]])
    elif k=='move':
        x,y=map(float,v.split(',')); call(RD,p,S,'NotifyPointerMotionAbsolute',GLib.Variant('(sdd)',(st,x,y))); time.sleep(.03)
    elif k=='crazy':
        import random
        x,y,rx,ry,n,dt=map(float,v.split(',')); random.seed(5); mv=lambda a,b: call(RD,p,S,'NotifyPointerMotionAbsolute',GLib.Variant('(sdd)',(st,a,b)))
        for i in range(int(n)):
            mv(min(1919,max(0,x+random.uniform(-rx,rx))),min(1199,max(36,y+random.uniform(-ry,ry)))); time.sleep(dt)
        mv(x,y); time.sleep(.05)
    elif k=='btn':
        c,d=v.split(','); call(RD,p,S,'NotifyPointerButton',GLib.Variant('(ib)',(int(c),d=='1'))); time.sleep(.03)
    elif k=='wheel': call(RD,p,S,'NotifyPointerAxisDiscrete',GLib.Variant('(ui)',(0,int(v)))); time.sleep(.05)
    elif k=='sleep': time.sleep(float(v))
