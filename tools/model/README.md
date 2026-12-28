# Checking the rules

`transaction.rs` tries every order of events for one batch and its recovery: edits on both sides at any moment, lost answers, power cuts, power cuts during recovery. Its header says what is and is not covered.

    rustc -O transaction.rs && ./transaction        about a minute; `v` also prints how each violation comes about
    ./transaction 2 1 2 1 20000000                  one larger case: edits here, edits there, power cuts, link cuts, most states

The planted mistakes must all be found, or a clean result means nothing. The rules are in design/spec/consistency.md.
