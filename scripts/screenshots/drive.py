import ctypes as C,sys,time,subprocess,os
disp,out=sys.argv[1],sys.argv[2]
X=C.CDLL('libX11.so.6');T=C.CDLL('libXtst.so.6')
X.XOpenDisplay.restype=C.c_void_p;X.XDefaultRootWindow.restype=C.c_ulong;X.XStringToKeysym.restype=C.c_ulong
X.XDefaultRootWindow.argtypes=[C.c_void_p]
X.XKeysymToKeycode.argtypes=[C.c_void_p,C.c_ulong];X.XKeysymToKeycode.restype=C.c_ubyte
X.XkbKeycodeToKeysym.argtypes=[C.c_void_p,C.c_ubyte,C.c_int,C.c_int];X.XkbKeycodeToKeysym.restype=C.c_ulong
X.XSync.argtypes=[C.c_void_p,C.c_int]
T.XTestFakeKeyEvent.argtypes=[C.c_void_p,C.c_uint,C.c_int,C.c_ulong]
T.XTestFakeButtonEvent.argtypes=[C.c_void_p,C.c_uint,C.c_int,C.c_ulong]
T.XTestFakeMotionEvent.argtypes=[C.c_void_p,C.c_int,C.c_int,C.c_int,C.c_ulong]
X.XQueryTree.argtypes=[C.c_void_p,C.c_ulong]+[C.c_void_p]*4
X.XSetInputFocus.argtypes=[C.c_void_p,C.c_ulong,C.c_int,C.c_ulong]
X.XMoveResizeWindow.argtypes=[C.c_void_p,C.c_ulong,C.c_int,C.c_int,C.c_uint,C.c_uint]
class A(C.Structure):
    _fields_=[('x',C.c_int),('y',C.c_int),('w',C.c_int),('h',C.c_int),('b',C.c_int),('d',C.c_int),('v',C.c_void_p),('root',C.c_ulong),('cl',C.c_int),('bg',C.c_int),('wg',C.c_int),('bs',C.c_int),('bp',C.c_ulong),('bx',C.c_ulong),('su',C.c_int),('cm',C.c_ulong),('mi',C.c_int),('map',C.c_int),('pad',C.c_long*20)]
X.XGetWindowAttributes.argtypes=[C.c_void_p,C.c_ulong,C.POINTER(A)]
H=C.CFUNCTYPE(C.c_int,C.c_void_p,C.c_void_p)(lambda a,b:0);X.XSetErrorHandler(H)
d=None
for _ in range(60):
    d=X.XOpenDisplay(disp.encode())
    if d:break
    time.sleep(.1)
root=X.XDefaultRootWindow(d)
def win():
    r,p,ch,n=C.c_ulong(),C.c_ulong(),C.POINTER(C.c_ulong)(),C.c_uint()
    X.XQueryTree(d,root,C.byref(r),C.byref(p),C.byref(ch),C.byref(n))
    for i in range(n.value):
        a=A()
        if X.XGetWindowAttributes(d,ch[i],C.byref(a)) and a.map==2 and a.w>100:return ch[i]
def sync():X.XSync(d,0)
def code(sym,down):T.XTestFakeKeyEvent(d,X.XKeysymToKeycode(d,sym),down,0);sync()
N={'return':0xff0d,'comma':0x2c,'period':0x2e,'page_up':0xff55,'page_down':0xff56,'home':0xff50,'end':0xff57,'back':0xff08,'ctrl':0xffe3,'shift':0xffe1,'alt':0xffe9,'enter':0xff0d,'right':0xff53,'left':0xff51,'up':0xff52,'down':0xff54,'esc':0xff1b,'tab':0xff09,'space':0x20}
def key(combo):
    *m,k=combo.split('+');ks=N.get(k) or ord(k)
    for x in m:code(N[x],1)
    code(ks,1);code(ks,0)
    for x in reversed(m):code(N[x],0)
    time.sleep(.05)
X.XChangeKeyboardMapping.argtypes=[C.c_void_p,C.c_int,C.c_int,C.c_void_p,C.c_int]
X.XDisplayKeycodes.argtypes=[C.c_void_p,C.c_void_p,C.c_void_p]
spare={}
def borrow(ks):
    # A letter without a key gets one of the last, unused keys.
    if ks not in spare:
        spare[ks]=247-len(spare);X.XChangeKeyboardMapping(d,spare[ks],2,(C.c_ulong*2)(ks,ks),1);sync();time.sleep(.15)
    return spare[ks]
def typ(s,gap=.012):
    for c in s:
        if ord(c)>255:
            kc=borrow(0x1000000+ord(c));T.XTestFakeKeyEvent(d,kc,1,0);T.XTestFakeKeyEvent(d,kc,0,0);sync();time.sleep(.03);continue
        ks=ord(c);kc=X.XKeysymToKeycode(d,ks);sh=X.XkbKeycodeToKeysym(d,kc,0,0)!=ks
        if sh:code(N['shift'],1)
        T.XTestFakeKeyEvent(d,kc,1,0);T.XTestFakeKeyEvent(d,kc,0,0);sync()
        if sh:code(N['shift'],0)
        time.sleep(gap)
def move(x,y):T.XTestFakeMotionEvent(d,-1,x,y,0);sync()
def wheel(b,n):
    for _ in range(n):T.XTestFakeButtonEvent(d,b,1,0);T.XTestFakeButtonEvent(d,b,0,0);sync();time.sleep(.04)
def shot(n):
    time.sleep(.5);subprocess.run(['import','-display',disp,'-window','root',f'{out}/{n}.png'],check=True,timeout=20)
def run(s,wait=.7):typ(s);key('enter');time.sleep(wait)
class CM(C.Structure):
    _fields_=[('type',C.c_int),('serial',C.c_ulong),('send',C.c_int),('d',C.c_void_p),('w',C.c_ulong),('msg',C.c_ulong),('fmt',C.c_int),('l',C.c_long*5),('pad',C.c_long*24)]
def again():
    # Close the window as its button does, and start the terminal once more.
    X.XInternAtom.argtypes=[C.c_void_p,C.c_char_p,C.c_int];X.XInternAtom.restype=C.c_ulong
    X.XSendEvent.argtypes=[C.c_void_p,C.c_ulong,C.c_int,C.c_long,C.c_void_p]
    e=CM(type=33,send=1,w=w,fmt=32,msg=X.XInternAtom(d,b'WM_PROTOCOLS',0));e.l[0]=X.XInternAtom(d,b'WM_DELETE_WINDOW',0)
    X.XSendEvent(d,w,0,0,C.byref(e));sync()
    for _ in range(50):
        if not win():break
        time.sleep(.1)
    subprocess.Popen([os.environ['TERMINAL_BINARY'],'-o','window.opacity=1.0'],cwd=os.environ['HOME'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    place()
def place():
    global w
    w=None
    for _ in range(100):
        w=win()
        if w:break
        time.sleep(.1)
    assert w,'no window'
    X.XMoveResizeWindow(d,w,0,0,1100,700);sync();time.sleep(1.2);X.XSetInputFocus(d,w,1,0);sync();time.sleep(1.3)
place()
for line in open(sys.argv[3]):
    line=line.rstrip('\n')
    if not line:continue
    op,_,a=line.partition(' ')
    if op=='type':typ(a)
    elif op=='run':run(a)
    elif op=='key':key(a)
    elif op=='shot':shot(a)
    elif op=='size':a,b=map(int,a.split());X.XMoveResizeWindow(d,w,0,0,a,b);sync();time.sleep(1)
    elif op=='sleep':time.sleep(float(a))
    elif op=='move':move(*map(int,a.split()))
    elif op=='click':b,*at=map(int,a.split());at and move(*at);time.sleep(.15);wheel(b,1)
    elif op=='drag':
        a,b,x,y=map(int,a.split());move(a,b);time.sleep(.2);T.XTestFakeButtonEvent(d,1,1,0);sync()
        for i in range(1,9):time.sleep(.05);move(a+(x-a)*i//8,b+(y-b)*i//8)
        T.XTestFakeButtonEvent(d,1,0,0);sync()
    elif op=='again':again()
    elif op=='wheel':b,n=map(int,a.split());wheel(b,n)

