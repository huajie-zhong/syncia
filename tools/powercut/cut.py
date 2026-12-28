"""Host side of the power-cut test: builds the disk as it was at a moment of a cut.

QEMU's blklogwrites driver records every write and flush of the test disk in order.
listen  notes how long the log was when each batch was reported.
images  replays the log up to random moments. A real disk may lose or reorder what was
        not flushed, so in half of the images a random part of the writes since the last
        flush is left out.

  cut.py listen <port> <log> <acks.json>
  cut.py images <log> <acks.json> <size MB> <folder> <count> <seed> [<first image> <acked>]    the log starts from that image
  cut.py pieces <log> <acks.json> <size MB> <folder> <count> <seed> <image>

pieces  takes one of those cuts and loses each write since the last flush on its own,
        whole and half, to find the write that matters. It also names what each write holds.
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

def region(disk):
    """Names the parts of an NTFS disk by offset, from its boot sector and the first MFT records."""
    disk.seek(454); start = struct.unpack('<I', disk.read(4))[0] * 512; disk.seek(start); boot = disk.read(512)
    cluster = struct.unpack('<H', boot[11:13])[0] * boot[13]; mft = start + struct.unpack('<Q', boot[48:56])[0] * cluster; parts = []
    for number, name in ((0, '$MFT'), (1, '$MFTMirr'), (2, '$LogFile'), (6, '$Bitmap'), (8, '$BadClus')):
        disk.seek(mft + number * 1024); rec = bytearray(disk.read(1024))
        if rec[:4] != b'FILE': continue
        at, n = struct.unpack('<HH', rec[4:8])
        for i in range(1, n): rec[i * 512 - 2:i * 512] = rec[at + 2 * i:at + 2 * i + 2]
        a = struct.unpack('<H', rec[20:22])[0]
        while struct.unpack('<I', rec[a:a + 4])[0] != 0xffffffff:
            kind, length = struct.unpack('<II', rec[a:a + 8])
            if kind == 0x80 and rec[a + 8] and not rec[a + 9]:           # the unnamed data, held in clusters
                q = a + struct.unpack('<H', rec[a + 32:a + 34])[0]; lcn = 0; done = 0
                while rec[q]:
                    x, y = rec[q] & 15, rec[q] >> 4; count = int.from_bytes(rec[q + 1:q + 1 + x], 'little')
                    if y: lcn += int.from_bytes(rec[q + 1 + x:q + 1 + x + y], 'little', signed=True); parts.append((start + lcn * cluster, start + (lcn + count) * cluster, name, done))
                    done += count * cluster; q += 1 + x + y
            a += length
    return parts

def pieces(log, acks, size, folder, count, seed, k):
    rng = random.Random(seed); acks = json.load(open(acks)); es = list(entries(log))
    start = next(a for what, a in acks if what == 'ready'); stop = acks[-1][1]
    inside = [i for i, e in enumerate(es) if start < e[0] <= stop]
    c = sorted(rng.sample(inside, min(count, len(inside))))[k]; at = max(i for i in range(c + 1) if es[i][3] & FLUSH) + 1; loose = range(at, c + 1)
    os.makedirs(folder, exist_ok=True); src = open(log, 'rb'); base = folder + '/base'; rng = random.Random(k); plan = []
    def put(d, e, half=False):
        if e[3] & FLUSH: return
        for o in range(0, e[2], 4096):
            n = min(4096, e[2] - o); src.seek(e[4] + o)
            if half and rng.random() < .5: continue
            d.seek(e[1] + o); d.write(bytes(n) if e[3] & DISCARD else src.read(n))
    with open(base, 'wb') as b: b.truncate(size << 20)
    with open(base, 'r+b', buffering=0) as d:
        for i in range(at): put(d, es[i])
    with open(base, 'rb') as d: parts = region(d)
    for i in range(max(0, at - 12), c + 1):
        e = es[i]; src.seek(e[4]); data = b'' if e[3] & (FLUSH | DISCARD) else src.read(e[2]); kinds = {}
        for o in range(0, len(data), 4096):
            m = data[o:o + 4]; m = m.decode() if m in (b'FILE', b'INDX', b'RCRD', b'RSTR', b'CHKD') else 'zeros' if not data[o:o + 4096].strip(b'\0') else 'data'; kinds[m] = kinds.get(m, 0) + 1
        where = [f'{name}+{done + e[1] - a}' for a, b, name, done in parts if a <= e[1] < b]
        lsn = [struct.unpack('<Q', data[o + 8:o + 16])[0] for o in range(0, len(data), 4096) if data[o:o + 4] == b'RCRD']
        print(i, 'loose' if i >= at else 'sure ', 'FLUSH' if e[3] & FLUSH else f'{e[1]} +{e[2]} flags {e[3]} {where} {kinds}', f'LSN {lsn[0]}..{lsn[-1]}' if lsn else '',
              [what for what, a in acks if (es[i - 1][0] if i else 0) < a <= e[0]])
    done = [what for what, a in acks if a <= es[c][0] and what.startswith('applied')]
    for what, lost in [('all lost', loose), ('nothing lost', ())] + [x for i in loose for x in ((f'{i} lost', (i,)), (f'{i} half lost', (i, 'half')))]:
        j = len(plan); name = f'{folder}/{j:03d}.img'; subprocess.run(['cp', '--sparse=always', base, name], check=True)
        with open(name, 'r+b', buffering=0) as d:
            for i in loose:
                if i not in lost: put(d, es[i])
                elif 'half' in lost: put(d, es[i], True)
            d.seek(440); d.write(struct.pack('<I', 0x53590000 + j))
        plan.append({'image': name, 'acked': int(done[-1].split()[1]) if done else 0, 'loose': len(loose), 'partial': what})
    os.remove(base); json.dump(plan, open(folder + '/plan.json', 'w'), indent=0)

def images(log, acks, size, folder, count, seed, first=None, acked=0):
    rng = random.Random(seed); acks = json.load(open(acks)); es = list(entries(log))
    start = 0 if first else next(a for what, a in acks if what == 'ready'); stop = acks[-1][1]      # with a first image: also while the system mounts it
    inside = [i for i, e in enumerate(es) if start < e[0] <= stop]
    cuts = sorted(rng.sample(inside, min(count, len(inside))))
    os.makedirs(folder, exist_ok=True); base = folder + '/base'; todo = []; plan = []
    if first: shutil.copy(first, base)
    else:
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
        plan.append({'image': name, 'acked': int(done[-1].split()[1]) if done else acked, 'loose': c + 1 - at, 'partial': bool(k % 2)})
    os.remove(base); json.dump(plan, open(folder + '/plan.json', 'w'), indent=0)
    print(f'{len(es)} log entries, {sum(e[3] & FLUSH for e in es)} flushes, {len(plan)} images')

if __name__ == '__main__':
    a = sys.argv
    if a[1] == 'listen': listen(int(a[2]), a[3], a[4])
    elif a[1] == 'pieces': pieces(a[2], a[3], int(a[4]), a[5], int(a[6]), int(a[7]), int(a[8]))
    else: images(a[2], a[3], int(a[4]), a[5], int(a[6]), int(a[7]), *([a[8], int(a[9])] if len(a) > 8 else []))
