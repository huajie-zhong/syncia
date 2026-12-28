"""The closing round of Finish & switch: when may Syncia say "both have the state of 14:02:10"?   closing.py [edits]

Two laptops, one file. Edits happen at any moment; Syncia hears of them later. Contents land in memory and reach the
disk with a flush. A laptop makes a *report* right after a barrier: nothing pending, nothing unflushed, and the content.
The point exists once the two newest reports are equal. Every order of: edit, event, barrier with report, transfer, flush, power cut.

C1  a point is announced only for a content that both laptops really had at the moment of their report
C2  after a power cut each laptop has that content, or one made from it
C3  the line "no change noticed since" is gone once Syncia has seen a change
Planted mistakes: see BUGS.
"""
import collections, sys
BUGS = {'nobarrier': 'reports without waiting for events', 'noflush': 'reports what is only in memory', 'pending': 'announces although a change still waits and the reports differ', 'sticky': 'keeps the line after a change'}
# laptop: (file, on disk, what Syncia knows)   world: (laptops, agreed, reports, parents, announced or None, line shown, cuts left)
def made(p, new, old):
    while new is not None:
        if new == old: return True
        new = p[new]
    return False
def steps(w, bug, edits):
    l, ag, rep, par, point, line, cuts = w
    def put(i, x): return tuple(x if j == i else l[j] for j in (0, 1))
    for i in (0, 1):
        f, disk, known = l[i]; o = l[1 - i]
        if len(par) <= edits: yield f'edit on {i}', (put(i, (len(par), disk, known)), ag, rep, par + (f,), point, line, cuts), None
        if known != f: yield f'{i} hears of it', (put(i, (f, disk, f)), ag, rep, par, point, line and bug == 'sticky', cuts), None
        if disk != f: yield f'{i} flushes', (put(i, (f, f, known)), ag, rep, par, point, line, cuts), None
        # barrier: everything done so far is known; then the report
        k = known if bug == 'nobarrier' else f; still = line and (k == known or bug == 'sticky')
        good = (k == ag or bug == 'pending') and (disk == f or bug == 'noflush')
        r = tuple(((k, f) if good else None) if j == i else rep[j] for j in (0, 1)); yield f'{i} reports', (put(i, (f, disk, k)), ag, r, par, point, still, cuts), None
        # transfer: only onto the version it was made from, looked at again at the moment of the swap
        if known == f != ag and o[0] == ag: yield f'{i} sends', (put(1 - i, (f, o[1], f)), f, (None, None), par, point, line and bug == 'sticky', cuts), None
        if cuts: yield f'power cut on {i}', (put(i, (disk, disk, disk)), ag, (None, None), par, point, False, cuts - 1), ('cut', i, disk)
    if rep[0] and rep[1] and (rep[0][0] == rep[1][0] or bug == 'pending') and point is None: yield 'announce', (l, ag, rep, par, rep[0][0], bug == 'sticky' or all(k == rep[0][0] for _, _, k in l), cuts), ('point', rep)
def run(bug, edits):
    start = (((0, 0, 0), (0, 0, 0)), 0, (None, None), (None,), None, False, 1); seen = {start: None}; q = collections.deque([start]); name = bug or 'correct'
    def found(w, what, why):
        t = [what]
        while seen[w]: w, s = seen[w]; t.append(s)
        print(f'{name:9} FOUND after {len(seen)} states: {why}: ' + '; '.join(reversed(t)))
    while q:
        w = q.popleft()
        for what, n, note in steps(w, bug, edits):
            if note and note[0] == 'point' and not (note[1][0][0] == note[1][0][1] == note[1][1][0] == note[1][1][1]): return found(w, what, 'C1 not what both had')
            if note and note[0] == 'cut' and w[4] is not None and not made(w[3], note[2], w[4]): return found(w, what, 'C2 the announced state is gone')
            if n[5] and any(k != n[4] and k != w[4] for _, _, k in n[0]) and n[4] is not None: return found(w, what, 'C3 still says "no change noticed"')
            if n not in seen: seen[n] = (w, what); q.append(n)
    print(f'{name:9} nothing in all {len(seen)} states with up to {edits} edits')
if __name__ == '__main__':
    e = int(sys.argv[1]) if len(sys.argv) > 1 else 3
    for b in BUGS: run(b, e)
    run('', e)
