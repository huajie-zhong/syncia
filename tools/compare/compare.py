#!/usr/bin/env python3
"""Syncia and Syncthing side by side: two copies on one machine, the same files, default settings.

  compare.py syncia <program> [files]
  compare.py syncthing <program> [files]

Prints for both copies together: time and CPU time until all files are there, the time until one save arrives,
a burst like a branch switch, and CPU, memory and written bytes while nothing happens. Nothing leaves this machine.
"""
import os, random, re, shutil, signal, subprocess, sys, tempfile, time

TOP = tempfile.mkdtemp(prefix='compare-'); WINDOWS = os.name == 'nt'

def cost(pid):
    """CPU seconds, bytes of memory, bytes written."""
    if WINDOWS:
        import ctypes, ctypes.wintypes as w
        k = ctypes.WinDLL('kernel32'); k.OpenProcess.restype = w.HANDLE; h = w.HANDLE(k.OpenProcess(0x1000, False, pid))
        t = [w.FILETIME() for _ in range(4)]; k.GetProcessTimes(h, *map(ctypes.byref, t))
        m = (ctypes.c_size_t * 9)(); m[0] = 0; ctypes.cast(m, ctypes.POINTER(w.DWORD))[0] = ctypes.sizeof(m); k.K32GetProcessMemoryInfo(h, m, ctypes.sizeof(m))
        io = (ctypes.c_ulonglong * 6)(); k.GetProcessIoCounters(h, io); k.CloseHandle(h)
        return sum((x.dwHighDateTime << 32 | x.dwLowDateTime) / 1e7 for x in t[2:]), m[2], io[4]
    f = open(f'/proc/{pid}/stat').read().rsplit(')', 1)[1].split(); io = dict(l.split(': ') for l in open(f'/proc/{pid}/io').read().splitlines())
    return (int(f[11]) + int(f[12])) / os.sysconf('SC_CLK_TCK'), int(f[21]) * 4096, int(io['write_bytes'])

class Syncia:
    def __init__(self, exe):
        self.exe = exe; self.env = [dict(os.environ, SYNCIA_HOME=f'{TOP}/{x}/home') for x in 'ab']
        p = subprocess.Popen([exe, 'pair', '--port', '47001'], env=self.env[0], stdout=subprocess.PIPE, text=True); code = re.search(r'pair (\S+)', p.stdout.readline())[1]
        self.do(1, 'pair', code, '127.0.0.1:47001'); p.wait()
        for i in 0, 1: self.do(i, 'at', f'127.0.0.1:{47012 - i}'); self.do(i, 'add', 'Work', f'{TOP}/{"ab"[i]}/Work')
    def do(self, i, *a): return subprocess.run([self.exe, *a], env=self.env[i], check=True, capture_output=True, text=True).stdout
    def start(self): return [subprocess.Popen([self.exe, 'run', '--port', str(47011 + i)], env=self.env[i], stdout=open(f'{TOP}/{i}.log', 'w'), stderr=subprocess.STDOUT) for i in (0, 1)]

class Syncthing:
    def __init__(self, exe):
        self.exe = exe; ids = []
        for x in 'ab':
            subprocess.run([exe, 'generate', '--home', f'{TOP}/{x}/home', '--no-port-probing'], check=True, capture_output=True)
            ids.append(subprocess.run([exe, 'device-id', '--home', f'{TOP}/{x}/home'], check=True, capture_output=True, text=True).stdout.strip())
        for i, x in enumerate('ab'):
            at = f'{TOP}/{x}/home/config.xml'; s = open(at, encoding='utf-8').read()
            s = re.sub(r'\n    <(folder|device) .*?</\1>(?=\n)', '', s, flags=re.S)
            devices = ''.join(f'<device id="{d}" name="{n}" compression="metadata"><address>tcp://127.0.0.1:{22011 + n}</address></device>' for n, d in enumerate(ids))
            folder = f'<folder id="work" label="Work" path="{TOP}/{x}/Work" type="sendreceive" rescanIntervalS="3600" fsWatcherEnabled="true" fsWatcherDelayS="10"><filesystemType>basic</filesystemType>' + ''.join(f'<device id="{d}"/>' for d in ids) + '</folder>'
            s = re.sub(r'(<configuration[^>]*>)', lambda m: m[1] + folder + devices, s, count=1)
            for k, v in dict(globalAnnounceEnabled='false', localAnnounceEnabled='false', relaysEnabled='false', natEnabled='false', crashReportingEnabled='false', urAccepted='-1', autoUpgradeIntervalH='0', listenAddress=f'tcp://127.0.0.1:{22011 + i}').items():
                s, n = re.subn(f'<{k}>.*?</{k}>', f'<{k}>{v}</{k}>', s); assert n, k
            s = re.sub(r'<address>127.0.0.1:\d+</address>', f'<address>127.0.0.1:{22021 + i}</address>', s); open(at, 'w', encoding='utf-8').write(s)
    def start(self): return [subprocess.Popen([self.exe, 'serve', '--home', f'{TOP}/{x}/home', '--no-browser', '--no-upgrade'], env=dict(os.environ, STMONITORED='yes'), stdout=open(f'{TOP}/{x}.log', 'w'), stderr=subprocess.STDOUT) for x in 'ab']

def main(kind, exe, files='20000'):
    rng = random.Random(1); a, b = f'{TOP}/a/Work', f'{TOP}/b/Work'; os.makedirs(a); os.makedirs(b); files = int(files)
    names = [f'{i % 97}/{i % 7}/{i}.txt' for i in range(files)]
    def put(name, body):
        os.makedirs(os.path.dirname(f'{a}/{name}'), exist_ok=True)
        with open(f'{a}/{name}', 'wb') as f: f.write(body)
    def there(want, limit=600):
        t = time.time()
        for name, body in want.items():
            while True:
                try:
                    if os.path.getsize(f'{b}/{name}') == len(body) and open(f'{b}/{name}', 'rb').read() == body: break
                except OSError: pass
                if time.time() - t > limit: sys.exit(f'{name} did not arrive')
                time.sleep(.02)
    want = {n: rng.randbytes(int(200 * 1.0006 ** rng.randrange(8000))) for n in names}
    for n, body in want.items(): put(n, body)
    app = {'syncia': Syncia, 'syncthing': Syncthing}[kind](exe); ps = []
    def total(): return [sum(x) for x in zip(*(cost(p.pid) for p in ps))]
    def show(what, since, was):
        now = total(); print(f'{what:34} {time.time() - since:7.1f} s  CPU {now[0] - was[0]:7.2f} s  memory {now[1] / 2e6:6.0f} MB each  written {(now[2] - was[2]) / 1e6:7.1f} MB', flush=True)
    try:
        t = time.time(); ps += app.start(); there(want); show(f'{files} files, {sum(map(len, want.values())) / 1e6:.0f} MB', t, [0, 0, 0])
        time.sleep(45); t = time.time(); was = total(); time.sleep(30); show('nothing happens', t, was)
        for k in 1, 2, 3:
            time.sleep(rng.random() * 3 + 3); n = names[k * 100]; body = rng.randbytes(3000 + k); t = time.time(); was = total(); put(n, body); there({n: body}); show('one save', t, was)
        time.sleep(15); some = {n: rng.randbytes(5000 + i) for i, n in enumerate(names[:2000])}; t = time.time(); was = total()
        for n, body in some.items(): put(n, body)
        there(some); show('2,000 files at once', t, was)
    finally:
        for p in ps: p.terminate(); p.wait()
        shutil.rmtree(TOP, ignore_errors=True)

if __name__ == '__main__': signal.signal(signal.SIGTERM, lambda *_: sys.exit(1)); main(*sys.argv[1:]) if len(sys.argv) > 2 else sys.exit(__doc__)
