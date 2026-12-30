#!/bin/sh
# Proves the code that is marked for Verus. `verus.sh broken`: also that the proof fails for each mistake in `broken.py`.
# Verus is built once from its source (4 min) into $VERUS, by default ~/.cache/syncia-verus. Needs git, cargo, python3-venv.
set -e
cd "$(dirname "$0")"
AT=7ade77e070e831c5eeea3ce601da23b229a44777
export RUSTUP_TOOLCHAIN=1.100.1 # the one that this Verus is made for
VERUS=${VERUS:-$HOME/.cache/syncia-verus}
if [ ! -x "$VERUS/bin/cargo-verus" ]; then
  mkdir -p "$VERUS/source" && cd "$VERUS/source"
  git init -q . && git fetch -q --depth 1 https://github.com/verus-lang/verus $AT && git checkout -q FETCH_HEAD
  python3 -m venv ../z3 && ../z3/bin/pip install -q z3-solver==4.16.0.0
  cp "$(find ../z3 -name z3 -type f | head -1)" source/z3
  (cd source && rustup toolchain install $RUSTUP_TOOLCHAIN --profile minimal -c rustc-dev,llvm-tools,rustfmt > /dev/null 2>&1; cargo build -q --release -p rust_verify -p verus -p cargo-verus)
  mkdir ../bin && cp source/z3 source/target-verus/release/cargo-verus source/target-verus/release/verus source/target-verus/release/rust_verify ../bin
  cd - > /dev/null && rm -rf "$VERUS/source" "$VERUS/z3"
fi
export VERUS_Z3_PATH="$VERUS/bin/z3" PATH="$VERUS/bin:$PATH"
for part in local windows app; do (cd $part && CARGO_TARGET_DIR="$VERUS/target" cargo-verus verus verify); done
[ "$1" != broken ] || TMPDIR="$VERUS" python3 broken.py cargo-verus verus verify
