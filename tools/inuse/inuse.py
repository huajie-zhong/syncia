"""Can Syncia notice that another program has a file open, before it takes the file out?
  inuse.py <empty folder>
Windows: open it without sharing writes. Linux: ask for a read lease, which is only given if nobody has it open for writing."""
import os, subprocess, sys, time
WIN = os.name == 'nt'; F = os.path.join(sys.argv[1], 'a'); broke = []
if WIN:
    import ctypes; from ctypes import wintypes as t
    k = ctypes.WinDLL('kernel32', use_last_error=True); k.CreateFileW.restype = t.HANDLE; k.CreateFileW.argtypes = [t.LPCWSTR, t.DWORD, t.DWORD, ctypes.c_void_p, t.DWORD, t.DWORD, t.HANDLE]; k.CloseHandle.argtypes = [t.HANDLE]
    def claim():
        h = k.CreateFileW(F, 0x80010000, 1 | 4, None, 3, 0x80, None)      # read and delete; others may read and delete, not write
        return h if h != t.HANDLE(-1).value else 'refused, error %d' % ctypes.get_last_error()
    def drop(h): k.CloseHandle(h)
    OPEN = "import ctypes,sys,time;from ctypes import wintypes as t;k=ctypes.WinDLL('kernel32',use_last_error=True);k.CreateFileW.restype=t.HANDLE;k.CreateFileW.argtypes=[t.LPCWSTR,t.DWORD,t.DWORD,ctypes.c_void_p,t.DWORD,t.DWORD,t.HANDLE];h=k.CreateFileW(sys.argv[1],%s,7,None,3,0x80,None);assert h!=t.HANDLE(-1).value,ctypes.get_last_error();"
    WRITE, READ = OPEN % '0xC0000000', OPEN % '0x80000000'
else:
    import fcntl, signal
    signal.signal(signal.SIGIO, lambda *a: broke.append(1))
    def claim():
        h = os.open(F, os.O_RDONLY)
        try: fcntl.fcntl(h, fcntl.F_SETLEASE, fcntl.F_RDLCK); return h
        except OSError as e: os.close(h); return f'refused, {e.strerror}'
    drop = os.close; WRITE, READ = ("import sys,time;f=open(sys.argv[1],%r,buffering=0);" % m for m in ('r+b', 'rb'))
def child(code): p = subprocess.Popen([sys.executable, '-c', code, F], stdout=subprocess.PIPE, text=True); return p
def fresh():
    for n in ('', '.out', '.new'):
        if os.path.exists(F + n): os.remove(F + n)
    open(F, 'w').write('base')
fresh(); h = claim(); print('nobody has it open:', 'noticed wrongly, ' + h if isinstance(h, str) else 'free'); isinstance(h, str) or drop(h)
MAP = "import sys,time,mmap;f=open(sys.argv[1],'r+b');m=mmap.mmap(f.fileno(),4);f.close();"
for name, code in (('open for writing', WRITE), ('open for reading', READ), ('only mapped for writing', MAP)):
    fresh(); p = child(code + "print(1,flush=True);time.sleep(60)"); p.stdout.readline(); h = claim(); print(name + ':', h if isinstance(h, str) else 'NOT NOTICED'); isinstance(h, str) or drop(h); p.kill(); p.wait()
fresh(); h = claim()                                                      # somebody wants to write while we hold it and swap
p = child("import sys,time;t=time.time();n=0\nwhile 1:\n try: f=open(sys.argv[1],'r+b',buffering=0);break\n except OSError: n+=1;time.sleep(.01)\nprint('%.2f s, refused %d times'%(time.time()-t,n),flush=True);f.write(b'LATE');f.close()")
time.sleep(.5); print('told that somebody waits:', bool(broke)); os.rename(F, F + '.out'); open(F + '.new', 'w').write('new!'); os.rename(F + '.new', F); drop(h); print('they waited', p.stdout.readline().strip()); p.wait()
print('their save went into the', 'old file' if open(F + '.out').read() == 'LATE' else 'new file' if open(F).read() == 'LATE' else 'NOWHERE')
n = 2000; s = time.perf_counter()
for _ in range(n): drop(claim())
print('cost per file: %.1f us' % ((time.perf_counter() - s) / n * 1e6)); [os.remove(F + x) for x in ('', '.out')]
