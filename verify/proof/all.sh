#!/bin/sh
# All proofs that `PROOF.md` names, one after the other: about 20 minutes on 4 cores, 13 GB of memory at most. Stops at the first that fails.
# Needs cargo and `pip install z3-solver==5.5.0.0`. `all.sh quick`: only those that take less than two minutes, 5 minutes together.
# The proofs with Verus are apart, because building Verus takes a while: `sh proof/verus.sh broken`.
cd "$(dirname "$0")/.." || exit 1
cargo build --release -q -p verify || exit 1
V=../target/release/verify; out=$(mktemp); trap 'rm -f "$out"' EXIT
say() { printf '\n== %s\n' "$*"; }
follows() { "$@" > "$out" 2> /dev/null; ok=$?; grep -v ' | ' "$out" | tail -3; python3 proof/compare.py "$out" || exit 1; [ $ok = 0 ] || exit 1; }
say "1. The rules keep both promises, need five of their parts, and the core follows them in 60,000 random runs"; VERIFY=$V sh proof/check.sh || exit 1
say "2. The core follows the rules, from any records"
for p in starts answers edits decisions others both; do say "$p"; follows $V any $p; done
export NOSTOP=1; say "lands, power cuts only"; follows $V any lands; unset NOSTOP
[ "$1" = quick ] && exit
for p in same other lands; do say "$p"; follows $V any $p; done
export NOSTOP=1; say "elsewhere, power cuts only"; follows $V any elsewhere; unset NOSTOP
say "3. Two mistakes put into the core must break this"
for m in cardlost doubt; do $V any other $m > "$out"; python3 proof/compare.py "$out" > /dev/null && { echo "$m was not noticed"; exit 1; }; echo "$m: noticed"; done
say "All hold"
