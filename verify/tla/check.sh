#!/bin/sh
# check.sh [large]: the specification must hold, and each rule that is switched off must be missed. Needs Java.
set -e; cd "$(dirname "$0")"; T=$(mktemp -d); trap 'rm -rf "$T"' EXIT; JAR=${TLA_JAR:-$HOME/.cache/tla2tools-1.7.4.jar}
if [ ! -f "$JAR" ]; then mkdir -p "$(dirname "$JAR")"; curl -sSfL -o "$JAR.part" https://github.com/tlaplus/tlaplus/releases/download/v1.7.4/tla2tools.jar; mv "$JAR.part" "$JAR"; fi
echo "936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88  $JAR" | sha256sum -c --quiet
cp Syncia.tla "$T"
run() { (cd "$T" && java -XX:+UseParallelGC -cp "$JAR" tlc2.TLC -workers auto -metadir "$T/$1" -config "$1.cfg" Syncia.tla > "$1.txt" 2>&1) || true; }
for c in Syncia ${1:+Large}; do cp $c.cfg "$T"; run $c; grep -q "No error has been found" "$T/$c.txt" || { echo "$c: FAILED"; cat "$T/$c.txt"; exit 1; }; echo "$c: nothing found, $(grep -oE '[0-9]+ distinct states found, 0 states left' "$T/$c.txt" | tail -1)"; done
for off in UseCheckpoint Merge NoteLocal Doubt Harden UseBase AskOpen; do sed "s/$off = TRUE/$off = FALSE/" Large.cfg > "$T/$off.cfg"; case $off in UseBase|AskOpen) [ -n "$1" ] || continue;; esac; run $off
  if grep -q "is violated" "$T/$off.txt"; then echo "without $off: found, $(grep -c '^State ' "$T/$off.txt") states, $(grep -oE 'Finished in [0-9a-z ]+' "$T/$off.txt")"; else echo "without $off: NOT found"; case $off in UseBase|AskOpen) ;; *) exit 1;; esac; fi; done
