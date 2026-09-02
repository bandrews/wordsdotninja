# Rustomatic

A Rust port of [Nutrimatic](https://nutrimatic.org/), the pattern-search
engine behind Words.ninja, with the HTTP API built in.

It reads the **same `.index` files** as the C++ tools (no regeneration
needed), accepts the **same query language**, and produces the **same
output** — differential tests diff complete result lists against the
original binaries byte for byte, tie ordering included. The one deliberate
semantic change is noted under *Differences from Nutrimatic*.

```
rustomatic/
├── src/
│   ├── index/      on-disk trie format: reader (mmap), writer, walker
│   ├── automata/   NFA/DFA library replacing OpenFST (determinize, minimize, intersect)
│   ├── expr/       query parser, anagram construction, compiler
│   ├── search/     best-first search driver, filters, printf-compatible formatting
│   ├── tools/      make-index, merge-indexes, remove-markup
│   ├── server/     axum HTTP API (+ MCP endpoint) for the frontend
│   └── bin/        the `rustomatic` multi-tool CLI
├── tests/          HTTP API integration tests
└── scripts/        oracle.sh / difftest.sh (differential tests) and bench.sh (side-by-side timing)
```

## Building

```bash
cd rustomatic
cargo build --release          # binary at target/release/rustomatic
cargo test --release           # unit + integration tests (~80)
```

## Command line

Every original tool is a subcommand. If the binary is copied or symlinked
to a tool's name (e.g. `find-expr`) it selects that subcommand itself, so it
is a drop-in replacement for the C++ executables.

```bash
rustomatic find-expr data/wikipedia.index '<listen>'          # same output as Nutrimatic's find-expr
rustomatic find-expr data/12dicts.index 'c_t' --limit 10 --max-computation 1000000
rustomatic find-anagrams data/wikipedia.index tinsel
rustomatic find-phone-words data/12dicts.index 228
rustomatic dump-index data/12dicts.index | head
rustomatic explore-index data/wikipedia.index "the c" 4
rustomatic make-index out < articles.txt                       # writes out.00000.index, ...
rustomatic merge-indexes 5 out.*.index merged.index
bzcat pages-articles.xml.bz2 | rustomatic remove-markup | rustomatic make-index wiki
rustomatic serve --data-dir data --listen 0.0.0.0:8000
```

`find-expr` prints `score text` lines and a `# N` progress line every
100000 search steps, exactly like the original. `--limit` and
`--max-computation` are additions.

## HTTP API (`rustomatic serve`)

Same endpoints and JSON shapes the Python FastAPI tier exposed, so the
React frontend, the Discord bot and MCP clients work unchanged:

| Endpoint | Purpose |
|----------|---------|
| `GET /health` | status and which dictionaries loaded |
| `GET /dictionaries` | dictionary metadata incl. `scale_mapping` |
| `GET /search?q=&dictionary=&limit=&offset=&max_computation=` | paged results |
| `GET /search/stream?q=&dictionary=` | server-sent events (`result`, `limit_reached`, `error`, `done`) |
| `GET /mcp`, `POST /mcp` | Model Context Protocol manifest and JSON-RPC (`initialize`, `tools/list`, `tools/call`, `nutrimatic_search`) |

Differences from the Python tier, all invisible to the frontend:

* Indexes are memory-mapped once at startup and shared; there is no process
  spawn per request. A typical query answers in a few milliseconds.
* A search is a resumable **session** cached by (dictionary, query). Paging
  with `offset` continues the same search instead of recomputing it from
  scratch, and the results already computed are served instantly.
* Queries are bounded in automaton size (`--max-states`), search steps
  (`max_computation`, default 1M), wall-clock time (`--time-limit-secs`)
  and memory (`--max-search-memory`, `--max-cache-memory`); concurrency is
  capped (`--concurrency`). A pathological query gets
  `computation_limit_reached: true` or an `error` message instead of taking
  the service down.
* `/search/stream` emits valid JSON (the old tier emitted Python-repr
  strings). MCP notifications (`notifications/*`, no id) get `202` instead
  of a "method not found" error.
* Any extra `*.index` file in the data directory is served as an additional
  dictionary with generic metadata.

Configuration is by flag or environment variable; the old
`NUTRIMATIC_MAX_COMPUTATION` and `NUTRIMATIC_CPU_LIMIT` variables are still
honoured. Run `rustomatic serve --help` for the full list.

## Differences from Nutrimatic

* **Anagrams of ambiguous multi-letter parts are exact.** Nutrimatic built
  `<p1 p2 ...>` as an intersection of "contains each part" automata, which
  accepts some strings that are not rearrangements when parts overlap:
  `<(ab)(b)(a)>` matched `aba`. Rustomatic builds the anagram directly, so
  only true rearrangements match. Single-letter anagrams (the normal case)
  are unaffected and match identically.
* **Anagrams are built directly** by a subset construction over remaining
  multisets (optional parts such as `(abc)?` use an antichain
  representation), instead of intersecting n+1 automata. Compilation is
  comparable to or faster than OpenFST for letter anagrams and multi-letter
  parts; see the performance section for numbers.
* Expression compilation refuses to build automata beyond a state limit
  ("expression too complex") rather than exhausting memory.
* `remove-markup` uses Rust's `regex` engine instead of TRE. It is checked
  against the C++ tool on sample input, but exotic wiki markup could differ
  slightly. It only matters when rebuilding an index from a Wikipedia dump.

Everything else — query grammar, implicit spaces outside quotes, restart
penalties, result ordering, `%.8g` score formatting, index encoding,
`make-index` windowing, `merge-indexes` frequency cutoffs — is reproduced
exactly, including the heap tie-breaking of libstdc++'s `priority_queue`.

## Performance

Both binaries built natively on the same Apple M-series machine (C++ with
Apple clang `-O3` and Homebrew OpenFST 1.8.4), warm page cache, best of
three runs; `scripts/bench-inner.sh` reproduces the table. "steps" rows
apply the API's 1M-step budget through the `# N` progress lines.

| Query (Wikipedia unless noted) | Measured | C++ find-expr | rustomatic |
|-------------------------------|----------|--------------:|-----------:|
| `<listen>` | all 20,325 results | 0.24 s | 0.18 s |
| `_a_e_` | first 100,000 | 0.37 s | 0.35 s |
| `"the ___ of the ____"` | first 20,000 | 0.66 s | 0.64 s |
| `A{9}` | first 20,000 | 0.58 s | 0.74 s |
| `<eelqsuuu>` | first 5,000 | 0.20 s | 0.19 s |
| `_a_e_` (12dicts) | all 215,980 | 0.45 s | 0.38 s |
| `<thequickbrown>` | 1M steps | 1.03 s | 1.22 s |
| `<abcdefghijklmnop>` | 1M steps | 1.07 s | 1.33 s |
| 13 optional 4-letter parts `& _{24}` | 1M steps | 1.43 s | 2.15 s |
| `<abcdefghijklmn>&zzzz` (12dicts) | compile only | 0.115 s | 0.094 s |
| `<(cs)(dy)(er)(i)(mo)(n)(th)(__?)>&zzzz` (12dicts) | compile only | 0.127 s | 0.041 s |

In short: the two are within about 30% of each other either way.
Rustomatic is ahead on small and complete-result queries and on anagram
compilation, and 10-30% behind on long step-budgeted searches, whose cost
is dominated by a large, cache-hostile priority queue (the C++ has the
same structure). The many-optional-parts anagram is the weakest case,
about 1.7x slower to compile.

The practical win for Words.ninja is at the API level rather than in the
search loop: no process spawn and no fresh mmap per request, and paging
that resumes a cached session. Through the API, `<listen>` returns its
first page in about 50 ms and the next page in under 20 ms.

## Differential testing

`scripts/oracle.sh` runs the reference Linux builds of the C++ tools
(expected in `~/src/nutrimatic/bin`, override with `NUTRIMATIC_BIN`) inside
an `ubuntu:22.04` container with the repo's `data/` mounted.
`scripts/difftest.sh DICT [queries]` feeds every expression in
`scripts/queries.txt` to both implementations and diffs the outputs:

```bash
scripts/difftest.sh 12dicts            # ~25 queries, byte-identical
LIMIT=300 scripts/difftest.sh wikipedia my-queries.txt
```

`make-index`, `merge-indexes`, `dump-index`, `explore-index` and
`remove-markup` have been verified the same way (identical bytes / output).

`scripts/bench.sh` runs the timing comparison inside one container;
`scripts/bench-inner.sh` can also be run natively against a local C++
build (`CPP=... RS=... DATA=... bash scripts/bench-inner.sh`).
