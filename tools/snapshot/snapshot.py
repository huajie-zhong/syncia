"""Can a set of files be read as it was at one moment, while a program keeps writing them?

  snapshot.py [seconds per case]        temporary folder only; Windows and Linux

A writer numbers its writes and puts each number into a random file. A snapshot is real if
some number T exists so that every file holds its last write up to T. Three ways to read:

  each   compare each file's size and time before and after reading it (the first design)
  all    afterwards compare all files once more, read changed ones again, until nothing changed
  racy   like all, but a file written less than one clock step before it was read is read again
"""
import multiprocessing, os, random, shutil, sys, tempfile, time
TICK = 40_000_000                                                       # ns; both systems stamp files with a clock of up to 16 ms steps
LIMIT = 10

def body(n): return b'%012d\n' % n * 40                                   # always the same size: only the time can show a change
def writer(folder, files, gap, seed, stop, out):
    rng = random.Random(seed); log = []; n = files
    while not stop.is_set():
        for _ in range(rng.choice([1, 1, 2, 5])):                        # an agent saves several files in a row
            i = rng.randrange(files); n += 1; p = f'{folder}/{i}'
            while True:
                try:
                    if rng.random() < .5:
                        with open(p, 'r+b', buffering=0) as f: f.write(body(n))
                    else:
                        with open(p + '~', 'wb') as f: f.write(body(n))
                        os.replace(p + '~', p)
                    break
                except PermissionError: time.sleep(.0005)                # Windows: the reader has it open
            log.append((n, i))
        if gap: time.sleep(rng.expovariate(1 / gap))
    out.put(log)

def sig(p):
    while True:
        try: s = os.stat(p); return s.st_size, s.st_mtime_ns, s.st_ino
        except (PermissionError, FileNotFoundError): time.sleep(.0005)
def load(p):
    while True:
        a = sig(p); at = time.time_ns()
        try:
            with open(p, 'rb') as f: b = f.read()
        except (PermissionError, FileNotFoundError): continue
        if sig(p) == a: return a, at, b
def snapshot(folder, files, how):
    end = time.monotonic() + LIMIT; got = {i: load(f'{folder}/{i}') for i in range(files)}; again = 0
    while how != 'each':
        bad = [i for i, (s, at, _) in got.items() if sig(f'{folder}/{i}') != s or how == 'racy' and at - s[1] < TICK]
        if not bad: break
        if time.monotonic() > end: return None, again
        if how == 'racy': time.sleep(TICK / 1e9)
        for i in bad: got[i] = load(f'{folder}/{i}'); again += 1
    return {i: b for i, (_, _, b) in got.items()}, again

def real(got, log):
    numbers = {}
    for i, b in got.items():
        if len(set(b.splitlines())) != 1 or len(b) != 520: return 'torn'
        numbers[i] = int(b[:12])
    top = max(numbers.values()); last = dict.fromkeys(got, 0)
    for n, i in log:
        if n > top: break
        last[i] = n
    return 'ok' if all(numbers[i] == (last[i] or numbers[i]) for i in got) else 'MIXED'

def main(seconds):
    for files in (50, 500):
        for gap in (0, .01, .1, 1):
            for how in ('each', 'all', 'racy'):
                folder = tempfile.mkdtemp(prefix='syncia-snapshot-'); rng = random.Random(1)
                for i in range(files):
                    with open(f'{folder}/{i}', 'wb') as f: f.write(body(i))
                stop, out = multiprocessing.Event(), multiprocessing.Queue(); w = multiprocessing.Process(target=writer, args=(folder, files, gap, 7, stop, out)); w.start(); time.sleep(.3)
                shots = []; took = []; end = time.monotonic() + seconds
                while time.monotonic() < end:
                    t = time.monotonic(); shots.append(snapshot(folder, files, how)); took.append(time.monotonic() - t); time.sleep(rng.random() * .05)
                stop.set(); log = out.get(); w.join(); shutil.rmtree(folder, ignore_errors=True)
                kinds = {}
                for got, _ in shots: k = 'gave up' if got is None else real(got, log); kinds[k] = kinds.get(k, 0) + 1
                took.sort(); print(f'{files:4} files, {len(log) / (seconds + .3):7.1f} writes/s  {how:5} {kinds}  median {took[len(took) // 2] * 1e3:.0f} ms, worst {took[-1] * 1e3:.0f} ms, read again {sum(a for _, a in shots)}', flush=True)

if __name__ == '__main__': main(float(sys.argv[1]) if len(sys.argv) > 1 else 10)
