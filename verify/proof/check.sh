#!/bin/sh
# Both proofs must hold, every step of the core must be one of the proved rules, and without any of these rules the proof
# must fail. Needs `pip install z3-solver`.
cd "$(dirname "$0")" && out=$(mktemp) || exit 1
python3 prove.py || exit 1
for rule in Doubt UseCheckpoint Merge NoteLocal PruneOpen; do
  { python3 prove.py $rule > /dev/null; [ $? = 1 ] || echo "$rule: not needed?" >> "$out"; } &
done
wait
[ -s "$out" ] && cat "$out" && exit 1
(cd .. && ${VERIFY:-cargo run --release -q --} follow correct ${1:-1} ${2:-60000}) > "$out" && python3 compare.py "$out" | tail -20 && exit "$(python3 compare.py "$out" > /dev/null; echo $?)"
exit 1
