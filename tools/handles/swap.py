"""A local edit exactly between Syncia's last comparison and the replacement.   swap.py

Syncia takes the live file out by rename, looks at what came out, and puts the new one in. The edit can come
from a program that saves normally, or through a handle or mapping opened long before. What does each check see?
"""
import os, shutil, sys, tempfile
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from files import *

def tell(*a): print('  ', *a)
def visible(folder):
    print('What others see of a write through a handle that stays open')
    for kind in ('handle', 'mapped'):
        p = folder + '/' + kind
        with open(p, 'wb') as f: f.write(b'0' * 64)
        s, l = sig(p), listed(folder)[kind]; import time; time.sleep(.05)
        f = shared(p, True) if kind == 'handle' else mapped(p, 64)
        if kind == 'handle': f.write(b'1' * 64)
        else: f[:] = b'1' * 64
        def diff(a, b): return [n for n, x, y in zip(Sig._fields, a, b) if x != y]
        time.sleep(.05); r = shared(p, False); b = r.read(1); r.close()
        tell(f'{kind}: another reader gets', b, '; changed when asked by file:', diff(s, sig(p)), '; in the listing:', diff(l, listed(folder)[kind]), '; free of writers:', (lambda a: a is not None and (a.close() or True))(alone(p)))
        f.flush() if kind == 'mapped' else os.fsync(f.fileno()); tell('   after the program flushed:', diff(s, sig(p)), 'listing', diff(l, listed(folder)[kind]))
        f.close(); tell('   after it closed:', diff(s, sig(p)), 'listing', diff(l, listed(folder)[kind]))

def swap(folder, edit):
    """Returns what each check says, and where the edit is in the end."""
    live, new, slot = folder + '/live', folder + '/new', folder + '/slot'
    for p in (live, new, slot):
        if os.path.exists(p): os.remove(p)
    for p, b in ((live, b'A' * 64), (new, b'B' * 64)):
        with open(p, 'wb') as f: f.write(b)
    held = shared(live, True) if edit.startswith('handle') else mapped(live, 64) if edit.startswith('mapped') else View(live, 64) if edit.startswith('view') else None
    was = sig(live)                                                       # the last comparison: all in order
    def save():
        if edit.startswith('handle'): held.seek(0); held.write(b'E' * 64)
        elif edit.startswith('mapped'): held[:] = b'E' * 64
        elif edit.startswith('view'): held.write(b'E' * 64)
        elif edit == 'atomic':
            with open(live + '~', 'wb') as f: f.write(b'E' * 64)
            os.replace(live + '~', live)
        else:
            f = shared(live, True); f.write(b'E' * 64); f.close()
            if edit == 'restore': old = was.mtime - (11644473600 * 10**9 if WINDOWS else 0); os.utime(live, ns=(old, old))
    if not edit.endswith('late'): save()
    os.rename(live, slot); os.rename(new, live)
    now = sig(slot); f = alone(slot); free = f is not None; same = None
    if free: same = content(f) == b'A' * 64; f.close()
    if edit.endswith('late'): save()                                      # after every check
    if held is not None: held.close()
    late = sig(slot); g = shared(slot, False); end = g.read(); g.close()
    print(f'  {edit:12} size+time equal: {(was.size, was.mtime) == (now.size, now.mtime)!s:5}  no writer left: {free!s:5}  content as expected: {same!s:5}   ->',
          'taken back in time' if not free or same is False else 'accepted', '; edit is in', 'the old file' if end[:1] == b'E' else 'nothing', '; time changed at the later look:', late.mtime != was.mtime)

folder = tempfile.mkdtemp(prefix='syncia-swap-')
try:
    visible(folder); print('An edit just before the swap; "late": after all checks of the file that came out')
    for edit in ('plain', 'atomic', 'restore', 'handle', 'mapped', 'handle late', 'mapped late', 'view', 'view late'):
        try: swap(folder, edit)
        except OSError as e: print(f'  {edit:12} swap refused by the system: {e}')
finally: shutil.rmtree(folder, ignore_errors=True)
