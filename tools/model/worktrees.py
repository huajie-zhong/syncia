"""One repo, two worktrees, two (or three) branches, two laptops.   worktrees.py [actions]

Agents commit, edit without committing, and switch branches in both worktrees on both laptops; the laptops exchange
one worktree or one loose branch at a time, in every order (design/spec/git.md 14-16; one exchange is atomic here).

W1  a commit never drops off a branch unless a card says so        W2  a worktree's files always belong to the tip of its branch
W3  work in different worktrees and branches never makes a card    W4  when nothing can move any more, both laptops are equal or a card is open
Planted mistakes: see BUGS.
"""
import collections, itertools, sys
BUGS = {'open': 'lands on a branch open in another worktree', 'files': 'sends a worktree without its branch', 'whole': 'treats the repo as one unit',
        'theirs': 'forgets own changes on the branch that arrives', 'cycle': 'a worktree waits until its branch is free over there'}
# laptop: (worktrees, tips)   worktree: (branch, commit its files belong to, uncommitted edit or 0)   tips: commit per branch
# world: (laptops, agreed laptop, commits: parent of each, edits made, held units, who touched what)

def older(parents, a, b):                                                # a is b or an ancestor of b
    while b is not None:
        if a == b: return True
        b = parents[b]
    return False
def lot(l, w): return l[0][w], l[1][l[0][w][0]]
def changed(l, ag, w):                                                    # the worktree, or the branch open in it
    return l[0][w] != ag[0][w] or l[1][l[0][w][0]] != ag[1][l[0][w][0]]
def set_(t, i, x): return t[:i] + (x,) + t[i + 1:]

def group(src, dst, w, bug):
    """This worktree, and those that have its branch open over there: they can only move together."""
    ws = [w]
    for x in ws:
        for o in range(len(dst[0])):
            if o not in ws and dst[0][o][0] == src[0][x][0]: ws.append(o)
    return tuple(sorted(ws))
def judge(src, dst, ag, w, bug):
    """What happens if src offers this worktree: 'same', 'old', 'take', 'hold', 'open', and which worktrees it concerns."""
    ws = group(src, dst, w, bug) if bug not in ('open', 'cycle') else (w,)
    if lot(src, w) == lot(dst, w): return 'same', (w,)
    if not changed(src, ag, w): return 'old', (w,)
    mine = any(changed(dst, ag, x) or bug != 'theirs' and dst[1][src[0][x][0]] != ag[1][src[0][x][0]] for x in ws)
    if bug == 'whole': mine |= dst != ag
    if mine: return 'hold', ws
    if bug == 'cycle' and len(group(src, dst, w, bug)) > 1: return 'open', ws
    return 'take', ws
def land(src, dst, ag, ws, bug):
    dw, dt = dst; aw, at = ag
    for w in ws:
        b = src[0][w][0]; dw = set_(dw, w, src[0][w]); aw = set_(aw, w, src[0][w])
        if bug != 'files': dt = set_(dt, b, src[1][b]); at = set_(at, b, src[1][b])
    return (dw, dt), (aw, at)

def exchanges(w, bug):
    laps, ag, parents, edits, held, touched = w; n = len(ag[0]); m = len(ag[1])
    for i in (0, 1):
        src, dst = laps[i], laps[1 - i]
        for w0 in range(n):
            if ('w', w0) in held: continue
            r, ws = judge(src, dst, ag, w0, bug)
            if any(('w', x) in held for x in ws): continue
            if r == 'same':
                if any(changed(src, ag, x) for x in ws):
                    _, a2 = land(src, dst, ag, ws, bug); yield f'{i}: worktree {ws} equal', (laps, a2, parents, edits, held, touched), None
            elif r == 'hold': yield f'{i}: worktree {ws} card', (laps, ag, parents, edits, held | {('w', x) for x in ws}, touched), ('card', ws, i)
            elif r == 'take':
                d2, a2 = land(src, dst, ag, ws, bug); yield f'{i}: worktree {ws} lands', (set_(laps, 1 - i, d2), a2, parents, edits, held, touched), ('land', dst, d2)
        for b in range(m):                                                # loose branches: open on neither laptop
            if ('b', b) in held or any(x[0] == b for l in laps for x in l[0]) or src[1][b] == ag[1][b]: continue
            if dst[1][b] == src[1][b]: yield f'{i}: branch {b} equal', (laps, (ag[0], set_(ag[1], b, src[1][b])), parents, edits, held, touched), None
            elif dst[1][b] != ag[1][b]: yield f'{i}: branch {b} card', (laps, ag, parents, edits, held | {('b', b)}, touched), ('card', (), i)
            else:
                d2 = (dst[0], set_(dst[1], b, src[1][b])); yield f'{i}: branch {b} lands', (set_(laps, 1 - i, d2), (ag[0], set_(ag[1], b, src[1][b])), parents, edits, held, touched), ('land', dst, d2)

def actions(w):
    laps, ag, parents, edits, held, touched = w
    for i in (0, 1):
        for x, (b, c, dirty) in enumerate(laps[i][0]):
            def out(name, wt, tips, p=parents, e=edits, t=frozenset({('w', x), ('b', b)})): return f'{i}: {name} in worktree {x}', (set_(laps, i, (set_(laps[i][0], x, wt), tips)), ag, p, e, held, set_(touched, i, touched[i] | t))
            yield out('commit', (b, len(parents), 0), set_(laps[i][1], b, len(parents)), parents + (c,))
            if not dirty: yield out('edit', (b, c, edits + 1), laps[i][1], e=edits + 1)
            if not dirty:
                for b2 in range(len(ag[1])):
                    if all(o[0] != b2 for o in laps[i][0]): yield out(f'switch to branch {b2}', (b2, laps[i][1][b2], 0), laps[i][1], t=frozenset({('w', x), ('b', b), ('b', b2)}))

def run(bug, depth, branches):
    one = (tuple((x, 0, 0) for x in range(2)), (0,) * branches); start = ((one, one), one, (None,), 0, frozenset(), (frozenset(), frozenset()))
    seen = {start: None}; q = collections.deque([(start, 0)]); name = bug or 'correct'
    def found(w, what, why):
        t = [what]
        while seen[w]: w, step = seen[w]; t.append(step)
        print(f'{name:8} {branches} branches: FOUND after {len(seen)} states: {why}: ' + '; '.join(reversed(t)))
    while q:
        w, d = q.popleft(); can = False
        for what, n, note in exchanges(w, bug):
            can = True
            if note and note[0] == 'land':
                _, dst, d2 = note
                for b in range(branches):
                    if not older(w[2], dst[1][b], d2[1][b]): return found(w, what, f'W1 commit {dst[1][b]} dropped from branch {b}')
                for x, (b, c, dirty) in enumerate(d2[0]):
                    if d2[1][b] != c: return found(w, what, f'W2 worktree {x} has the files of commit {c}, its branch is at {d2[1][b]}')
            if note and note[0] == 'card' and not (w[5][0] & w[5][1]): return found(w, what, 'W3 needless card')
            if n not in seen: seen[n] = (w, what); q.append((n, d))
        if not can and not w[4] and w[0][0] != w[0][1]: return found(w, 'nothing moves', 'W4 the laptops differ and nobody says so')
        if d < depth:
            for what, n in actions(w):
                if n not in seen: seen[n] = (w, what); q.append((n, d + 1))
    print(f'{name:8} {branches} branches: nothing in all {len(seen)} states of up to {depth} actions')

if __name__ == '__main__':
    d = int(sys.argv[1]) if len(sys.argv) > 1 else 3
    for bug in BUGS: run(bug, max(d, 4) if bug == 'cycle' else d, 3)
    run('', d, 2); run('', d, 3)
