------------------------------- MODULE Syncia -------------------------------
(* One path, two laptops. What leaves room for doubt in the design: agreement, checkpoints, lost answers, decisions,
   restored disks and shortened lists. Inside of a batch (packs, renames, flushes): the Rust simulation in ../src.

   Contents are version numbers; 0 is "no file". `anc` is truth: who was made from what. The protocol never reads it.   *)
EXTENDS Integers, FiniteSets
CONSTANTS
    \* @type: Int;
    MaxSaves,        \* edits, deletions and decisions
    \* @type: Int;
    MaxFaults,       \* restores, lost databases, shortened lists, lost answers
    \* @type: Bool;
    UseCheckpoint,   \* FALSE: compare counters (the mistake of 28 December)
    \* @type: Bool;
    AskOpen,         \* FALSE: a laptop whose last batch was never answered trusts its own memory (found by the Rust search)
    \* @type: Bool;
    Merge,           \* FALSE: each keeps only its own memory of deleted files (found by the Rust search on 29 December)
    \* @type: Bool;
    NoteLocal,       \* FALSE: a new file deleted before it was sent leaves no trace (found by TLC on 29 December)
    \* @type: Bool;
    Doubt,           \* FALSE: a file that a power cut set back is taken for an edit
    \* @type: Bool;
    Harden,          \* FALSE: the records of a synchronization were flushed once, and a power cut loses them (measured on NTFS)
    \* @type: Bool;
    UseBase          \* FALSE: the receiver does not check which version a batch replaces
Laptop == {0, 1}
None == -1
VARIABLES
    \* @typeAlias: state = { file: Int, tag: Int, agreed: Int, point: Int, count: Int, offer: Int, offered: Int, card: Bool, ask: Bool, past: Bool, chain: Set(Int) };
    \* @type: Int -> $state;
    lap,             \* what is on each laptop's disk, files and database
    \* @type: Int -> $state;
    safe,            \* what a power cut cannot take away
    \* @type: Set(<<Int, $state>>);
    images,          \* every earlier state of a laptop can come back
    \* @type: Set(<<Int, Int>>);
    anc,             \* <<new, old>>: new is old or was made from it
    \* @type: Set(Int);
    dels,            \* versions that are deletions (truth too)
    \* @type: Set(<<Int, Int, Int>>);
    chose,           \* <<decision, the version that stays, the version that goes>>
    \* @type: Int;
    fresh,           \* next version
    \* @type: Int;
    points,          \* next checkpoint
    \* @type: Int;
    saves,
    \* @type: Int;
    faults,
    \* @type: Bool;
    bad
vars == <<lap, safe, images, anc, dels, chose, fresh, points, saves, faults, bad>>

(* `tag` is the version, `file` its content: a deletion is a new version with content 0. *)
Init == \E there \in {0, 1} :      \* the file exists on both, or on neither
        /\ lap = [l \in Laptop |-> [file |-> there, tag |-> 1, agreed |-> there, point |-> 0, count |-> 0, offer |-> None, offered |-> None, card |-> FALSE, ask |-> FALSE, past |-> FALSE, chain |-> {0}]] /\ safe = lap
        /\ images = {} /\ anc = {<<1, 1>>} /\ dels = (IF there = 0 THEN {1} ELSE {}) /\ chose = {} /\ fresh = 2 /\ points = 1 /\ saves = 0 /\ faults = 0 /\ bad = FALSE

From(new, old) == <<new, old>> \in anc
Made(new, olds) == anc \union {<<new, new>>} \union {<<new, p[2]>> : p \in {q \in anc : q[1] \in olds}}
(* May x take the place of y without a question? If x was made from y. Or if y is a deletion, and x neither is nor was made
   from something it removed, unless that had been removed before x was made: then nothing that a person deleted returns. *)
Follows(x, y) == From(x, y) \/ (y \in dels /\ \A q \in anc : q[1] = y /\ q[2] \notin dels /\ From(x, q[2]) => \E d \in dels : From(x, d) /\ From(d, q[2]))
                 \/ \E t \in chose : t[1] = y /\ From(x, t[2]) /\ (From(x, t[3]) => From(t[2], t[3]))       \* y only confirmed a version that x was made from, against one that x has nothing of
Durable == safe' = IF Harden THEN lap' ELSE lap      \* after a synchronization or decision
(* Without the answer the sender has only flushed its offer: the file it sent may still be lost. *)
Sent(s, lost) == IF lost THEN safe' = [lap' EXCEPT ![s].file = safe[s].file, ![s].tag = safe[s].tag] ELSE Durable
Only(l) == safe' = [safe EXCEPT ![l] = lap'[l]]
Remember == images' = images \union {<<l, lap[l]>> : l \in Laptop}

Save(l, delete) ==
    /\ saves < MaxSaves /\ (delete => lap[l].file # 0)
    /\ lap' = [lap EXCEPT ![l].file = IF delete THEN 0 ELSE fresh, ![l].tag = fresh,
                              ![l].past = @ \/ (NoteLocal /\ delete /\ lap[l].file # lap[l].agreed)]      \* a file that was here and never sent leaves a trace too
    /\ anc' = Made(fresh, {lap[l].tag}) /\ fresh' = fresh + 1 /\ saves' = saves + 1 /\ Remember
    /\ dels' = (IF delete THEN dels \union {fresh} ELSE dels) /\ UNCHANGED <<safe, chose, points, faults, bad>>

Restore == \E i \in images :
    /\ faults < MaxFaults /\ i[2] # lap[i[1]]
    /\ lap' = [lap EXCEPT ![i[1]] = i[2]] /\ faults' = faults + 1 /\ Remember /\ Only(i[1])
    /\ UNCHANGED <<anc, dels, chose, fresh, points, saves, bad>>
LoseDb(l) ==
    /\ faults < MaxFaults
    /\ lap' = [lap EXCEPT ![l] = [@ EXCEPT !.agreed = None, !.point = None, !.count = 0, !.offer = None, !.offered = None, !.card = FALSE, !.ask = FALSE, !.past = FALSE, !.chain = {}]]
    /\ faults' = faults + 1 /\ Remember /\ Only(l) /\ UNCHANGED <<anc, dels, chose, fresh, points, saves, bad>>
Prune(l) ==
    /\ faults < MaxFaults /\ lap[l].past /\ lap[l].point # None
    /\ lap' = [lap EXCEPT ![l].past = FALSE, ![l].chain = IF NoteLocal THEN {} ELSE {lap[l].point}]
    /\ faults' = faults + 1 /\ Remember /\ Only(l) /\ UNCHANGED <<anc, dels, chose, fresh, points, saves, bad>>

(* The power goes: the file and the records each fall back to what was durable, or do not. Then recovery doubts a file that is not what the records say.
   If the note of a deletion that was never sent is lost, the deletion counts as undone: it happened seconds before. *)
Power(l, file, records) ==
    LET x == IF records THEN lap[l] ELSE safe[l]   f == IF file THEN lap[l] ELSE safe[l]
        should == IF x.offer # None THEN x.offered ELSE x.agreed
    IN /\ faults < MaxFaults /\ lap[l] # safe[l]
       /\ lap' = [lap EXCEPT ![l] = [x EXCEPT !.file = f.file, !.tag = f.tag, !.ask = @ \/ (Doubt /\ (f.file # should \/ (f.file = 0 /\ x.agreed > 0)))]]
       /\ faults' = faults + 1 /\ Remember /\ Only(l) /\ UNCHANGED <<anc, dels, fresh, points, saves, bad>>
       /\ chose' = IF f.file = 0 /\ lap[l].past /\ ~x.past THEN chose \union {<<f.tag, safe[l].tag, f.tag>>} ELSE chose

(* Both record content c and the new checkpoint. `lost`: the sender s does not get the answer. *)
\* @type: ($state, Int) => Bool;
Listed(x, c) == x.past \/ (x.agreed > 0 /\ x.agreed # c)
\* @type: ($state, Int, Bool) => $state;
Agreed(x, c, first) == [x EXCEPT !.agreed = c, !.point = points, !.count = IF first THEN 1 ELSE @ + 1, !.offer = None, !.offered = None, !.card = FALSE, !.ask = FALSE, !.past = Listed(x, c), !.chain = @ \union {points}]
(* After every meeting both remember what either knew, complete since a checkpoint that both had passed. *)
\* @type: ($state, $state, Int) => $state;
Merged(x, y, c) == IF Merge THEN [x EXCEPT !.past = @ \/ Listed(y, c), !.chain = @ \intersect y.chain] ELSE x
\* @type: ($state, $state) => $state;
Settled(x, y) == IF x.offer # None /\ x.offer = y.point
                 THEN [Merged(x, y, x.offered) EXCEPT !.agreed = y.agreed, !.ask = @ /\ x.offered # x.file, !.point = x.offer, !.count = @ + 1, !.offer = None, !.offered = None, !.past = Listed(Merged(x, y, x.offered), y.agreed), !.chain = @ \union {x.offer}] ELSE x

(* The version on s takes the place of the one on the other laptop. *)
\* @type: (Int, $state, $state, Bool, Bool) => Bool;
InUse(s, x, y, first, lost) ==      \* a program has the file open on the other laptop: both pass the checkpoint, and the change stays pending
    LET c == IF first THEN 0 ELSE x.agreed
    IN /\ lap' = [l \in Laptop |-> IF l = s THEN (IF lost THEN [x EXCEPT !.offer = points, !.offered = x.file] ELSE Agreed(Merged(x, y, x.file), c, first)) ELSE Agreed(Merged(y, x, x.file), c, first)]
       /\ points' = points + 1 /\ faults' = (IF lost THEN faults + 2 ELSE faults + 1) /\ faults' <= MaxFaults /\ Remember /\ Sent(s, lost) /\ UNCHANGED <<anc, dels, chose, fresh, saves, bad>>
\* @type: (Int, $state, $state, Bool, Bool) => Bool;
Land(s, x, y, first, lost) ==
    LET r == 1 - s
        sender == IF lost THEN [x EXCEPT !.offer = points, !.offered = x.file] ELSE Agreed(Merged(x, y, x.file), x.file, first)
        taker  == [Agreed(Merged(y, x, x.file), x.file, first) EXCEPT !.file = x.file, !.tag = x.tag]
    IN /\ lap' = [l \in Laptop |-> IF l = s THEN sender ELSE taker]
       /\ bad' = (bad \/ ~Follows(x.tag, y.tag)) /\ points' = points + 1 /\ Remember /\ Sent(s, lost)
       /\ faults' = (IF lost THEN faults + 1 ELSE faults) /\ UNCHANGED <<anc, dels, chose, fresh, saves>>
\* @type: ($state, $state) => Bool;
Ask(x, y) == /\ lap' = [l \in Laptop |-> [(IF l = 0 THEN x ELSE y) EXCEPT !.card = TRUE, !.ask = FALSE]] /\ Remember /\ Durable /\ UNCHANGED <<anc, dels, chose, fresh, points, saves, faults, bad>>
\* @type: ($state, $state, Bool, Bool) => Bool;
Same(x, y, first, lost) ==  \* equal contents, or both lack it: from now on one version. A new one only if neither came from the other
    LET one == From(x.tag, y.tag) \/ From(y.tag, x.tag)
        v == IF From(x.tag, y.tag) THEN x.tag ELSE IF From(y.tag, x.tag) THEN y.tag ELSE fresh
        asker == IF lost THEN [x EXCEPT !.offer = points, !.offered = x.file] ELSE Agreed(Merged(x, y, x.file), x.file, first)
    IN /\ lap' = [l \in Laptop |-> IF l = 0 THEN [asker EXCEPT !.tag = IF lost THEN @ ELSE v]          \* without the answer it has not learned anything
                                           ELSE [Agreed(Merged(y, x, x.file), x.file, first) EXCEPT !.tag = v]]
       /\ anc' = IF one THEN anc ELSE Made(fresh, {x.tag, y.tag})
       /\ fresh' = IF one THEN fresh ELSE fresh + 1
       /\ points' = points + 1 /\ Remember /\ Sent(0, lost) /\ faults' = (IF lost THEN faults + 1 ELSE faults) /\ UNCHANGED <<chose, saves, bad>>
       /\ dels' = (IF ~one /\ x.file = 0 THEN dels \union {fresh} ELSE dels)

\* @type: ($state, $state) => Bool;
Known(x, y) == x.point # None /\ y.point # None /\ (IF UseCheckpoint THEN x.point = y.point ELSE x.count = y.count)
\* @type: $state => Bool;
Changed(x) == x.file # x.agreed \/ (x.offer # None /\ x.offered # x.file)
\* @type: ($state, $state) => Bool;
Fits(s, r) == UseBase => (IF s.agreed = None THEN 0 ELSE s.agreed) = r.file
Sync(lost) ==
    LET x == Settled(lap[0], lap[1])  y == Settled(lap[1], x)
        cx == Changed(x)  cy == Changed(y)
    IN IF x.file = y.file
       THEN (cx \/ cy \/ ~Known(x, y) \/ x.card \/ y.card \/ x.ask \/ y.ask \/ x # lap[0] \/ y # lap[1]) /\ Same(x, y, ~Known(x, y), lost)
       ELSE IF Known(x, y) /\ ~x.card /\ ~y.card /\ ~x.ask /\ ~y.ask
       THEN IF cx /\ ~cy /\ Fits(x, y) THEN Land(0, x, y, FALSE, lost) \/ InUse(0, x, y, FALSE, lost)
            ELSE IF cy /\ ~cx /\ Fits(y, x) THEN Land(1, y, x, FALSE, lost) \/ InUse(1, y, x, FALSE, lost)
            ELSE ~lost /\ Ask(x, y)
       ELSE IF x.card /\ y.card /\ Known(x, y) THEN FALSE /\ UNCHANGED vars
       ELSE IF (x.file # 0 /\ y.file # 0) \/ x.card \/ y.card \/ x.ask \/ y.ask THEN ~lost /\ Ask(x, y)
       ELSE LET s == IF x.file # 0 THEN 0 ELSE 1   has == IF s = 0 THEN x ELSE y   lacks == IF s = 0 THEN y ELSE x
            IN IF lacks.agreed <= 0 /\ ~lacks.past /\ (AskOpen => lacks.offer = None) /\ has.chain \intersect lacks.chain # {}
               THEN Land(s, has, lacks, TRUE, lost) \/ InUse(s, has, lacks, TRUE, lost)
               ELSE ~lost /\ Ask(x, y)
Choose(w) ==                 \* a person saw both and takes the one on w
    LET x == lap[w]  y == lap[1 - w]
    IN /\ x.card /\ y.card /\ saves < MaxSaves + 1
       /\ lap' = [l \in Laptop |-> [Agreed(Merged(lap[l], lap[1 - l], x.file), x.file, FALSE) EXCEPT !.file = x.file, !.tag = fresh, !.past = @ \/ x.file = 0]]      \* a decision against a file is remembered like a deletion
       /\ anc' = Made(fresh, {x.tag, y.tag}) /\ fresh' = fresh + 1 /\ points' = points + 1 /\ saves' = saves + 1 /\ Remember /\ Durable
       /\ dels' = (IF x.file = 0 THEN dels \union {fresh} ELSE dels) /\ chose' = chose \union {<<fresh, x.tag, y.tag>>} /\ UNCHANGED <<faults, bad>>

Next == \/ \E l \in Laptop, d \in BOOLEAN : Save(l, d)
        \/ Restore \/ \E l \in Laptop : LoseDb(l) \/ Prune(l) \/ \E f, r \in BOOLEAN : Power(l, f, r)
        \/ Sync(FALSE) \/ (faults < MaxFaults /\ Sync(TRUE))
        \/ \E w \in Laptop : Choose(w)
Spec == Init /\ [][Next]_vars /\ WF_vars(Sync(FALSE))

(* Safety: nothing takes the place of a version it was not made from, unless a person chose it. *)
NoSilentLoss == ~bad
(* The same checkpoint always stands for the same agreed content. *)
OneMeaning == \A l \in Laptop : LET x == lap[l] y == lap[1 - l] IN UseCheckpoint /\ x.point # None /\ x.point = y.point /\ ~x.card /\ ~y.card => x.agreed = y.agreed
(* Liveness: once saves and faults are over, both are equal or a question is open on both, and it stays so. *)
AtRest == lap[0].file = lap[1].file \/ (lap[0].card /\ lap[1].card)
Rest == <>[]AtRest
=============================================================================
