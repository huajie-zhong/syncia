"""Two laptops, one path, and records that go backwards.   reconcile.py [events] [random runs]

Every order of: edit, going back to the first content, delete, sync, sync whose answer is lost, taking a disk image
(two are kept per laptop), restoring either (files AND Syncia's own database), losing the database, and dropping the
oldest entries of the list of past versions.

Every successful sync gets a new random *checkpoint*, stored by both laptops with what they agreed on. Records fit
together only if both name the same checkpoint. A sync is offered under its checkpoint before it is done, so a lost
answer is recognised. A number is never offered twice.

Checked: without a card, no laptop's file is replaced or removed unless the incoming state was made from it, and
nothing deleted comes back; and the same checkpoint always means the same agreed version.
Planted mistakes: see BUGS. A card ends the run for this path.
"""
import collections, random, sys
BUGS = ['count', 'reuse', 'pending', 'content', 'blind', 'copy', 'pruned', 'autodelete', 'wiped']
IMAGES = 2
Laptop = collections.namedtuple('Laptop', 'now base point offer past chain')
# now, base: instances, base None without a database   point: last checkpoint   offer: (checkpoint, instance) sent, no answer yet
# past: ((value, checkpoint at which it was replaced), ...)   chain: checkpoints passed, as far back as `past` is complete
World = collections.namedtuple('World', 'laptops images truth points card')
# truth: ((parent, value), ...) by instance; value 0 = no file   points: (pairing, count) of each checkpoint, only for the mistake 'count'
# The review of 28 December: equal counts, different histories
REVIEW = ['image of 0', 'image of 1', 'edit on 0', 'sync', 'image of 0', 'restore 0 from image 1', 'restore 1 from image 1', 'edit on 1', 'sync', 'restore 0 from image 2', 'edit on 0', 'sync']

def made_from(truth, new, old):
    while new is not None:
        if new == old: return True
        new = truth[new][0]
    return False

def agree(x, i, point, truth):
    """Laptop x now has instance i as agreed at this checkpoint."""
    val = lambda j: truth[j][1]; old = {(val(j), point) for j in (x.now, x.base) if j is not None and val(j) and val(j) != val(i)}
    return Laptop(i, i, point, None, tuple(sorted(set(x.past) | old)), x.chain + (point,))

def sync(w, bug, lost=False):
    truth = w.truth; val = lambda i: truth[i][1]; laps = list(w.laptops)
    for i in (0, 1):                                                     # the other one did it, only the answer was lost
        x, y = laps[i], laps[1 - i]
        if x.offer and x.offer[0] == y.point: laps[i] = agree(x, x.offer[1], y.point, truth)._replace(now=x.now)
    a, b = laps = [x._replace(now=x.base) if x.base is not None and val(x.now) == val(x.base) else x for x in laps]      # the agreed content again: no change
    card = w._replace(card=True)
    if a.base is None or b.base is None: known = False
    elif bug == 'count': known = w.points[a.point] == w.points[b.point]
    else: known = a.point == b.point
    if bug == 'blind': known = a.base is not None and b.base is not None
    if known and a.point == b.point and a.base != b.base: return card, 'different agreed versions'
    def done(i):
        """Both now hold instance i. The one that had it is the sender."""
        s = 0 if a.now == i else 1; x = laps[s]
        reuse = bug == 'reuse' and x.offer; p = x.offer[0] if reuse else len(w.points)
        pair, n = w.points[x.point] if known else (max(q for q, _ in w.points) + 1, 0)
        new = list(laps); new[1 - s] = agree(laps[1 - s], i, p, truth); new[s] = x._replace(offer=(p, i)) if lost else agree(x, i, p, truth)
        return w._replace(laptops=tuple(new), points=w.points if reuse else w.points + ((pair, n + 1),))
    if known and a.now == a.base and b.now == b.base and a.base == b.base: return w._replace(laptops=tuple(laps)), None      # nothing to do, no new checkpoint
    if val(a.now) == val(b.now): return done(b.now if made_from(truth, b.now, a.now) else a.now), None
    if known:
        ca, cb = (x.base is None or val(x.now) != val(x.base) for x in (a, b))
        if ca == cb: return card, None
        new, old = (a, b) if ca else (b, a); return done(new.now), (new, old)
    if val(a.now) and val(b.now): return card, None                       # both have a file, contents differ: always asked
    has, lacks = (a, b) if val(a.now) else (b, a)
    if lacks.base is not None and val(lacks.base) and bug != 'pending': return card, None      # deleted here since the last sync, not yet told
    listed = bool(lacks.past) if bug != 'content' else val(has.now) in {v for v, _ in lacks.past}      # the path, not only this content
    complete = bool(set(has.chain) & set(lacks.chain)) or bug == 'pruned'  # a checkpoint both passed, and the list reaches back to it
    if bug == 'wiped' and lacks.base is None: complete = True
    if bug == 'autodelete' and listed: return done(lacks.now), (lacks, has)
    if bug != 'copy' and (listed or not complete): return card, None
    return done(has.now), (has, lacks)

def next_states(w, bug):
    truth = w.truth
    def put(i, x, t=truth): l = list(w.laptops); l[i] = x; return w._replace(laptops=tuple(l), truth=t)
    for i, x in enumerate(w.laptops):
        now = truth[x.now][1]; fresh = max(v for _, v in truth) + 1
        for name, v in (('edit', fresh), ('back to the first content', 1), ('delete', 0)):
            if v == now: continue
            if x.base is not None and not x.offer and truth[x.base][1] == v: yield f'{name} on {i}', put(i, x._replace(now=x.base)), None      # same content as agreed: no change
            else: yield f'{name} on {i}', put(i, x._replace(now=len(truth)), truth + ((x.now, v),)), None
        kept = w.images[i]
        if len(kept) < IMAGES and x not in kept: im = list(w.images); im[i] = kept + (x,); yield f'image of {i}', w._replace(images=tuple(im)), None
        for n, old in enumerate(kept):
            if old != x: yield f'restore {i} from image {n + 1}', put(i, old), None
        if x.base is not None: yield f'database of {i} lost', put(i, Laptop(x.now, None, None, None, (), ())), None
        if x.past:
            first = min(x.chain.index(p) for _, p in x.past); yield f'oldest entries of {i} dropped', put(i, x._replace(past=tuple(e for e in x.past if x.chain.index(e[1]) > first), chain=x.chain[first:])), None
    for lost in (False, True):
        s, move = sync(w, bug, lost); yield 'sync, answer lost' if lost else 'sync', s, move

def wrong(w, move):
    if isinstance(move, str): return move
    return move and not made_from(w.truth, move[0].now, move[1].now) and 'replaced by something not made from it'
START = World((Laptop(0, 0, 0, None, (), (0,)),) * 2, ((), ()), ((None, 1),), ((0, 0),), False)

def follow(events, bug, show=False):
    w = START
    for e in events:
        n, move = next((n, m) for name, n, m in next_states(w, bug) if name == e)
        if show and e == 'sync':
            a, b = w.laptops; print(f'    sync: counts {w.points[a.point][1]} {w.points[b.point][1]}, checkpoints {a.point} {b.point}, agreed versions {a.base} {b.base}: card={n.card}', '' if not isinstance(move, tuple) or not move else f'made_from={made_from(w.truth, move[0].now, move[1].now)}')
        why = wrong(w, move)
        if why or n.card: return n, why
        w = n
    return w, None
def run(bug, depth, first=(), quiet=False):
    start, why = follow(first, bug)
    if why or start.card: return 0
    seen = {start}; q = collections.deque([(start, ())])
    while q:
        w, trail = q.popleft()
        if w.card or len(trail) == depth: continue
        for what, n, move in next_states(w, bug):
            why = wrong(w, move)
            if why: print(f'{bug or "correct":10} FOUND after {len(seen)} states: {why}: ' + ', '.join(tuple(first) + trail + (what,))); return -1
            if n not in seen: seen.add(n); q.append((n, trail + (what,)))
    if not quiet: print(f'{bug or "correct":10} nothing in all {len(seen)} states of up to {depth} events', flush=True)
    return len(seen)
def walks(bug, runs, length=20):
    r = random.Random(1); cards = 0
    for k in range(runs):
        w = START; trail = []
        for _ in range(length):
            what, n, move = r.choice(list(next_states(w, bug))); trail.append(what); why = wrong(w, move)
            if why: print(f'{bug or "correct":10} FOUND in random run {k + 1}: {why}: ' + ', '.join(trail)); return
            if n.card: cards += 1; continue                              # not this one: go on without the sync
            w = n
    print(f'{bug or "correct":10} nothing in {runs} random runs of {length} events, {cards} cards on the way')

if __name__ == '__main__':
    d = int(sys.argv[1]) if len(sys.argv) > 1 else 6; runs = int(sys.argv[2]) if len(sys.argv) > 2 else 20000
    for bug in ('count', ''):
        print('The 12 events of the review,', 'counting syncs:' if bug else 'with checkpoints:'); follow(REVIEW, bug, True)
    for bug in BUGS:
        if run(bug, d) >= 0: walks(bug, runs * 10)
    run('', d); walks('', runs)
    total = [run('', max(d - 2, 1), REVIEW[:k], True) for k in range(1, len(REVIEW))]
    print(f'correct    {"nothing" if min(total) >= 0 else "FOUND"} in {sum(total)} states: every order of {max(d - 2, 1)} events after each beginning of the 12')
