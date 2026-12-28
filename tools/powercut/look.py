"""Shows what recovery found on one cut disk.  Runs in the test VM through  vm.py look <name> <count> <image>.

  look.py <folder> <seed> <batches> <acked> [variant]

Names each file's content by the batch that wrote it, before and after recovery, and lists
the differences from the closest correct state. It uses crash.py's recovery unchanged.
"""
import json, os, sys, traceback, zlib, struct
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))         # the embeddable Python does not search the script's folder
import crash

def look(folder, seed, batches, acked, variant):
    script = crash.Script(seed, batches); side = crash.Side(folder, variant); born = {}
    for n in range(1, batches + 1):
        for p, b in script.batches[n][0].items():
            if b is not None: born[p, b] = n
    def name(p, b):
        if b is None: return '-'
        if (p, b) in born: return str(born[p, b])
        zero = sum(not b[i:i + 4096].strip(b'\0') for i in range(0, len(b), 4096))
        like = [n for (q, x), n in born.items() if q == p and b.rstrip(b'\0') and x.startswith(b.rstrip(b'\0'))]
        return f'?{len(b)}B, {zero} zero blocks, starts like {like}'
    def tree(): return {p: crash.read(side.live(p)) for p in crash.FILES + crash.GROUP}
    flushed = dict(side.db.execute('select n, flushed from batch')); packs = {}
    for f in sorted(os.listdir(side.data + 'packs')):
        b = crash.read(side.data + 'packs/' + f); ok = len(b) >= 20 and b[-4:] == b'PLAN'
        if ok: blob, head, crc = struct.unpack('<QII', b[-20:-4]); ok = len(b) == blob + head + 20 and zlib.crc32(b[:-20]) == crc
        packs[int(f)] = json.loads(b[blob:blob + head])['void'] if ok else 'INVALID'
    work = {d: sorted(os.listdir(side.data + 'work/' + d)) for d in sorted(os.listdir(side.data + 'work'))}
    history = sorted(int(d) for d in os.listdir(side.data + 'history'))
    before = tree(); rows = dict(side.db.execute('select path, hash from file'))
    print('acked', acked); print('packs (void)', packs); print('batch rows', flushed); print('history of', history); print('undone by script', [n for n in range(1, batches + 1) if script.batches[n][1] is not None])
    for d, names in work.items(): print('work', d, names)
    try: print('recovery', side.recover())
    except Exception: traceback.print_exc(file=sys.stdout)
    after = tree()
    def wrong(m): return [p for p in after if after[p] != script.states[m].get(p)]
    m = min(range(acked, batches + 1), key=lambda m: (len(wrong(m)), m))
    print('closest state', m, 'differences per state', {k: len(wrong(k)) for k in range(acked, min(batches, acked + 6) + 1)})
    for p in wrong(m):
        ops = [n for n in range(1, batches + 1) if p in script.batches[n][0]]
        want = script.states[m].get(p); row = rows.get(p)
        print(f'  {p}: wanted {name(p, want)}; before {name(p, before[p])}; after {name(p, after[p])}; changed in {ops}; row matches',
              [n for n in ops if crash.digest(script.batches[n][0][p]) == row], '; as bytes', None if want is None else len(want))
    side.db.close()

if __name__ == '__main__': look(sys.argv[1], *map(int, sys.argv[2:5]), sys.argv[5] if len(sys.argv) > 5 else '')
