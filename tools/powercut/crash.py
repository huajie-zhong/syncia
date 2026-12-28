"""Does one flush per batch survive a power cut?  Runs on Windows (NTFS) and Linux.

  crash.py run   <folder> <seed> <batches> <host:port> [variant]   write batches, report each finished one
  crash.py check <folder> <seed> <batches> <acked> [variant]       recover after a cut and compare

Follows design/spec/safety.md: content and plan of a batch go into one pack, which is
flushed once. Then files are swapped in by rename, unflushed, and the batch counts as
applied. A checkpoint later flushes the files and releases the pack.

Every batch follows from the seed, so the checker knows each correct state. After
recovery, the tree must equal the state after some batch not older than the last one
reported, the database must agree with it, and every replaced file must be in history.

Variants plant a bug that the check must find:
  noflush   report a batch without flushing its pack
  early     release packs without flushing the files
  novoid    recover undone landings as if they had finished
"""
import hashlib, json, os, random, shutil, socket, sqlite3, struct, sys, time, zlib

WINDOWS = os.name == 'nt'
FILES = [f't/d{i % 5}/f{i}' for i in range(40)]
GROUP = [f'g/f{i}' for i in range(12)] + ['g/HEAD', 'g/index']       # lands whole, like a git checkout
USER = [f'u/f{i}' for i in range(30)]                                # written by a program that never flushes

if WINDOWS:
    import ctypes, msvcrt
    def patient(call):                                               # a scanner may hold a new file for a moment
        def f(*a):
            for _ in range(200):
                try: return call(*a)
                except PermissionError: time.sleep(.01)
            return call(*a)
        return f
    rename, os.remove, os.replace = patient(os.rename), patient(os.remove), patient(os.replace)   # os.rename never replaces on Windows
    def flush_soft(f):                                               # to the device, without a device flush
        status = (ctypes.c_void_p * 2)()
        r = ctypes.WinDLL('ntdll').NtFlushBuffersFileEx(ctypes.c_void_p(msvcrt.get_osfhandle(f.fileno())), 2, None, 0, status)
        if r: raise OSError(f'NtFlushBuffersFileEx {r & 0xffffffff:#x}')
    def flush_dir(path): pass
else:
    import ctypes
    libc = ctypes.CDLL(None, use_errno=True)
    def rename(a, b):
        if libc.renameat2(-100, os.fsencode(a), -100, os.fsencode(b), 1):
            raise OSError(ctypes.get_errno(), 'rename', b)
    def flush_soft(f): os.fsync(f.fileno())
    def flush_dir(path):
        d = os.open(path, os.O_RDONLY); os.fsync(d); os.close(d)

def digest(b): return None if b is None else hashlib.sha256(b).hexdigest()[:20]
def read(p):
    try:
        with open(p, 'rb') as f: return f.read()
    except FileNotFoundError: return None
def write(p, b):
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, 'wb') as f: f.write(b)

class Script:
    """What each batch does, derived from the seed alone."""
    def __init__(self, seed, batches):
        rng = random.Random(seed); state = {}; self.batches = [None]; self.states = [dict(state)]; self.old = [None]
        for n in range(1, batches + 1):
            ops = {}
            for p in rng.sample(FILES, rng.randint(3, 12)):
                ops[p] = None if state.get(p) is not None and rng.random() < .2 else self.body(rng, p, n)
            land = n == 1 or rng.random() < .4
            if land:
                for p in rng.sample(GROUP[:-2], rng.randint(2, 8)) + GROUP[-2:]:
                    ops[p] = None if p[2] == 'f' and state.get(p) is not None and rng.random() < .15 else self.body(rng, p, n)
            undo = rng.randint(1, sum(p.startswith('g/') for p in ops) - 1) if land and n > 1 and rng.random() < .3 else None      # fails after this many files
            self.batches.append((ops, undo)); self.old.append({p: state.get(p) for p in ops})
            for p, b in ops.items():
                if undo is None or not p.startswith('g/'): state[p] = b
            self.states.append({p: b for p, b in state.items() if b is not None})
    @staticmethod
    def body(rng, p, n):
        return (f'{p} batch {n} {rng.random()} '.encode()) * rng.choice([1, 30, 200, 2000])

class Side:
    def __init__(self, folder, variant):
        self.root = folder.rstrip('/\\') + '/'; self.data = self.root + '.data/'; self.variant = variant
        for d in ('packs', 'work', 'history'): os.makedirs(self.data + d, exist_ok=True)
        self.db = sqlite3.connect(self.data + 'state.db', isolation_level=None)
        for q in ('pragma journal_mode=wal', 'pragma synchronous=normal', 'create table if not exists file(path text primary key, hash)',
                  'create table if not exists user(path text primary key, hash, size, mtime, version)',
                  'create table if not exists batch(n integer primary key, flushed)'): self.db.execute(q)
    def pack(self, n): return f'{self.data}packs/{n:06d}'
    def work(self, n): return f'{self.data}work/{n}/'
    def live(self, p): return self.root + p

    def apply(self, n, ops, undo, void):
        blob = b''; plan = []
        for p, b in ops.items():
            plan.append((p, None if b is None else (len(blob), len(b)), digest(read(self.live(p))))); blob += b or b''
        head = json.dumps({'ops': plan, 'void': void}).encode()
        with open(self.pack(n), 'wb') as f:
            f.write(blob + head + struct.pack('<QII', len(blob), len(head), zlib.crc32(blob + head)) + b'PLAN'); f.flush()
            if self.variant != 'noflush': os.fsync(f.fileno())                             # the one flush
        if self.variant != 'noflush': flush_dir(self.data + 'packs')
        prep = f'{self.data}work/{n}.prep/'; os.makedirs(prep)
        for i, (p, b) in enumerate(ops.items()):
            if b is not None: write(f'{prep}{i}', b)
        rename(prep[:-1], self.work(n)[:-1])
        done = []; failed = False
        for i, (p, b) in enumerate(ops.items()):
            if p.startswith('g/'):
                if undo is not None and len(done) >= undo: failed = True; break
                done.append((i, p, b))
            self.swap(n, i, p, b)
        if failed:
            for i, p, b in reversed(done): self.unswap(n, i, p, b)
        if any(p.startswith('g/') for p in ops): write(self.work(n) + ('undone' if failed else 'landed'), b'')
        self.db.execute('begin')
        for p, b in ops.items():
            if not (failed and p.startswith('g/')): self.row(p, b)
        self.db.execute('insert or replace into batch values(?,0)', (n,)); self.db.execute('commit')
        return failed

    def row(self, p, b):
        if b is None: self.db.execute('delete from file where path=?', (p,))
        else: self.db.execute('insert or replace into file values(?,?)', (p, digest(b)))
    def swap(self, n, i, p, b):
        slot = f'{self.work(n)}{i}'
        if os.path.exists(self.live(p)): rename(self.live(p), slot + '.old')
        if b is not None: os.makedirs(os.path.dirname(self.live(p)), exist_ok=True); rename(slot, self.live(p))
    def unswap(self, n, i, p, b):
        slot = f'{self.work(n)}{i}'
        if b is not None: rename(self.live(p), slot)
        if os.path.exists(slot + '.old'): rename(slot + '.old', self.live(p))

    def checkpoint(self, batches):
        """batches: {n: ops} still held by a pack"""
        if self.variant != 'early':
            for n, ops in batches.items():
                for i, p in enumerate(ops):
                    for f in (self.live(p), f'{self.work(n)}{i}.old'):
                        if os.path.exists(f):
                            with open(f, 'r+b') as h: flush_soft(h)
        self.db.execute('pragma synchronous=full'); self.db.execute('begin')
        for n in batches: self.db.execute('insert or replace into batch values(?,1)', (n,))
        self.db.execute('commit'); self.db.execute('pragma synchronous=normal')
        for n, ops in batches.items(): self.release(n, ops)
    def release(self, n, ops):
        for i, p in enumerate(ops):
            old, h = f'{self.work(n)}{i}.old', f'{self.data}history/{n}/{p}'
            if os.path.exists(old) and not os.path.exists(h): os.makedirs(os.path.dirname(h), exist_ok=True); rename(old, h)
        if os.path.exists(self.pack(n)): os.remove(self.pack(n))
        shutil.rmtree(self.work(n)[:-1], ignore_errors=True)

    def recover(self):
        packs = {}; note = {'packs': 0, 'invalid': 0, 'released': 0, 'repaired': 0, 'undone': 0}
        for name in sorted(os.listdir(self.data + 'packs')):
            b = read(self.data + 'packs/' + name); n = int(name)
            ok = len(b) >= 20 and b[-4:] == b'PLAN'
            if ok:
                blob, head, crc = struct.unpack('<QII', b[-20:-4])
                ok = len(b) == blob + head + 20 and zlib.crc32(b[:blob + head]) == crc
            if not ok: note['invalid'] += 1; os.remove(self.data + 'packs/' + name); continue
            plan = json.loads(b[blob:blob + head]); ops = {p: None if at is None else b[at[0]:at[0] + at[1]] for p, at, _ in plan['ops']}
            if self.db.execute('select flushed from batch where n=? and flushed=1', (n,)).fetchone():
                note['released'] += 1; self.release(n, ops); continue
            packs[n] = (ops, plan)
        for d in os.listdir(self.data + 'work'):
            if not d.isdigit() or int(d) not in packs: shutil.rmtree(self.data + 'work/' + d)
        void = {v for _, plan in packs.values() for v in plan['void']}
        if self.variant == 'novoid': void = set()
        else: void |= {n for n in packs if os.path.exists(self.work(n) + 'undone')}
        note['packs'] = len(packs); note['undone'] = len(void & set(packs)); rows = {}
        for n in packs: os.makedirs(self.work(n), exist_ok=True)
        paths = {p for ops, _ in packs.values() for p in ops}
        for p in sorted(paths):
            chain = [n for n in sorted(packs) if p in packs[n][0]]
            real = [n for n in chain if not (n in void and p.startswith('g/'))]
            for n in reversed(chain):   # finish undoing landings that were given up,
                if n in real: continue                                  # also below later batches: their history needs the old version
                i = list(packs[n][0]).index(p); old = f'{self.work(n)}{i}.old'; was = packs[n][1]['ops'][i][2]; now = read(self.live(p))
                if now is not None and any(packs[m][0][p] == now for m in real if m > n): continue
                if os.path.exists(old):
                    if now is not None: os.remove(self.live(p))
                    rename(old, self.live(p))
                elif was is None and now is not None: os.remove(self.live(p))
            for a, b in zip(real, real[1:]):                            # a version only an earlier pack still holds
                v = packs[a][0][p]; old = f'{self.work(b)}{list(packs[b][0]).index(p)}.old'
                if v is not None and read(old) != v and read(self.live(p)) != v: write(old, v)
            if not real: continue
            n = real[-1]; ops = packs[n][0]; i = list(ops).index(p); want = ops[p]; now = read(self.live(p)); rows[p] = want
            if now == want: continue
            note['repaired'] += 1; old = f'{self.work(n)}{i}.old'
            if now is not None: os.remove(self.live(p)) if os.path.exists(old) else rename(self.live(p), old)
            if want is not None: write(f'{self.work(n)}{i}.new', want); os.makedirs(os.path.dirname(self.live(p)), exist_ok=True); rename(f'{self.work(n)}{i}.new', self.live(p))
        self.db.execute('begin')
        for p, b in rows.items(): self.row(p, b)
        self.db.execute('commit')
        for n in packs:                                                 # an undone landing displaced nothing
            if n in void:
                for i, p in enumerate(packs[n][0]):
                    if p.startswith('g/') and os.path.exists(f'{self.work(n)}{i}.old'): os.remove(f'{self.work(n)}{i}.old')
        self.checkpoint({n: ops for n, (ops, _) in packs.items()})
        return note

def user_body(seed, p, v):
    rng = random.Random(f'{seed}{p}{v}')
    return (f'{p} version {v} {rng.random()} '.encode()) * rng.choice([1, 50, 400])

def user_versions(seed, p, v):
    """Contents of a user file by version. Every third version appends."""
    out = [None]
    for k in range(1, v + 1): out.append(out[-1] + user_body(seed, p, k) if k % 3 == 0 else user_body(seed, p, k))
    return out

def run(folder, seed, batches, address, variant):
    host, port = address.rsplit(':', 1); line = socket.create_connection((host, int(port))).makefile('rw')
    def say(what):                                                      # the host notes the position in the write log
        line.write(what + '\n'); line.flush(); line.readline()
    side = Side(folder, variant); script = Script(seed, batches); rng = random.Random(seed + 1); held = {}; undone = []; version = dict.fromkeys(USER, 0)
    for p in USER + FILES + GROUP: os.makedirs(os.path.dirname(side.live(p)), exist_ok=True)
    side.checkpoint({}); say('ready')
    for n in range(1, batches + 1):
        ops, undo = script.batches[n]
        if side.apply(n, ops, undo, [v for v in undone if v in held]): undone.append(n)
        held[n] = ops
        say(f'applied {n}')
        for p in rng.sample(USER, 3):                                   # somebody else's program: no flush, ever
            version[p] += 1; v = version[p]; f = side.live(p)
            if v % 3 == 0:
                with open(f, 'ab') as h: h.write(user_body(seed, p, v))
            elif v % 3 == 1 and v > 1: write(f + '~', user_body(seed, p, v)); os.replace(f + '~', f)
            else: write(f, user_body(seed, p, v))
            if rng.random() < .7:
                s = os.stat(f); side.db.execute('insert or replace into user values(?,?,?,?,?)', (p, digest(read(f)), s.st_size, s.st_mtime_ns, v))
        if rng.random() < .12:
            side.checkpoint(held); held = {}; say('checkpoint')
        time.sleep(rng.choice([0, 0, .02, .1]))
    say('end')

def check(folder, seed, batches, acked, variant):
    script = Script(seed, batches); side = Side(folder, variant); bad = []
    if side.db.execute('pragma integrity_check').fetchone()[0] != 'ok': bad.append('database damaged')
    # User files first: does the rule find files that came back wrong?  (state.md, rule 28)
    # Reported, not failed: Syncia did not write them and cannot repair them.
    user = {}; last = max([m for m, in side.db.execute('select mtime from user')] or [0])
    for p, h, size, mtime, v in side.db.execute('select * from user').fetchall():
        b = read(side.live(p)); versions = user_versions(seed, p, v + 60)
        if b is not None and b in versions[v:]: continue
        kind = ('missing' if b is None else 'empty' if not b else 'zeros' if not b.strip(b'\0') else 'older version' if b in versions
                else 'part of a version' if any(x and x.startswith(b.rstrip(b'\0')) for x in versions) else 'mixed')
        caught = last - mtime < 600e9 if b is None else kind in ('empty', 'zeros') or os.stat(side.live(p)).st_mtime_ns <= mtime
        key = kind + (', found' if caught else ', NOT FOUND'); user[key] = user.get(key, 0) + 1
    note = side.recover(); tree = {}
    for top in ('t', 'g'):
        for d, _, names in os.walk(side.root + top):
            for f in names: q = os.path.join(d, f); tree[os.path.relpath(q, side.root).replace(os.sep, '/')] = read(q)
    def replayed(m):                                                    # an undone landing whose mark was lost may land after all
        state = {**script.states[m], **script.batches[m][0]} if m else {}
        return {p: b for p, b in state.items() if b is not None}
    at = [m for m in range(acked, batches + 1) if tree in (script.states[m], replayed(m))]
    if not at:
        want = script.states[acked]; wrong = [p for p in set(want) | set(tree) if want.get(p) != tree.get(p)]
        bad.append(f'tree matches no batch from {acked} on; against batch {acked} wrong: {sorted(wrong)[:6]}')
    else:
        # Equal states are possible when a batch only undid itself; the oldest is the one owed.
        for n in range(1, at[0] + 1):
            ops, undo = script.batches[n]
            for p in ops:
                if undo is not None and p.startswith('g/'): continue
                was = script.old[n][p]
                if was is not None and read(f'{side.data}history/{n}/{p}') != was: bad.append(f'history of batch {n} lacks {p}')
        rows = dict(side.db.execute('select path, hash from file'))
        if rows != {p: digest(b) for p, b in tree.items()}: bad.append('database disagrees with the files')
    again = side.recover()
    if again['packs'] or again['repaired']: bad.append('second recovery still had work')
    side.db.close()
    print(json.dumps({'ok': not bad, 'acked': acked, 'at': at[:1], 'user': user, **note, 'bad': bad[:5]}))
    return bool(bad)

if __name__ == '__main__':
    kind, folder, seed, batches, arg = sys.argv[1:6]; variant = sys.argv[6] if len(sys.argv) > 6 else ''
    if kind == 'run': run(folder, int(seed), int(batches), arg, variant)
    else: sys.exit(check(folder, int(seed), int(batches), int(arg), variant))
