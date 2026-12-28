"""Host side of the power-cut test: builds the disk as it was at a moment of a cut.

QEMU's blklogwrites driver records every write and flush of the test disk in order.
listen  notes how long the log was when each batch was reported.
images  replays the log up to random moments. A real disk may lose or reorder what was
        not flushed, so in half of the images a random part of the writes since the last
        flush is left out.

  cut.py listen <port> <log> <acks.json>
  cut.py images <log> <acks.json> <size MB> <folder> <count> <seed>
"""
import json, os, random, shutil, socket, struct, subprocess, sys

MAGIC, FLUSH, DISCARD = 0x6a736677736872, 1, 4

def listen(port, log, out):
    s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(('127.0.0.1', port)); s.listen(1)
    print('listening', flush=True)
    f = s.accept()[0].makefile('rw'); acks = []
    for line in f:
        acks.append((line.strip(), os.stat(log).st_size)); f.write('ok\n'); f.flush()
        if acks[-1][0] == 'end': break
    json.dump(acks, open(out, 'w')); print(len(acks), 'reports')

def entries(log):
    with open(log, 'rb') as f:
        magic, version, _, sector = struct.unpack('<QQQI', f.read(28))
        assert magic == MAGIC and version == 1, 'not a write log'
        at, end = sector, os.fstat(f.fileno()).st_size
        while at + sector <= end:
            f.seek(at); where, count, flags, _ = struct.unpack('<QQQQ', f.read(32))
            if not count and not flags: break
            data = at + sector; at = data + (0 if flags & (DISCARD | FLUSH) else count * sector)
            yield at, where * sector, count * sector, flags, data

def images(log, acks, size, folder, count, seed):
    rng = random.Random(seed); acks = json.load(open(acks)); es = list(entries(log))
    start = next(a for what, a in acks if what == 'ready'); stop = acks[-1][1]
    inside = [i for i, e in enumerate(es) if start < e[0] <= stop]
    cuts = sorted(rng.sample(inside, min(count, len(inside))))
    os.makedirs(folder, exist_ok=True); base = folder + '/base'; todo = []; plan = []
    with open(base, 'wb') as b: b.truncate(size << 20)
    src = open(log, 'rb'); disk = open(base, 'r+b', buffering=0); at = 0
    def put(d, e, part=None):
        if e[3] & FLUSH: return
        for o in range(0, e[2], 4096):
            if part and part.random() < .5: continue
            n = min(4096, e[2] - o); src.seek(e[4] + o)
            d.seek(e[1] + o); d.write(bytes(n) if e[3] & DISCARD else src.read(n))
    for k, c in enumerate(cuts):
        # Everything up to the last flush is certain; the rest may be partly missing.
        sure = max((i for i in range(at, c + 1) if es[i][3] & FLUSH), default=at - 1)
        while at <= sure: put(disk, es[at]); at += 1
        name = f'{folder}/{k:03d}.img'; subprocess.run(['cp', '--sparse=always', base, name], check=True)
        with open(name, 'r+b', buffering=0) as d:
            for i in range(at, c + 1): put(d, es[i], rng if k % 2 else None)
            d.seek(510)
            if d.read(2) == b'\x55\xaa': d.seek(440); d.write(struct.pack('<I', 0x53590000 + k))   # own signature, or Windows keeps equal disks offline
        done = [what for what, a in acks if a <= es[c][0] and what.startswith('applied')]
        plan.append({'image': name, 'acked': int(done[-1].split()[1]) if done else 0, 'loose': c + 1 - at, 'partial': bool(k % 2)})
    os.remove(base); json.dump(plan, open(folder + '/plan.json', 'w'), indent=0)
    print(f'{len(es)} log entries, {sum(e[3] & FLUSH for e in es)} flushes, {len(plan)} images')

if __name__ == '__main__':
    a = sys.argv
    if a[1] == 'listen': listen(int(a[2]), a[3], a[4])
    else: images(a[2], a[3], int(a[4]), a[5], int(a[6]), int(a[7]))
