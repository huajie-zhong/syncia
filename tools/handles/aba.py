"""Does the second comparison notice files that changed and changed back?   aba.py [rounds]

Two files a, b. The writer only ever makes the states 00 10 11 10 00 ..., so "a=0, b=1" never exists.
The writer moves exactly between the reader's steps, the worst case:

  reader: look a | read a=0 | look b, read b=1        | compare a (again 0)   | compare b (again 1)
  writer:                     to 11 before b            back to 00              to 11 again

A reader that accepts has taken an impossible snapshot. Ways to compare:
  content   read both once more, compare the bytes
  mtime     size and modification time
  change    also Windows' change time / Linux ctime, and the file number
  probe     like change; and a file is only trusted if its times are older than a file Syncia itself wrote just before
Writers: plain (open, write, close), restore (sets the old modification time back), held (one handle, never closed), mapped.
"""
import os, shutil, sys, tempfile
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from files import *

class Writer:
    def __init__(self, folder, kind):
        self.p = [f'{folder}/a', f'{folder}/b']; self.kind = kind; self.now = [0, 0]
        for p in self.p:
            with open(p, 'wb') as f: f.write(b'0' * 64)
        self.old = [os.stat(p) for p in self.p]; self.f = [shared(p, True) for p in self.p] if kind == 'held' else [mapped(p, 64) for p in self.p] if kind == 'mapped' else None
    def put(self, i, x):
        if self.now[i] == x: return
        self.now[i] = x; b = b'%d' % x * 64
        if self.f and self.kind == 'mapped': self.f[i][:] = b
        elif self.f: self.f[i].seek(0); self.f[i].write(b)
        else:
            f = shared(self.p[i], True); f.write(b); f.close()
            if self.kind == 'restore': os.utime(self.p[i], ns=(self.old[i].st_atime_ns, self.old[i].st_mtime_ns))
    def up(self): self.put(0, 1); self.put(1, 1)
    def down(self): self.put(1, 0); self.put(0, 0)
    def close(self):
        for f in self.f or []: f.close()

def load(p):
    f = shared(p, False); b = f.read(); f.close(); return b
def attempt(folder, w, how):
    probe = f'{folder}/probe'
    if how == 'probe':
        with open(probe, 'wb') as f: f.write(b'x')
        now = sig(probe).mtime
    seen = []; pick = {'content': lambda p: load(p), 'mtime': lambda p: sig(p)[:2], 'change': sig, 'probe': sig}[how]
    w.down()
    for i, move in enumerate((lambda: None, w.up)):
        move(); s = pick(w.p[i])
        if how == 'probe' and max(s.mtime, s.ctime) >= now: s = None       # written in the same step of the clock, or later: not to be trusted
        seen.append((s, load(w.p[i])))
    got = [b[:1] for _, b in seen]; assert got == [b'0', b'1'], got
    w.down(); one = pick(w.p[0]) == seen[0][0]; w.up(); two = pick(w.p[1]) == seen[1][0]
    return one and two

def main(rounds):
    for kind in ('plain', 'restore', 'held', 'mapped'):
        folder = tempfile.mkdtemp(prefix='syncia-aba-'); w = Writer(folder, kind)
        try: print(f'{kind:8}', {how: f'{sum(attempt(folder, w, how) for _ in range(rounds))} of {rounds} accepted' for how in ('content', 'mtime', 'change', 'probe')}, flush=True)
        finally: w.close(); shutil.rmtree(folder, ignore_errors=True)
    folder = tempfile.mkdtemp(prefix='syncia-aba-'); p = folder + '/x'; steps = []; last = None                  # how fine is the clock of the file system?
    for i in range(20000):
        with open(p, 'wb') as f: f.write(b'x')
        t = sig(p).ctime
        if last is not None: steps.append(t - last)
        last = t
    shutil.rmtree(folder); moved = sorted(s for s in steps if s); print(f'clock of the file system: {len(steps) - len(moved)} of {len(steps)} writes got the same time as the one before; smallest step {moved[0] / 1e6:.4f} ms, median {moved[len(moved) // 2] / 1e6:.3f} ms')
main(int(sys.argv[1]) if len(sys.argv) > 1 else 500)
