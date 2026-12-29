"""Fast check of crash.py's recovery without a VM:  rollback.py <first seed> <last seed> [variant]

After a power cut NTFS may have forgotten every rename since its last own flush, while the
packs are whole. This puts the files of an earlier batch next to the packs of a later one,
makes some files written since the last checkpoint unreadable and some work folders
unwritable, and lets crash.py recover.
"""
import contextlib, io, json, os, random, shutil, sys, tempfile
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import crash

NEED = [0]
def one(seed, root, variant='', batches=25):
    script = crash.Script(seed, batches, variant); rng = random.Random(seed); live = root + '/live'; side = crash.Side(live, variant); snaps = {}; early = {}; undone = []; bad = []; last = 0
    for p in crash.USER + crash.FILES + crash.GROUP + crash.BIG: os.makedirs(os.path.dirname(side.live(p)), exist_ok=True)
    side.checkpoint(); end = rng.randint(6, batches); stops = {rng.randint(1, end) for _ in range(3)}
    for n in range(1, end + 1):
        ops, undo = script.batches[n]
        if variant in ('single', *crash.DOUBLE) and side.held(): snaps = {}; last = n - 1
        if side.apply(n, ops, undo, undone): undone.append(n)
        if any(p in crash.BIG for p in ops):                              # reported only after its checkpoint
            shutil.copytree(live, f'{root}/{n}'); early[n] = (f'{root}/{n}', n - 1, n - 1)
            if variant == 'big' or n in stops: side.checkpoint(); snaps = {}; last = n; continue
        if n in stops: side.checkpoint(); snaps = {}; last = n           # what a checkpoint flushed cannot be forgotten
        snaps[n] = f'{root}/{n}'; shutil.copytree(live, snaps[n], ignore=shutil.ignore_patterns('packs'))
    side.db.close(); side.ring.file.close(); plain, plain_write = crash.read, crash.write
    for n, (folder, acked, last) in [*early.items(), *((n, (f, end, last)) for n, f in snaps.items())]:
        if acked == end: shutil.copy(live + '/.data/packs', folder + '/.data/packs')
        damaged = set()
        for top in ('.data/work', '.data/big', 't', 'g'):
            for d, _, names in os.walk(f'{folder}/{top}'):
                for f in names:
                    b = plain(os.path.join(d, f)).split(b' ')            # '<path> batch <n> ...'
                    if len(b) > 3 and int(b[2]) > last and rng.random() < .15: s = os.stat(os.path.join(d, f)); damaged.add((s.st_dev, s.st_ino))
        work = f'{folder}/.data/work'; broken = {os.stat(f'{work}/{d}').st_ino for d in os.listdir(work) if rng.random() < .15}
        def write(p, b):
            os.makedirs(os.path.dirname(p), exist_ok=True)
            if os.stat(os.path.dirname(p)).st_ino in broken: raise OSError(22, 'damaged folder', p)
            plain_write(p, b)
        def read(p):
            try: s = os.stat(p)
            except FileNotFoundError: return None
            return crash.UNREADABLE if (s.st_dev, s.st_ino) in damaged else plain(p)
        crash.read, crash.write = read, write; out = io.StringIO()
        try:
            with contextlib.redirect_stdout(out): crash.check(folder, seed, batches, acked, variant)
        finally: crash.read, crash.write = plain, plain_write
        r = json.loads(out.getvalue())
        NEED[0] += bool(r.get('need'))
        if not r['ok']: bad.append((seed, n, end, r['bad'][:2]))
    return len(snaps) + len(early), bad

if __name__ == '__main__':
    total = 0; bad = []
    for seed in range(int(sys.argv[1]), int(sys.argv[2]) + 1):
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as root: n, b = one(seed, root, *sys.argv[3:])
        total += n; bad += b
    print(total, 'rollbacks,', len(bad), 'bad;', NEED[0], 'needed a big file again')
    for b in bad[:8]: print('  BAD', b)
    sys.exit(bool(bad))
