"""Two laptops, one path, and records that go backwards.   reconcile.py [events]

Every order of: edit, going back to the first content, delete, sync, taking a disk image, restoring it (files AND
Syncia's own database), losing the database, and dropping the oldest entries of the list of past versions.

Checked: without a card, no laptop's file is replaced or removed unless the incoming state was made from it, and
nothing deleted comes back. Planted mistakes: see BUGS. A card ends the run for this path.
"""
import collections, sys
BUGS = ['pending', 'content', 'blind', 'copy', 'pruned', 'autodelete', 'wiped']
# laptop: (instance, base instance or None, meetings, pairing, past, since)   past: ((value, meeting), ...)  since: meetings before this are no longer listed
# world: (laptops, images, truth, next pairing, card)                          truth: ((parent, value), ...) by instance; value 0 = no file

def made_from(truth, new, old):
    while new is not None:
        if new == old: return True
        new = truth[new][0]
    return False

def sync(w, bug):
    (a, b), images, truth, pairing, _ = w; val = lambda i: truth[i][1]
    def done(i):                                                         # both now hold instance i
        if known: m, pair, nextp = a[2] + 1, a[3], pairing
        else: m, pair, nextp = 1, pairing, pairing + 1                   # a new count starts
        def side(x):
            old = {(val(j), m) for j in (x[0], x[1]) if j is not None and val(j) != val(i) and val(j)}
            return (i, i, m, pair, tuple(sorted(set(x[4] if known else tuple((v, 0) for v, _ in x[4])) | old)), x[5] if known else (1 if x[5] else 0))
        return ((side(a), side(b)), images, truth, nextp, False)
    card = (w[0], images, truth, pairing, True)
    known = a[3] == b[3] and a[2] == b[2] and a[1] is not None and b[1] is not None or bug == 'blind'      # same pairing, same number of meetings: the records fit together
    if val(a[0]) == val(b[0]): return done(b[0] if made_from(truth, b[0], a[0]) else a[0]), None
    if known:
        ca, cb = (x[1] is None or val(x[0]) != val(x[1]) for x in (a, b))
        if ca and cb: return card, None
        if not ca and not cb: return card, None
        new, old = (a, b) if ca else (b, a); return done(new[0]), (new, old)
    if val(a[0]) and val(b[0]): return card, None                         # both have a file, contents differ: always asked
    has, lacks = (a, b) if val(a[0]) else (b, a)
    if lacks[1] is not None and val(lacks[1]) and bug != 'pending': return card, None       # deleted here since the last meeting, not yet told
    listed = bool(lacks[4]) if bug != 'content' else val(has[0]) in {v for v, _ in lacks[4]}       # the path, not only this content
    # the list of the laptop without the file reaches back to the last meeting the other one remembers
    complete = lacks[5] == 0 or bug == 'pruned' or has[3] == lacks[3] and has[1] is not None and lacks[1] is not None and has[2] >= lacks[5]
    if bug == 'wiped' and lacks[1] is None: complete = True
    if bug == 'autodelete' and listed: return done(lacks[0]), (lacks, has)
    if bug != 'copy' and (listed or not complete): return card, None
    return done(has[0]), (has, lacks)

def next_states(w, bug):
    laptops, images, truth, pairing, card = w
    def put(i, x, t=truth): l = list(laptops); l[i] = x; return (tuple(l), images, t, pairing, False)
    for i, x in enumerate(laptops):
        now = truth[x[0]][1]; fresh = max(v for _, v in truth) + 1
        for name, v in (('edit', fresh), ('back to the first content', 1), ('delete', 0)):
            if v == now: continue
            if x[1] is not None and truth[x[1]][1] == v: yield f'{name} on {i}', put(i, (x[1],) + x[1:]), None      # same content as agreed: no change
            else: yield f'{name} on {i}', put(i, (len(truth),) + x[1:], truth + ((x[0], v),)), None
        im = list(images); im[i] = x
        if images[i] != x: yield f'image of {i}', (laptops, tuple(im), truth, pairing, False), None
        if images[i] is not None and images[i] != x: yield f'restore {i}', put(i, images[i]), None
        if x[1] is not None: yield f'database of {i} lost', put(i, (x[0], None, 0, -1 - i, (), 1)), None
        if x[4]: 
            cut = min(m for _, m in x[4]) + 1; yield f'oldest entries of {i} dropped', put(i, x[:4] + (tuple(p for p in x[4] if p[1] >= cut), max(x[5], cut))), None
    s, move = sync(w, bug); yield 'sync', s, move

def run(bug, depth):
    start = (((0, 0, 0, 0, (), 0), (0, 0, 0, 0, (), 0)), (None, None), ((None, 1),), 1, False); seen = {start}; q = collections.deque([(start, ())])
    while q:
        w, trail = q.popleft()
        if w[4] or len(trail) == depth: continue
        for what, n, move in next_states(w, bug):
            if move:
                new, old = move
                if not made_from(w[2], new[0], old[0]):
                    print(f'{bug or "correct":10} FOUND after {len(seen)} states: ' + ', '.join(trail + (what,))); return
            if n not in seen: seen.add(n); q.append((n, trail + (what,)))
    print(f'{bug or "correct":10} nothing in all {len(seen)} states of up to {depth} events')

if __name__ == '__main__':
    d = int(sys.argv[1]) if len(sys.argv) > 1 else 7
    for bug in BUGS: run(bug, d)
    run('', d)
