"""Somebody creates the file anew between "old one out" and "new one in".   race.py [seconds]

1. By hand: another *process* saves the file exactly in the gap, for each way to put a file in; and again while a
   refused batch puts the old file back. Is that save still in the file, or gone without a trace?
2. By chance: the other process saves (write a temporary file, replace) as fast as it can while Syncia swaps. Every save
   is numbered; each one must be seen in the file, in what came out, or have been replaced by the writer's own next one.
"""
import ctypes, os, shutil, subprocess, sys, tempfile, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from files import *
if WINDOWS:
    k.MoveFileExW.argtypes = [w.LPCWSTR, w.LPCWSTR, w.DWORD]
    def move(a, b, flags):
        for _ in range(400):
            if k.MoveFileExW(a, b, flags): return True
            e = ctypes.get_last_error()
            if e not in (5, 32): break                                  # somebody has it open for a moment
            time.sleep(.001)
        if e in (80, 183, 2): return False                              # there is one already / there is none
        raise ctypes.WinError(e)
    WAYS = {'replace': lambda a, b: move(a, b, 1), 'only if free': lambda a, b: move(a, b, 0)}
else:
    libc = ctypes.CDLL(None, use_errno=True)
    def at2(a, b, flags):
        if not libc.renameat2(-100, os.fsencode(a), -100, os.fsencode(b), flags): return True
        e = ctypes.get_errno()
        if e in (17, 2): return False
        raise OSError(e, os.strerror(e))
    WAYS = {'replace': lambda a, b: at2(a, b, 0), 'only if free': lambda a, b: at2(a, b, 1), 'exchange': lambda a, b: at2(a, b, 2)}
def put(p, b):
    with open(p, 'wb') as f: f.write(b)
def get(p):
    for _ in range(400):
        try: f = shared(p, False); b = f.read(); f.close(); return b
        except FileNotFoundError: return None
        except OSError: time.sleep(.001)

def saver(folder):                                                      # the other process, on command
    p = subprocess.Popen([sys.executable, '-I', os.path.abspath(__file__), 'save', folder + '/live'], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    def save(b): p.stdin.write(b + b'\n'); p.stdin.flush(); assert p.stdout.readline().strip() == b'saved'
    return p, save
def by_hand(folder):
    live, new, slot = (folder + '/' + n for n in ('live', 'new', 'slot')); p, save = saver(folder)
    def where(b): return [n for n in ('live', 'new', 'slot') if get(folder + '/' + n) == b] or 'GONE'
    for name, way in WAYS.items():
        for f in (live, new, slot):
            if os.path.exists(f): os.remove(f)
        put(live, b'old'); put(new, b'new')
        if name == 'exchange': save(b'theirs'); ok = way(new, live)       # there is no gap: the save is either before or after
        else: WAYS['only if free'](live, slot); save(b'theirs'); ok = way(new, live)
        print(f'  new one in, {name:13} moved: {ok!s:5}  the save is in: {where(b"theirs")}   old version in: {where(b"old") if name != "exchange" else "replaced by the save itself"}')
    for name, way in WAYS.items():
        if name == 'exchange': continue
        for f in (live, new, slot):
            if os.path.exists(f): os.remove(f)
        put(slot, b'edited'); put(new, b'new'); save(b'theirs'); ok = way(slot, live)
        print(f'  old one back, {name:11} moved: {ok!s:5}  the save is in: {where(b"theirs")}   first edit in: {where(b"edited")}')
    p.stdin.close(); p.wait()

def by_chance(folder, name, seconds):
    way = WAYS[name]; live, new, slot = (folder + '/' + n for n in ('live', 'new', 'slot')); put(live, b'0')
    p = subprocess.Popen([sys.executable, '-I', os.path.abspath(__file__), 'storm', folder, str(seconds)], stdout=subprocess.PIPE)
    seen = set(); mine = refused = n = 0; end = time.time() + seconds + .5
    while time.time() < end:
        n += 1; put(new, b's%d' % n)
        if name == 'exchange':
            if not way(new, live): continue
            seen.add(get(new)); mine += 1
        else:
            if not WAYS['only if free'](live, slot): continue
            seen.add(get(slot))
            if way(new, live): mine += 1
            else: refused += 1
            os.remove(slot)
    out = p.communicate()[0].split(); saves = int(out[0]); own = set(out[1:]); last = get(live)
    # a save is accounted for if Syncia took it out, if the writer itself saw it replaced (it looks before each save), or if it is there now
    lost = [i for i in range(1, saves + 1) if b'%d' % i not in seen and b'%d' % i not in own and last != b'%d' % i]
    print(f'  {name:13} {n} swaps, {mine} in, {refused} refused because of a save in the gap; {saves} saves, {len(lost)} gone without a trace')

if sys.argv[1:2] == ['save']:
    for line in sys.stdin.buffer:
        put(sys.argv[2] + '~', line.strip()); os.replace(sys.argv[2] + '~', sys.argv[2]); print('saved', flush=True)
elif sys.argv[1:2] == ['storm']:
    live = sys.argv[2] + '/live'; end = time.time() + float(sys.argv[3]); i = 0; own = []
    while time.time() < end:
        i += 1; put(live + '~', b'%d' % i)
        if WINDOWS or 'exchange' not in WAYS:
            while not move(live, live + '.mine', 1) and os.path.exists(live): pass
            if os.path.exists(live + '.mine'): own.append(get(live + '.mine')); os.remove(live + '.mine')
            while not move(live + '~', live, 0):                          # their save must not hide Syncia's gap from the count
                if move(live, live + '.mine', 1): own.append(get(live + '.mine')); os.remove(live + '.mine')
        else:
            while True:
                if at2(live + '~', live, 2): own.append(get(live + '~')); break      # exchange: what this save replaced
                if at2(live + '~', live, 1): break                        # it hit Syncia's gap
    print(i, *(o.decode() for o in own if o))
else:
    s = float(sys.argv[1]) if len(sys.argv) > 1 else 5
    folder = tempfile.mkdtemp(prefix='syncia-race-')
    try:
        print('By hand'); by_hand(folder)
        print('By chance')
        for name in WAYS:
            d = folder + '/' + name.replace(' ', ''); os.mkdir(d); by_chance(d, name, s)
    finally: shutil.rmtree(folder, ignore_errors=True)
