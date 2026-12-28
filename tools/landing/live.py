"""Can a checkout be replaced in a repo that is in use?  Runs on Windows and Linux, needs git and Python 3.12.

  live.py [seconds per size] [planted bug]      default 60
      blind    no second look under the locks
      nowait   lets go of the index without waiting for git processes that may have read the old one

Makes its own repo in a temporary folder and deletes it afterwards. No other repo, no git
setting and no network is touched. While "landings" (design/spec/safety.md, 12-14) replace
20, 200 and 1,000 files at a time, three other programs work in the same repo:
  agent    edits files, runs git add and git commit
  poller   runs git status without pause, as an editor does
  reader   holds files open for a moment without allowing their replacement, as a scanner may

`git commit` reads the index before it locks it. If a landing falls in between, git writes its
old copy back, and the next commit undoes the landing. So the index lock is kept until every
git process that was running when the index was replaced has ended.

Checked: no commit and no saved edit is lost, no commit undoes a landing, git fsck is clean, the files equal git's
records, and git need not read landed files again. Measured: how long git's locks are held
and how often the other programs or the landing were refused.
"""
import hashlib, json, os, random, shutil, statistics, stat, struct, subprocess, sys, tempfile, threading, time

WINDOWS = os.name == 'nt'
ENV = {**{k: v for k, v in os.environ.items() if not k.startswith('GIT_')}, 'GIT_CONFIG_GLOBAL': os.devnull, 'GIT_CONFIG_SYSTEM': os.devnull, 'GIT_CONFIG_NOSYSTEM': '1',
       'GIT_AUTHOR_NAME': 't', 'GIT_AUTHOR_EMAIL': 't@t', 'GIT_COMMITTER_NAME': 't', 'GIT_COMMITTER_EMAIL': 't@t', 'GIT_TERMINAL_PROMPT': '0'}
FILES = [f'src/m{i % 40}/f{i}.txt' for i in range(1500)]
AGENT = FILES[1300:]                                                    # the agent works here; landings touch everything, so they collide at times

BUG = sys.argv[2] if len(sys.argv) > 2 else ''

class Refused(Exception): pass                                           # rolled back, nothing changed

def read(p):
    for _ in range(100):
        try:
            with open(p, 'rb') as f: return f.read()
        except FileNotFoundError: return None
        except PermissionError: time.sleep(.005)
    raise PermissionError(p)

if WINDOWS:
    import ctypes, ctypes.wintypes as w
    class Entry(ctypes.Structure):
        _fields_ = [('size', w.DWORD), ('usage', w.DWORD), ('pid', w.DWORD), ('heap', ctypes.c_size_t), ('module', w.DWORD), ('threads', w.DWORD),
                    ('parent', w.DWORD), ('priority', w.LONG), ('flags', w.DWORD), ('name', w.WCHAR * 260)]
    k32 = ctypes.WinDLL('kernel32'); k32.CreateToolhelp32Snapshot.restype = w.HANDLE
    for f in (k32.Process32FirstW, k32.Process32NextW): f.argtypes = [w.HANDLE, ctypes.POINTER(Entry)]
    k32.CloseHandle.argtypes = [w.HANDLE]
    def gits():
        h = k32.CreateToolhelp32Snapshot(2, 0); e = Entry(); e.size = ctypes.sizeof(e); found = set(); more = k32.Process32FirstW(h, ctypes.byref(e))
        while more:
            if e.name.lower() in ('git.exe', 'git-remote-https.exe'): found.add(e.pid)
            more = k32.Process32NextW(h, ctypes.byref(e))
        k32.CloseHandle(h); return found
else:
    def gits():
        found = set()
        for d in os.listdir('/proc'):
            try:
                if d.isdigit() and open(f'/proc/{d}/comm').read() == 'git\n' and open(f'/proc/{d}/stat').read().rsplit(') ', 1)[1][0] != 'Z': found.add(int(d))
            except OSError: pass
        return found

def outlast(pids, seconds):
    """Waits until these processes have ended. False if some are still there."""
    end = time.perf_counter() + seconds
    while pids := pids & gits():
        if time.perf_counter() > end: return False
        time.sleep(.004)
    return True

class Repo:
    def __init__(self, root):
        self.root = root + '/'; self.dir = self.root + '.git/'
        os.makedirs(root); self.git('init', '-q', '-b', 'main'); self.git('config', 'core.autocrlf', 'false'); self.git('config', 'gc.auto', '0')
        for i, p in enumerate(FILES): os.makedirs(os.path.dirname(self.root + p), exist_ok=True); open(self.root + p, 'wb').write(f'{p} start\n'.encode() * (1 + i % 60))
        self.git('add', '-A'); self.git('commit', '-qm', 'start')
    def git(self, *a, check=True, stdin=None, **env):
        r = subprocess.run(['git', *a], cwd=self.root, env={**ENV, **env}, input=stdin, capture_output=True)
        if check and r.returncode: raise RuntimeError(f'git {a}: {r.stderr.decode()[-400:]}')
        return r.stdout.decode().rstrip() if check else r
    def tip(self): return (read(self.dir + 'refs/heads/main') or b'').decode().strip()

def entries(index):
    """{path: (offset, object, flags)} of a version 2 index"""
    magic, version, count = struct.unpack('>4sII', index[:12]); assert magic == b'DIRC' and version == 2, version
    at = 12; out = {}
    for _ in range(count):
        flags = struct.unpack('>H', index[at + 60:at + 62])[0]; end = index.index(b'\0', at + 62); out[index[at + 62:end].decode()] = (at, index[at + 40:at + 60], flags); at += (end - at + 8) // 8 * 8
    return out

def incoming(repo, rng, count, serial, folder):
    """Stands for what the other laptop sent: a commit on top of the present one, its objects already here."""
    base = repo.tip(); idx = f'{folder}/incoming'; body = {p: f'{p} landing {serial} {rng.random()}\n'.encode() * rng.randint(1, 60) for p in rng.sample(FILES, count)}
    if os.path.exists(idx): os.remove(idx)
    repo.git('read-tree', base, GIT_INDEX_FILE=idx)
    fast = b''.join(b'blob\nmark :%d\ndata %d\n%s\n' % (i + 1, len(b), b) for i, b in enumerate(body.values()))
    marks = f'{folder}/marks'; repo.git('fast-import', '--quiet', '--export-marks=' + marks, stdin=fast)
    ids = dict(l.split() for l in open(marks).read().splitlines()); listing = ''.join(f'100644 {ids[f":{i + 1}"]}\t{p}\n' for i, p in enumerate(body))
    repo.git('update-index', '--index-info', stdin=listing.encode(), GIT_INDEX_FILE=idx)
    commit = repo.git('commit-tree', repo.git('write-tree', GIT_INDEX_FILE=idx), '-p', base, '-m', f'landing {serial}')
    return base, commit, body, open(idx, 'rb').read()

def patiently(what, *a, end):
    """A program may hold the file for a moment. Retries share one second."""
    while True:
        try: return what(*a)
        except PermissionError as e:
            if time.perf_counter() > end[0]: raise Refused(f'held open: {os.path.basename(str(a[0]))}') from e
            time.sleep(.004)

def place(a, b):                                                         # never replaces
    if WINDOWS: os.rename(a, b)
    else: os.link(a, b); os.unlink(a)

def land(repo, base, commit, body, index, side, note):
    """Locks, checks, swaps files, moves branch and index last. Any failure before that puts everything back."""
    known = entries(read(repo.dir + 'index')); old_index = read(repo.dir + 'index'); before = {}
    for p in body:                                                       # decided on this state
        b = read(repo.root + p); before[p] = b
        if b is None or hashlib.sha1(b'blob %d\0' % len(b) + b).digest() != known[p][1]: raise Refused('edited here')
    fresh = {}; os.makedirs(side)
    for i, (p, b) in enumerate(body.items()):                            # written before any lock
        with open(f'{side}/{i}.new', 'wb') as f: f.write(b)
        s = os.stat(f'{side}/{i}.new'); fresh[p] = s
    names = ['index', 'HEAD', 'refs/heads/main']; held = []; done = []; end = [time.perf_counter() + 1]; start = None
    if BUG != 'nowait': outlast(gits(), 1)                               # better start when no git is running
    try:
        for n in names:
            while True:
                try: f = os.open(repo.dir + n + '.lock', os.O_CREAT | os.O_EXCL | os.O_WRONLY); break
                except (FileExistsError, PermissionError):
                    if time.perf_counter() > end[0]: raise Refused('git is busy')
                    time.sleep(.004)
            os.write(f, b'syncia\n'); os.close(f); held.append(n); start = start or time.perf_counter()
        if repo.tip() != base and BUG != 'blind': raise Refused('new commit here')
        now = entries(read(repo.dir + 'index'))
        if {p: e[1:] for p, e in now.items()} != {p: e[1:] for p, e in known.items()} and BUG != 'blind': raise Refused('staged here')
        for i, p in enumerate(body):
            end[0] = time.perf_counter() + 1
            patiently(os.rename, repo.root + p, f'{side}/{i}.old', end=end); done.append((i, p, False))
            if read(f'{side}/{i}.old') != before[p]: raise Refused('saved here just before')
            try: patiently(place, f'{side}/{i}.new', repo.root + p, end=end)
            except FileExistsError: raise Refused('saved here meanwhile')
            done[-1] = (i, p, True)
        data = bytearray(index[:-20]); old = read(repo.dir + 'index'); new = entries(index)
        for p, (at, oid, flags) in new.items():
            s = fresh.get(p)
            if s is None:
                if p in now and now[p][1] == oid: a = now[p][0]; data[at:at + 40] = old[a:a + 40]
                continue
            t = os.stat(repo.root + p)
            if (t.st_size, t.st_mtime_ns) != (s.st_size, s.st_mtime_ns): continue       # saved again already: git shall look itself
            c = t.st_birthtime_ns if WINDOWS else t.st_ctime_ns; two = lambda x: struct.pack('>II', x // 10**9 & 0xffffffff, x % 10**9)
            inode = (0, 0) if WINDOWS else (t.st_dev & 0xffffffff, t.st_ino & 0xffffffff)
            data[at:at + 24] = two(c) + two(t.st_mtime_ns) + struct.pack('>II', *inode); data[at + 28:at + 40] = struct.pack('>III', *((0, 0) if WINDOWS else (t.st_uid, t.st_gid)), t.st_size & 0xffffffff)
        data += hashlib.sha1(data).digest(); moved = []
        try:
            for n, b in (('refs/heads/main', commit.encode() + b'\n'), ('index', bytes(data))):
                with open(f'{side}/pointer', 'wb') as f: f.write(b)
                patiently(os.replace, f'{side}/pointer', repo.dir + n, end=[time.perf_counter() + 1]); moved.append(n)
        except Refused:
            if moved: open(f'{side}/pointer', 'wb').write(base.encode() + b'\n'); patiently(os.replace, f'{side}/pointer', repo.dir + 'refs/heads/main', end=[time.perf_counter() + 30])
            raise
        for n in ('refs/heads/main', 'HEAD'): patiently(os.remove, repo.dir + n + '.lock', end=[time.perf_counter() + 30]); held.remove(n)
        if BUG != 'nowait': t = time.perf_counter(); note['git outlasted'] += outlast(gits(), 2); note['waited'].append((time.perf_counter() - t) * 1000)
    except Refused:
        for i, p, placed in reversed(done):
            late = [time.perf_counter() + 30]                            # undoing must succeed
            if placed:
                b = read(repo.root + p)
                if b == body[p]: patiently(os.rename, repo.root + p, f'{side}/{i}.back', end=late)
                else: note['kept edits'] += 1; continue                  # an edit of the new file stays; the old one is in `side`
            try: patiently(place, f'{side}/{i}.old', repo.root + p, end=late)
            except FileExistsError: note['kept edits'] += 1
        raise
    finally:
        for n in reversed(held): patiently(os.remove, repo.dir + n + '.lock', end=[time.perf_counter() + 30])
        if start and len(done) == len(body): note['locked'].append((time.perf_counter() - start) * 1000)     # refused ones are short

def session(folder, count, seconds):
    repo = Repo(f'{folder}/repo{count}'); rng = random.Random(count); stop = threading.Event(); commits = []; saved = []; failures = []
    n = {'landed': 0, 'refused': {}, 'locked': [], 'waited': [], 'git outlasted': 0, 'kept edits': 0, 'commits': 0, 'commit refused': 0, 'save refused': 0, 'status runs': 0, 'status failed': 0, 'held open': 0}
    def guarded(f):
        def g():
            try:
                while not stop.is_set(): f()
            except Exception as e: failures.append(f'{f.__name__}: {type(e).__name__} {e}')
        return g
    r1, r2 = random.Random(1), random.Random(2); serial = [0]; hurry = threading.Event()
    def agent():
        p = r1.choice(AGENT); serial[0] += 1; text = f'{p} agent {serial[0]}\n'.encode() * 5
        try:
            with open(repo.root + p, 'wb') as f: f.write(text)
        except OSError: n['save refused'] += 1; return
        saved.append(text); time.sleep(r1.random() * .1)
        for _ in range(50):
            r = repo.git('add', p, check=False)
            if r.returncode == 0: r = repo.git('commit', '-qm', f'agent {serial[0]}', check=False)
            if r.returncode == 0: commits.append(repo.git('rev-parse', 'HEAD')); n['commits'] += 1; break
            if b'nothing' in r.stdout: break                             # a landing came between
            n['commit refused'] += 1; time.sleep(.05)
        hurry.wait(1 + 3 * r1.random()); hurry.clear()
    def poller():
        r = repo.git('status', '--porcelain', check=False, GIT_OPTIONAL_LOCKS='0'); n['status runs'] += 1; n['status failed'] += r.returncode != 0
    def reader():
        try:
            with open(repo.root + r2.choice(FILES), 'rb') as f: f.read(1); n['held open'] += 1; time.sleep(r2.random() * .03)
        except OSError: pass
        time.sleep(.01)
    threads = [threading.Thread(target=guarded(f)) for f in (agent, poller, reader)]
    for t in threads: t.start()
    end = time.time() + seconds; landings = []; k = 0
    while time.time() < end and not failures:
        k += 1; side = f'{folder}/repo{count}/.git/syncia/{k}'; os.makedirs(os.path.dirname(side), exist_ok=True)
        try:
            change = incoming(repo, rng, count, k, folder)
            if rng.random() < .7: hurry.set(); time.sleep(rng.random() * .3)     # often a commit starts at the worst moment
            land(repo, *change, side, n); landings.append(change[1]); n['landed'] += 1
        except Refused as e: w = str(e).split(':')[0]; n['refused'][w] = n['refused'].get(w, 0) + 1
        except Exception as e: failures.append(f'landing: {type(e).__name__} {e}')      # or the other threads never stop
        time.sleep(.2)
    stop.set(); [t.join() for t in threads]
    bad = list(failures); tip = repo.tip(); reach = set(repo.git('rev-list', 'HEAD').split())
    lost = [c for c in commits + landings if c not in reach]
    if lost: bad.append(f'{len(lost)} commits are not in the branch any more')
    # The agent commits one file at a time. More means that git's old index came back and undid a landing.
    wide = [c for c in commits if len(repo.git('diff-tree', '-r', '--no-commit-id', '--name-only', c).split()) > 1]
    if wide: bad.append(f'{len(wide)} commits undo a landing')
    if not landings: bad.append('nothing landed, so nothing was tested')
    if repo.git('fsck', '--full', check=False).returncode: bad.append('fsck: ' + repo.git('fsck', '--full', check=False).stderr.decode()[:300])
    everything = {read(os.path.join(d, f)) for d, _, fs in os.walk(repo.root + 'src') for f in fs} | {read(os.path.join(d, f)) for d, _, fs in os.walk(repo.dir + 'syncia') for f in fs}
    blobs = set(repo.git('cat-file', '--batch-check=%(objectname)', '--batch-all-objects').split())
    gone = [s for s in saved if s not in everything and hashlib.sha1(b'blob %d\0' % len(s) + s).hexdigest() not in blobs]
    # A save that the agent itself wrote over before adding it is its own business.
    if gone: bad.append(f'{len(gone)} saved edits are nowhere: {gone[0][:60]}')
    # Files against git's records. First without letting git read contents: what does it consider unknown?
    unsure = [p for p in repo.git('diff-files', '--name-only').split() if p]
    dirty = [l for l in repo.git('status', '--porcelain').splitlines()]; allowed = {s.split(b' ')[0].decode() for s in saved[-3:]}
    if [l for l in dirty if l[3:] not in allowed]: bad.append(f'files differ from git: {dirty[:4]}')
    if len(set(unsure) - {l.split()[-1] for l in dirty}): bad.append(f'git must read {len(unsure)} landed files again')
    locks = [f for d, _, fs in os.walk(repo.dir) for f in fs if f.endswith('.lock')]
    if locks: bad.append(f'locks left: {locks}')
    for k, name in (('locked', 'index locked ms'), ('waited', 'of it waiting for git ms')):
        ms = sorted(n.pop(k)); n[name] = {'median': round(statistics.median(ms), 1), 'p95': round(ms[int(len(ms) * .95)], 1), 'worst': round(ms[-1], 1)} if ms else None
    print(json.dumps({'files per landing': count, 'ok': not bad, **n, 'bad': bad}), flush=True); return not bad

if __name__ == '__main__':
    seconds = float(sys.argv[1]) if len(sys.argv) > 1 else 60; folder = tempfile.mkdtemp(prefix='syncia-landing-').replace('\\', '/')
    print(sys.version.split()[0], subprocess.run(['git', '--version'], capture_output=True, text=True).stdout.strip(), folder, flush=True)
    try: ok = [session(folder, c, seconds) for c in (20, 200, 1000)]
    finally:
        def again(f, p, e): os.chmod(p, stat.S_IWRITE); f(p)             # git's objects are read-only
        shutil.rmtree(folder, onexc=again)
    sys.exit(not all(ok))
