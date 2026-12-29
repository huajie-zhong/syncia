"""Does one flush per batch survive a power cut?  Runs on Windows (NTFS) and Linux.

  crash.py run   <folder> <seed> <batches> <host:port> [variant]   write batches, report each finished one
  crash.py check <folder> <seed> <batches> <acked> [variant]       recover after a cut and compare
  crash.py recover <folder> <seed> <batches> <host:port> [variant] only recover, reporting when; for a second cut

Follows design/spec/safety.md: content and plan of a batch go into one pack, which is
flushed once. Then files are swapped in by rename, unflushed, and the batch counts as
applied. A checkpoint later flushes the files; a pack is released one checkpoint after that.

NTFS can forget a flushed new name or size if the power fails during the next write of its
own journal. So packs are written into one file of fixed size, filled beforehand (`Ring`),
and nothing is reused before the changes that made it unneeded are two checkpoints old.

Every batch follows from the seed, so the checker knows each correct state. After
recovery, the tree must equal the state after some batch not older than the last one
reported, the database must agree with it, and every replaced file must be in history.

Variants plant a bug that the check must find:
  noflush   report a batch without flushing its pack
  early     release packs without flushing the files
  newfile   write each pack as a new file, as first designed (only NTFS shows this)
  novoid    recover undone landings as if they had finished

`single` is the simpler rule of 29 December: flush the files of the last batch before the next one and
give its pack up at once, so recovery never has more than one unfinished batch. NTFS loses renames with
it (1 of the first 24 cuts). `double` is the same, but gives the pack up only after some unimportant
renames and a second flush, so the journal page that a cut can tear holds nothing that matters.
`big` is `double` with files over 1 MiB: they do not go into the pack but are flushed as new files, and the
pack only names them. Such a batch is reported after its checkpoint. A big file that a cut damaged before that
is needed again: the old version stays. `bignoflush` leaves out their flush and reports at once.
"""
import hashlib, json, os, random, shutil, socket, sqlite3, struct, sys, time, zlib

WINDOWS = os.name == 'nt'
FILES = [f't/d{i % 5}/f{i}' for i in range(40)]
GROUP = [f'g/f{i}' for i in range(12)] + ['g/HEAD', 'g/index']       # lands whole, like a git checkout
BIG = [f't/b/f{i}' for i in range(5)]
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

def digest(b): return None if b is None else b.hash if isinstance(b, Big) else hashlib.sha256(b).hexdigest()[:20]
class Big:
    """Content that the pack only names."""
    def __init__(self, hash): self.hash = hash
    def __eq__(self, b): return b is not None and digest(b) == self.hash
DAMAGED = 1392
LARGE, DOUBLE = ('big', 'bignoflush'), ('double', 'big', 'bignoflush')
UNREADABLE = b'\0unreadable'
def read(p):
    try:
        with open(p, 'rb') as f: return f.read()
    except FileNotFoundError: return None
    except PermissionError: raise
    except OSError: return UNREADABLE                                    # NTFS found the file damaged
def write(p, b):
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, 'wb') as f: f.write(b)

class Script:
    """What each batch does, derived from the seed alone."""
    def __init__(self, seed, batches, variant=''):
        rng = random.Random(seed); large = random.Random(seed + 7); state = {}; self.batches = [None]; self.states = [dict(state)]; self.old = [None]
        for n in range(1, batches + 1):
            ops = {}
            for p in rng.sample(FILES, rng.randint(3, 12)):
                ops[p] = None if state.get(p) is not None and rng.random() < .2 else self.body(rng, p, n)
            if variant in LARGE and large.random() < .5:
                for p in large.sample(BIG, large.randint(1, 2)):
                    ops[p] = None if state.get(p) is not None and large.random() < .15 else f'{p} batch {n} '.encode() + large.randbytes(large.randint(1 << 20, 3 << 20))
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

class Ring:
    """Packs one after another in a file whose name, size and blocks are already on the disk."""
    SIZE, HEAD = 12 << 20, struct.Struct('<8sQQQII')                     # magic, batch, oldest batch to replay, content, plan, checksum
    def __init__(self, path, variant):
        self.path, self.variant, self.used = path, variant, {}           # batch: (offset, end)
        if not os.path.exists(path):
            with open(path + '~', 'wb') as f: f.write(bytes(self.SIZE)); f.flush(); os.fsync(f.fileno())
            rename(path + '~', path)
        self.file = open(path, 'r+b', buffering=0); self.next = 0
    def room(self, size):
        """The offset for a pack of this size, or None if packs still needed are in the way."""
        for at in (self.next, 0):
            if at + size <= self.SIZE and all(end <= at or a >= at + size for a, end in self.used.values()): return at
    def add(self, n, oldest, blob, plan):
        at = self.room(self.HEAD.size + len(blob) + len(plan)); assert at is not None, 'no room'
        head = self.HEAD.pack(b'SYNCPACK', n, oldest, len(blob), len(plan), 0)
        data = self.HEAD.pack(b'SYNCPACK', n, oldest, len(blob), len(plan), zlib.crc32(head + blob + plan)) + blob + plan
        self.file.seek(at); self.file.write(data)
        if self.variant != 'noflush': os.fsync(self.file.fileno())       # the one flush
        self.used[n] = (at, at + len(data)); self.next = -(-(at + len(data)) // 4096) * 4096
    def scan(self):
        """{batch: (oldest, content, plan)} of every whole pack, and the number of broken ones."""
        self.file.seek(0); b = self.file.read(self.SIZE); found = {}; broken = 0; self.used = {}
        for at in range(0, self.SIZE, 4096):
            if b[at:at + 8] != b'SYNCPACK': continue
            magic, n, oldest, blob, plan, crc = self.HEAD.unpack_from(b, at); body = at + self.HEAD.size; end = body + blob + plan
            if end > self.SIZE or zlib.crc32(self.HEAD.pack(magic, n, oldest, blob, plan, 0) + b[body:end]) != crc: broken += 1; continue
            found[n] = (oldest, b[body:body + blob], b[body + blob:end]); self.used[n] = (at, end)
        if found: self.next = -(-self.used[max(found)][1] // 4096) * 4096
        return found, broken

class Files(Ring):
    """The planted bug `newfile`: each pack is a new file."""
    def __init__(self, path, variant): self.path, self.used = path, {}; os.makedirs(path, exist_ok=True)
    def room(self, size): return 0
    def add(self, n, oldest, blob, plan):
        with open(f'{self.path}/{n}', 'wb') as f:
            f.write(self.HEAD.pack(b'SYNCPACK', n, oldest, len(blob), len(plan), zlib.crc32(blob + plan)) + blob + plan); f.flush(); os.fsync(f.fileno())
        flush_dir(self.path); self.used[n] = (0, 0)
    def scan(self):
        found = {}; broken = 0
        for name in os.listdir(self.path):
            b = read(f'{self.path}/{name}'); k = self.HEAD.size
            if len(b) >= k:
                _, n, oldest, blob, plan, crc = self.HEAD.unpack_from(b)
                if len(b) == k + blob + plan and zlib.crc32(b[k:]) == crc: found[n] = (oldest, b[k:k + blob], b[k + blob:]); continue
            broken += 1
        self.used = dict.fromkeys(found, (0, 0)); return found, broken

class Side:
    def __init__(self, folder, variant):
        self.root = folder.rstrip('/\\') + '/'; self.data = self.root + '.data/'; self.variant = variant; self.drops = 0
        for d in ('work', 'history', 'big'): os.makedirs(self.data + d, exist_ok=True)
        self.db = sqlite3.connect(self.data + 'state.db', isolation_level=None)
        for q in ('pragma journal_mode=wal', 'pragma synchronous=normal', 'create table if not exists file(path text primary key, hash)',
                  'create table if not exists user(path text primary key, hash, size, mtime, version)',
                  'create table if not exists oldest(id integer primary key, n)'): self.db.execute(q)
        self.ring = Files(self.data + 'packs', variant) if variant == 'newfile' else Ring(self.data + 'packs', variant)
        self.gone = []; self.fresh = {}; self.flushed = {}; self.released = []           # batches by what the last checkpoints did for them
    def work(self, n): return f'{self.data}work/{n}/'
    def live(self, p): return self.root + p
    def held(self): return {**self.flushed, **self.fresh}
    def aside(self, n, f):                                               # never delete and reuse a name: a scanner may still hold it
        self.drops += 1
        while os.path.lexists(f'{self.work(n)}drop{self.drops}'): self.drops += 1          # left by a recovery that was cut itself
        rename(f, f'{self.work(n)}drop{self.drops}')
    def sound(self, folder, names):
        """NTFS can come back with a damaged folder: it looks empty and takes no new file. Starts a new one and saves what can be reached."""
        os.makedirs(folder, exist_ok=True)
        try: write(folder + 'probe', b''); os.remove(folder + 'probe'); return False
        except PermissionError: raise
        except OSError: pass
        k = 1
        while os.path.lexists(f'{self.data}damaged{k}'): k += 1
        rename(folder.rstrip('/'), f'{self.data}damaged{k}'); os.makedirs(folder)
        for f in names:
            try: rename(f'{self.data}damaged{k}/{f}', folder + f)
            except OSError: pass
        return True
    def drop(self, n, p): self.aside(n, self.live(p))
    def fill(self, n, f, b=None, source=None):                           # what is there may be damaged: replace it, do not write into it
        if source is None: source = f + '.fill'; write(source, b)
        if os.path.exists(f): self.aside(n, f)
        rename(source, f)

    def apply(self, n, ops, undo, undone):
        if self.variant in ('single', *DOUBLE) and self.held(): self.checkpoint()
        void = [v for v in undone if v in self.held()]
        blob = b''; plan = []
        for i, (p, b) in enumerate(ops.items()):
            if p in BIG and b is not None:
                with open(f'{self.data}big/{n}-{i}', 'wb') as f:
                    f.write(b)
                    if self.variant != 'bignoflush': f.flush(); flush_soft(f)
                plan.append((p, digest(b), digest(read(self.live(p))))); continue
            plan.append((p, None if b is None else (len(blob), len(b)), digest(read(self.live(p))))); blob += b or b''
        plan = json.dumps({'ops': plan, 'void': void}).encode()
        while self.ring.room(len(blob) + len(plan) + 64) is None: self.checkpoint()
        self.ring.add(n, min(self.held(), default=n), blob, plan); self.fresh[n] = ops
        prep = f'{self.data}work/{n}.prep/'; os.makedirs(prep)
        for i, (p, b) in enumerate(ops.items()):
            if b is not None: rename(f'{self.data}big/{n}-{i}', f'{prep}{i}') if p in BIG else write(f'{prep}{i}', b)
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
        self.db.execute('commit')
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

    def checkpoint(self):
        """Flushes the files of fresh packs, releases those of the checkpoint before, frees the space of those before that."""
        if self.variant != 'early':
            for n, ops in self.fresh.items():
                for i, p in enumerate(ops):
                    for f in (self.live(p), f'{self.work(n)}{i}.old'):
                        if os.path.exists(f):
                            with open(f, 'r+b') as h: flush_soft(h)
        if self.variant in DOUBLE and self.fresh:
            self.commit('insert or replace into oldest select 1, coalesce((select n from oldest), 0)')
            pad = f'{self.data}pad{time.time_ns()}.'; write(pad + '0', b'x')            # a fresh name: a cut damaged the old one once
            for k in range(200): rename(f'{pad}{k}', f'{pad}{k + 1}')
            with open(pad + '200', 'r+b') as h: h.write(b'x'); flush_soft(h)
            for f in os.listdir(self.data):
                if f.startswith('pad') and not (self.data + f).startswith(pad):
                    try: os.remove(self.data + f)
                    except OSError: pass
        go = self.held() if self.variant in ('early', 'single', *DOUBLE) else self.flushed
        oldest = min((n for n in self.held() if n not in go), default=max(self.held(), default=0) + 1)
        self.commit('insert or replace into oldest values(1, max(?, coalesce((select n from oldest), 0)))', oldest)
        for n in self.released:
            self.ring.used.pop(n, None)
            if self.variant == 'newfile' and os.path.exists(f'{self.ring.path}/{n}'): os.remove(f'{self.ring.path}/{n}')
        for n, ops in go.items(): self.release(n, ops)
        self.released = list(go); self.flushed = {} if self.variant in ('early', 'single', *DOUBLE) else self.fresh; self.fresh = {}
    def commit(self, q, *a):                                             # with a flush of the whole device
        self.db.execute('pragma synchronous=full'); self.db.execute('begin'); self.db.execute(q, a); self.db.execute('commit'); self.db.execute('pragma synchronous=normal')
    def settle(self):
        for _ in range(3): self.checkpoint()
    def release(self, n, ops):
        for i, p in enumerate(ops):
            old, h = f'{self.work(n)}{i}.old', f'{self.data}history/{n}/{p}'
            if os.path.exists(old) and not os.path.exists(h):
                try: os.makedirs(os.path.dirname(h), exist_ok=True); rename(old, h)
                except OSError as e:                                    # NTFS damaged this old version: name it, go on
                    if getattr(e, 'winerror', DAMAGED) not in (2, 3, DAMAGED): raise
                    self.gone.append(f'{n}/{p}')
        shutil.rmtree(self.work(n)[:-1], ignore_errors=True)

    def recover(self):
        packs = {}; note = {'packs': 0, 'invalid': 0, 'released': 0, 'repaired': 0, 'undone': 0, 'need': []}
        found, note['invalid'] = self.ring.scan(); row = self.db.execute('select n from oldest').fetchone()
        oldest = max([row[0] if row else 0] + [found[max(found)][0]] if found else [0])
        for n in sorted(found):
            _, b, plan = found[n]; plan = json.loads(plan); ops = {p: None if at is None else Big(at) if isinstance(at, str) else b[at[0]:at[0] + at[1]] for p, at, _ in plan['ops']}
            if n >= oldest: packs[n] = (ops, plan)
            elif os.path.exists(self.work(n)): note['released'] += 1; self.release(n, ops)
        self.released = [n for n in found if n < oldest]
        for d in os.listdir(self.data + 'work'):
            if not d.isdigit() or int(d) not in packs: shutil.rmtree(self.data + 'work/' + d, ignore_errors=True)
        for f in os.listdir(self.data + 'big'):
            if int(f.split('-')[0]) not in packs: os.remove(self.data + 'big/' + f)
        void = {v for _, plan in packs.values() for v in plan['void']}
        if self.variant == 'novoid': void = set()
        else: void |= {n for n in packs if os.path.exists(self.work(n) + 'undone')}
        note['packs'] = len(packs); note['undone'] = len(void & set(packs)); rows = {}
        note['folders'] = sum(self.sound(self.work(n), (f'{i}{x}' for i in range(len(packs[n][0])) for x in ('', '.old'))) for n in packs)
        paths = {p for ops, _ in packs.values() for p in ops}
        stuck = {}
        for p in sorted(paths):
            try: self.mend(p, packs, void, rows, note)
            except OSError as e:                                        # NTFS damaged this entry: name it, go on with the others
                if not WINDOWS or e.winerror not in (2, 3, 1392): raise
                stuck[p] = e.winerror; rows.pop(p, None)
        note['stuck'] = sorted(stuck)
        if stuck:                                                       # the folder stops until the disk was checked; every pack is kept, so this can run again
            self.db.execute('begin')
            for p, b in rows.items(): self.row(p, b)
            self.db.execute('commit'); return note
        self.db.execute('begin')
        for p, b in rows.items(): self.row(p, b)
        self.db.execute('commit')
        for n in packs:                                                 # an undone landing displaced nothing
            if n in void:
                for i, p in enumerate(packs[n][0]):
                    if p.startswith('g/') and os.path.exists(f'{self.work(n)}{i}.old'): os.remove(f'{self.work(n)}{i}.old')
        self.fresh = {n: ops for n, (ops, _) in packs.items()}; self.checkpoint()
        return note

    def mend(self, p, packs, void, rows, note):
        """Brings one path to its newest batch, and its older versions into their slots."""
        chain = [n for n in sorted(packs) if p in packs[n][0]]
        real = [n for n in chain if not (n in void and p.startswith('g/'))]
        def keep_first():                                           # a file as it was before all these packs goes to the first one's slot
            if not real: return
            i = list(packs[real[0]][0]).index(p); slot = f'{self.work(real[0])}{i}.old'; was = packs[real[0]][1]['ops'][i][2]
            if was is not None and digest(read(slot)) != was and digest(read(self.live(p))) == was: self.fill(real[0], slot, source=self.live(p))
        keep_first()
        for n in reversed(chain):   # finish undoing landings that were given up,
            if n in real: continue                                  # also below later batches: their history needs the old version
            i = list(packs[n][0]).index(p); old = f'{self.work(n)}{i}.old'; was = packs[n][1]['ops'][i][2]; now = read(self.live(p))
            if now is not None and any(packs[m][0][p] == now for m in real if m > n): continue
            if os.path.exists(old):
                if now is not None: self.drop(n, p)
                rename(old, self.live(p))
            elif was is None and now is not None: self.drop(n, p)
        keep_first()
        for a, b in zip(real, real[1:]):                            # a version only an earlier pack still holds
            v = packs[a][0][p]; old = f'{self.work(b)}{list(packs[b][0]).index(p)}.old'
            if v is not None and read(old) != v: self.fill(b, old, v)
        if not real: return
        n = real[-1]; ops = packs[n][0]; i = list(ops).index(p); want = ops[p]; now = read(self.live(p)); rows[p] = want
        if now == want: return
        note['repaired'] += 1; old = f'{self.work(n)}{i}.old'
        if isinstance(want, Big):                                       # only the disk may still have it
            places = [f'{self.work(n)}{i}', f'{self.data}big/{n}-{i}'] + ([f'{self.work(n)}{f}' for f in os.listdir(self.work(n)) if f.startswith('drop')] if os.path.exists(self.work(n)) else [])
            here = next((f for f in places if want == read(f)), None)
            if here is None:
                note['need'].append(p); was = packs[n][1]['ops'][i][2]; back = read(old)
                if digest(now) != was and digest(back) == was:
                    if now is not None: self.drop(n, p)
                    if back is not None: rename(old, self.live(p))
                rows[p] = read(self.live(p)); return
            if now is not None: self.drop(n, p) if os.path.exists(old) else rename(self.live(p), old)
            os.makedirs(os.path.dirname(self.live(p)), exist_ok=True); rename(here, self.live(p)); return
        if now is not None: self.drop(n, p) if os.path.exists(old) else rename(self.live(p), old)
        if want is not None: write(f'{self.work(n)}{i}.new', want); os.makedirs(os.path.dirname(self.live(p)), exist_ok=True); rename(f'{self.work(n)}{i}.new', self.live(p))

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
    side = Side(folder, variant); script = Script(seed, batches, variant); rng = random.Random(seed + 1); undone = []; version = dict.fromkeys(USER, 0)
    for p in USER + FILES + GROUP + BIG: os.makedirs(os.path.dirname(side.live(p)), exist_ok=True)
    side.checkpoint(); say('ready')
    for n in range(1, batches + 1):
        ops, undo = script.batches[n]
        if side.apply(n, ops, undo, undone): undone.append(n)
        if variant == 'big' and any(p in BIG for p in ops): side.checkpoint()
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
            side.checkpoint(); say('checkpoint')
        time.sleep(rng.choice([0, 0, .02, .1]))
    say('end')

def recover(folder, seed, batches, address, variant):
    host, port = address.rsplit(':', 1); line = socket.create_connection((host, int(port))).makefile('rw')
    def say(what): line.write(what + '\n'); line.flush(); line.readline()
    say('ready'); side = Side(folder, variant); note = side.recover(); say('recovered')
    if not note['stuck']: side.settle()
    side.db.close(); say('end'); print(json.dumps(note))

def check(folder, seed, batches, acked, variant):
    script = Script(seed, batches, variant); side = Side(folder, variant); bad = []
    if side.db.execute('pragma integrity_check').fetchone()[0] != 'ok': bad.append('database damaged')
    # User files first: does the rule find files that came back wrong?  (state.md, rule 28)
    # Reported, not failed: Syncia did not write them and cannot repair them.
    user = {}; last = max([m for m, in side.db.execute('select mtime from user')] or [0])
    for p, h, size, mtime, v in side.db.execute('select * from user').fetchall():
        b = read(side.live(p)); versions = user_versions(seed, p, v + 60)
        if b is not None and b in versions[v:]: continue
        kind = ('missing' if b is None else 'unreadable' if b == UNREADABLE else 'empty' if not b else 'zeros' if not b.strip(b'\0') else 'older version' if b in versions
                else 'part of a version' if any(x and x.startswith(b.rstrip(b'\0')) for x in versions) else 'mixed')
        caught = last - mtime < 600e9 if b is None else kind in ('empty', 'zeros', 'unreadable') or os.stat(side.live(p)).st_mtime_ns <= mtime
        key = kind + (', found' if caught else ', NOT FOUND'); user[key] = user.get(key, 0) + 1
    note = side.recover()
    if note['stuck']:                                                   # allowed only if the disk really is damaged; after  chkdsk /f  the same check must pass
        side.db.close(); print(json.dumps({'ok': True, 'acked': acked, 'stopped': 1, 'user': user, **note, 'bad': []})); return False
    side.settle(); tree = {}
    for top in ('t', 'g'):
        for d, _, names in os.walk(side.root + top):
            for f in names: q = os.path.join(d, f); tree[os.path.relpath(q, side.root).replace(os.sep, '/')] = read(q)
    def replayed(m):                                                    # an undone landing whose mark was lost may land after all
        state = {**script.states[m], **script.batches[m][0]} if m else {}
        return {p: b for p, b in state.items() if b is not None}
    def waiting(m):                                                     # what is needed again still has its old version; never allowed for a reported batch
        old = {p: script.old[m][p] for p in note['need'] if m > acked and p in script.old[m]}
        return [{p: b for p, b in {**s, **old}.items() if b is not None} for s in (script.states[m], replayed(m))]
    at = [m for m in range(acked, batches + 1) if tree in waiting(m)]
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
                if n == at[0] > acked and p in note['need']: continue
                if f'{n}/{p}' in side.gone: continue                    # named, so not lost without a word
                if was is None or read(f'{side.data}history/{n}/{p}') == was: continue
                why = ''
                try: write(f'{side.data}history/{n}/{os.path.dirname(p)}/probe', b'')
                except OSError: why = ', its folder is damaged by NTFS'
                bad.append(f'history of batch {n} lacks {p}{why}')
        rows = dict(side.db.execute('select path, hash from file'))
        if rows != {p: digest(b) for p, b in tree.items()}: bad.append('database disagrees with the files')
    again = side.recover()
    if again['packs'] or again['repaired']: bad.append('second recovery still had work')
    side.db.close()
    print(json.dumps({'ok': not bad, 'acked': acked, 'at': at[:1], 'user': user, **note, 'gone': side.gone, 'bad': bad[:5]}))
    return bool(bad)

if __name__ == '__main__':
    kind, folder, seed, batches, arg = sys.argv[1:6]; variant = sys.argv[6] if len(sys.argv) > 6 else ''
    if kind == 'run': run(folder, int(seed), int(batches), arg, variant)
    elif kind == 'recover': recover(folder, int(seed), int(batches), arg, variant)
    else: sys.exit(check(folder, int(seed), int(batches), int(arg), variant))
