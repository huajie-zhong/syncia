"""Renamed folders on two laptops.   moves.py [actions]

Two files in folder p; at most one rename waiting per laptop; names p, q, r. Both laptops rename folders, create folders under a name that became free, edit,
create and delete files, and exchange in every order (design/spec/state.md 25-26; one exchange is atomic here).
A renamed folder is offered as one move. The other laptop renames too, with whatever changed inside it meanwhile: those
changes stay pending under the new name. If it renamed the folder to something else, or the new name is taken: one card.

M1  an exchange removes a content from a laptop only if the other one deleted it, or has it or something made from it
M2  a content somebody deleted does not come back to that laptop
M3  when nothing can move any more, both laptops are equal or a card is open
Planted mistakes: see BUGS.
"""
import collections, sys
BUGS = {'occupied': 'renames although the new name is taken', 'forget': 'renames the folder, not its records', 'twice': 'ignores that the folder was renamed here too',
        'apart': 'takes a move apart into "gone here" and "new there" if the folder changed on the other laptop',
        'target': 'forgets that a folder with the new name was deleted just before', 'path': 'deletes under the old name although the folder was renamed there (needs 6 actions)', 'blind': 'applies a file without comparing versions'}
NAMES = 'pqr'; FILES = 'ab'
W = collections.namedtuple('W', 'laps agreed moves truth dropped cards')  # laps, agreed: sorted ((folder, file), instance)   moves: pending rename per laptop   dropped: instances deleted by hand per laptop
def T(d): return tuple(sorted(d.items()))
def made(truth, new, old):
    while new is not None:
        if new == old: return True
        new = truth[new]
    return False
def under(d, n): return {k: v for k, v in d.items() if k[0] == n}
def renamed(d, a, b): return {((b, k[1]) if k[0] == a else k): v for k, v in d.items()}
def at(t, i, x): return tuple(x if j == i else t[j] for j in (0, 1))

def actions(w, bug):
    ag = dict(w.agreed)
    for i in (0, 1):
        me = dict(w.laps[i])
        def out(name, d, drop=(), move=w.moves[i], truth=w.truth): return f'{i}: {name}', w._replace(laps=at(w.laps, i, T(d)), truth=truth, moves=at(w.moves, i, move), dropped=at(w.dropped, i, w.dropped[i] | set(drop)))
        for n in NAMES:
            for f in FILES:
                k = (n, f); new = len(w.truth)
                if k in me:
                    if f == 'a': yield out(f'edit {n}/{f}', {**me, k: new}, truth=w.truth + (me[k],))
                    yield out(f'delete {n}/{f}', {a: b for a, b in me.items() if a != k}, [me[k]])
                elif f == 'a': yield out(f'create {n}/{f}', {**me, k: new}, truth=w.truth + (None,))
            if under(me, n):
                for m in NAMES:
                    if m == n or under(me, m): continue
                    mv = w.moves[i]
                    if mv and mv[1] == n: mv = (mv[0], m) if mv[0] != m else None                # renamed again, or back
                    elif mv: continue                                     # bound: one pending rename per laptop
                    elif under(ag, n) and not (bug == 'target' and under(ag, m)): mv = (n, m)
                    yield out(f'rename {n} to {m}', renamed(me, n, m), move=mv)

def exchanges(w, bug):
    ag = dict(w.agreed)
    for i in (0, 1):
        j = 1 - i; me, you = dict(w.laps[i]), dict(w.laps[j]); mv = w.moves[i]
        if mv:
            a, b = mv; free = not under(you, b) and not under(ag, b)
            if ('folder', a) in w.cards: continue
            left = [k for k in under(ag, b) if k not in w.cards]          # files of an older folder with the new name, deleted here: first
            if left:
                for k in left:
                    his = w.moves[j]; there = (his[1], k[1]) if his and his[0] == b and bug != 'path' else k        # it may already be under a new name there
                    y2 = {x: v for x, v in you.items() if x != there}; a2 = {x: v for x, v in ag.items() if x != k}
                    if you.get(there) not in (None, ag[k]): yield f'{i}: card for {"/".join(k)}', w._replace(cards=w.cards | {k}), None
                    else: yield f'{i}: {"/".join(k)} deleted', w._replace(laps=at(w.laps, j, T(y2)), agreed=T(a2), moves=at(w.moves, j, None) if there != k and not under(a2, b) else w.moves), (j, you, y2, i, me)
            elif under(ag, b): pass
            elif w.moves[j] == mv: yield f'{i}: both renamed {a} to {b}', w._replace(agreed=T(renamed(ag, a, b)), moves=(None, None)), None
            elif bug == 'apart' and under(you, a) != under(ag, a): yield f'{i}: move {a} to {b} taken apart', w._replace(moves=at(w.moves, i, None)), None
            elif (w.moves[j] is None or bug == 'twice') and (free or bug == 'occupied'):
                y2 = renamed(you, a, b); a2 = ag if bug == 'forget' else renamed(ag, a, b)
                yield f'{i}: folder {a} is now {b}', w._replace(laps=at(w.laps, j, T(y2)), agreed=T(a2), moves=at(w.moves, i, None)), (j, you, y2, i, me)
            else: yield f'{i}: card, folder {a} renamed to {b}', w._replace(cards=w.cards | {('folder', a)}), None
            continue
        if w.moves[j]: continue                                          # their move is answered first
        for k in set(me) | set(ag):
            if me.get(k) == ag.get(k) or k in w.cards: continue
            if me.get(k) == you.get(k): a2 = dict(ag); a2.pop(k, None); a2.update({k: me[k]} if k in me else {}); yield f'{i}: {"/".join(k)} equal', w._replace(agreed=T(a2)), None; continue
            if you.get(k) != ag.get(k) and bug != 'blind': yield f'{i}: card for {"/".join(k)}', w._replace(cards=w.cards | {k}), None; continue
            y2, a2 = dict(you), dict(ag)
            for d in (y2, a2): d.pop(k, None); d.update({k: me[k]} if k in me else {})
            yield f'{i}: {"/".join(k)} {"lands" if k in me else "deleted"}', w._replace(laps=at(w.laps, j, T(y2)), agreed=T(a2)), (j, you, y2, i, me)

def run(bug, depth):
    one = T({('p', 'a'): 0, ('p', 'b'): 1}); start = W((one, one), one, (None, None), (None, None), (frozenset(),) * 2, frozenset())
    seen = {start: None}; q = collections.deque([(start, 0)]); name = bug or 'correct'; twice = 0
    def found(w, what, why):
        t = [what]
        while seen[w]: w, s = seen[w]; t.append(s)
        print(f'{name:8} FOUND after {len(seen)} states: {why}: ' + '; '.join(reversed(t)))
    while q:
        w, d = q.popleft(); can = False
        for what, n, note in exchanges(w, bug):
            can = True
            if note:
                j, was, now, i, src = note
                for x in set(was.values()) - set(now.values()):
                    if x not in w.dropped[i] and not any(made(w.truth, y, x) for y in src.values()) and not any(made(w.truth, y, x) for y in w.dropped[i]): return found(w, what, f'M1 content {x} removed from {j}')
                for x in set(now.values()) - set(was.values()):
                    if x in w.dropped[j]: return found(w, what, f'M2 deleted content {x} back on {j}')
            if n not in seen: seen[n] = (w, what); q.append((n, d))
        if not can and w.laps[0] != w.laps[1] and not w.cards: return found(w, 'nothing moves', 'M3 the laptops differ and nobody says so')
        if not can and len({v for _, v in w.laps[0]}) < len(w.laps[0]): twice += 1
        if d < depth:
            for what, n in actions(w, bug):
                if n not in seen: seen[n] = (w, what); q.append((n, d + 1))
    print(f'{name:8} nothing in all {len(seen)} states of up to {depth} actions; {twice} ended with a file under two names')
if __name__ == '__main__':
    d = int(sys.argv[1]) if len(sys.argv) > 1 else 3
    for bug in BUGS: run(bug, d)
    run('', d)
