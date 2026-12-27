#!/bin/bash
# The Ubuntu half of measure.ps1. Writes only to a new folder in Ubuntu's home and the
# shared temporary folder given as $1. Lists ~/code by name and size, opens no file in it.
t=$(mktemp -d "$HOME/.syncia-measure-XXXXXX") || exit 1
trap 'rm -rf "$t"; [ -e "$t" ] && echo "NOT removed: $t" || echo "Ubuntu folder removed"' EXIT
echo "kernel $(uname -r); systemd: $(ps -p 1 -o comm=); $(findmnt -no FSTYPE,OPTIONS / | cut -c1-80); $(git --version 2>/dev/null)"
command -v python3 >/dev/null || { echo "no python3 in Ubuntu"; exit 0; }
python3 - "$t" "$1" <<'P'
import ctypes, os, statistics, struct, sys, threading, time
t, shared = sys.argv[1:]
libc = ctypes.CDLL(None, use_errno=True)

def ms(f):
    a = time.perf_counter(); f(); return (time.perf_counter() - a) * 1000

def write(p, n=3000):
    with open(p, 'wb') as f: f.write(os.urandom(n))

r = []
for i in range(30):
    with open(f'{t}/big{i}', 'wb') as f:
        f.write(os.urandom(4 << 20)); f.flush(); r.append(ms(lambda: os.fsync(f.fileno())))
print(f'fsync of a 4 MB file: ms p50 {statistics.median(r):.1f} max {max(r):.1f}')

os.makedirs(f'{t}/a'); os.makedirs(f'{t}/b')
for i in range(5000): write(f'{t}/a/{i}')
def swap():
    for i in range(5000):
        write(f'{t}/b/{i}')
        if libc.renameat2(-100, f'{t}/b/{i}'.encode(), -100, f'{t}/a/{i}'.encode(), 2):
            raise OSError(ctypes.get_errno(), 'renameat2 exchange')
try: print(f'write and exchange 5,000 files: {ms(swap):.0f} ms; syncfs {ms(os.sync):.0f} ms')
except (OSError, AttributeError) as e: print('exchange not available:', e)

class Notify:
    def __init__(self, path):
        self.fd = libc.inotify_init1(0o4000); self.names = set(); self.lost = 0
        if libc.inotify_add_watch(self.fd, path.encode(), 0x2 | 0x8 | 0x80 | 0x100) < 0: raise OSError(ctypes.get_errno(), 'inotify')
    def drain(self):
        try: b = os.read(self.fd, 1 << 20)
        except BlockingIOError: return
        at = 0
        while at < len(b):
            _, mask, _, n = struct.unpack_from('iIII', b, at)
            self.lost += bool(mask & 0x4000)
            self.names.add(b[at + 16:at + 16 + n].rstrip(b'\0').decode()); at += 16 + n
    def wait(self, name, s):
        a = time.perf_counter()
        while time.perf_counter() - a < s:
            self.drain()
            if name in self.names: return f'{(time.perf_counter() - a) * 1000:.0f} ms'
            time.sleep(.002)
        return f'not within {s} s'

os.makedirs(f'{t}/w'); n = Notify(f'{t}/w'); stop = False
def reader():
    while not stop: n.drain(); time.sleep(.02)
th = threading.Thread(target=reader); th.start()
burst = ms(lambda: [write(f'{t}/w/{i}', 10) for i in range(30000)])
time.sleep(.5); stop = True; th.join(); n.drain()
print(f'inotify, 30,000 files in {burst:.0f} ms, read every 20 ms: overflows {n.lost}, never reported {30000 - len([x for x in n.names if x])}')

# Does Ubuntu see a write made by a Windows program through \\wsl.localhost?
import subprocess
os.makedirs(f'{t}/x'); n = Notify(f'{t}/x')
try:
    target = subprocess.run(['wslpath', '-w', f'{t}/x'], capture_output=True, text=True).stdout.strip()
    subprocess.run(['powershell.exe', '-NoProfile', '-Command', f"[IO.File]::WriteAllText('{target}\\fromwindows', 'x')"], timeout=30, cwd=shared, capture_output=True)
    print('write from Windows into Ubuntu seen by inotify:', n.wait('fromwindows', 3))
except (OSError, subprocess.SubprocessError) as e: print('Windows program could not be started from Ubuntu:', type(e).__name__)

for f in ('fs/inotify/max_user_watches', 'fs/inotify/max_queued_events'):
    print(f, open('/proc/sys/' + f).read().strip())

root = os.path.expanduser('~/code')
if not os.path.isdir(root): print('~/code not found'); sys.exit()
skip = {'node_modules', 'target', '.venv', '__pycache__', '.mypy_cache', '.pytest_cache', '.ruff_cache', '.next', '.turbo'}
files = dirs = size = repos = links = execs = foreign = denied = trees = treefiles = sub = lfs = ref = 0
todo, a, me = [(root, False)], time.perf_counter(), os.getuid()
while todo and time.perf_counter() - a < 90:
    d, agent = todo.pop()
    try: entries = list(os.scandir(d))
    except OSError: denied += 1; continue
    for e in entries:
        if e.is_symlink(): links += 1; continue
        if e.is_dir():
            if e.name in skip: continue
            dirs += 1; repos += e.name == '.git'
            if d.endswith('/.git'): sub += e.name == 'modules'; lfs += e.name == 'lfs'; ref += e.name == 'reftable'
            tree = d.endswith('/.claude/worktrees'); trees += tree
            todo.append((e.path, agent or tree)); continue
        try: s = e.stat()
        except OSError: denied += 1; continue
        files += 1; size += s.st_size; treefiles += agent; execs += bool(s.st_mode & 0o100); foreign += s.st_uid != me
print(f"~/code{' (stopped at the time limit)' if todo else ''}: {time.perf_counter() - a:.1f} s; files {files}, directories {dirs}, {size / 1e9:.2f} GB, links {links}, executable {execs}, owned by others {foreign}, denied {denied}")
print(f'git folders {repos}, submodules {sub}, LFS {lfs}, reftable {ref}; agent worktrees {trees} with {treefiles} files')
P
