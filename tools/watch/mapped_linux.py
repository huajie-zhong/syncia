"""What does Linux tell about a write through a memory mapping?   mapped_linux.py <folder> [seconds]"""
import ctypes, mmap, os, sys, tempfile, time
folder = tempfile.mkdtemp(prefix='syncia-mapped-', dir=sys.argv[1]); p = folder + '/x'; limit = float(sys.argv[2]) if len(sys.argv) > 2 else 45
with open(p, 'wb') as f: f.write(b'0' * 4096)
libc = ctypes.CDLL(None, use_errno=True); fd = libc.inotify_init1(0o4000); assert libc.inotify_add_watch(fd, os.fsencode(folder), 0xfff) > 0      # every kind of event
def events():
    try: return len(os.read(fd, 65536)) // 16
    except BlockingIOError: return 0
with open(p, 'r+b') as f: m = mmap.mmap(f.fileno(), 4096)
time.sleep(.1); events(); last = os.stat(p).st_mtime_ns
def write(name, b):
    global last
    m[:4] = b; time.sleep(.05); n = events(); t = os.stat(p).st_mtime_ns; print(f'{name:28} new time: {t != last!s:5}  events: {n}'); last = t
for i in range(1, 4): write(f'write {i}', b'%04d' % i)
m.flush(); write('first write after a flush', b'aaaa'); write('one more', b'bbbb')
start = time.time()
while time.time() - start < limit:
    m[:4] = b'%04d' % (int(time.time() * 2) % 9999); time.sleep(.5)
    if os.stat(p).st_mtime_ns != last: print(f'writing on without a flush: a new time after {time.time() - start:.0f} s, events: {events()}'); break
else: print(f'writing on without a flush: no new time within {limit:.0f} s')
m.close(); os.remove(p); os.rmdir(folder)
