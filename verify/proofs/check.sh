#!/bin/sh
# Both proofs must succeed, and each must fail as soon as a rule that it needs is switched off. Needs `pip install z3-solver`.
cd "$(dirname "$0")" && out=$(mktemp -d) || exit 1
one() { python3 "$1.py" "$2" > "$out/$1-$3" 2>&1; }
one replaced "" proved & one deleted "" proved &
for rule in UseBase,UseCheckpoint Doubt; do one replaced $rule needs-$rule & done; wait
for rule in UseCheckpoint Merge NoteLocal; do one deleted $rule needs-$rule & done; wait
for rule in Doubt Harden PruneOpen; do one deleted $rule needs-$rule & done; wait
bad=0
for f in "$out"/*; do
  case $f in *-proved) want='| PROVED' ;; *) want='| NOT proved' ;; esac
  if grep -qF "$want" "$f"; then echo "${f##*/}: as it should be"; else echo "${f##*/}: WRONG"; cat "$f"; bad=1; fi
done
exit $bad
