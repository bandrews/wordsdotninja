# Rustomatic

A Rust port of [Nutrimatic](https://nutrimatic.org/), the pattern-search
engine behind Words.ninja, with the HTTP API built in.

It reads the **same `.index` files** as the C++ tools (no regeneration
needed), accepts the **same query language**, and produces the **same
results** — differential tests compare complete result lists and scores
against the original binaries. (Results that share a score may be listed
in a different order; see *Differences from Nutrimatic*.)

```
rustomatic/
├── src/
│   ├── index/      on-disk trie format: reader (mmap), writer, walker
│   ├── automata/   NFA/DFA library replacing OpenFST (determinize, minimize, intersect)
│   ├── expr/       query parser, anagram construction, compiler
│   ├── tea/        the alternative TEA query language (docs/tea-syntax.md)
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
| `GET /search?q=&dictionary=&limit=&offset=&max_computation=` | paged results (add `syntax=tea` for [TEA patterns](../docs/tea-syntax.md)) |
| `GET /search/stream?q=&dictionary=` | server-sent events (`result`, `limit_reached`, `error`, `done`) |
| `GET /mcp`, `POST /mcp` | Model Context Protocol manifest and JSON-RPC (`initialize`, `tools/list`, `tools/call`, `nutrimatic_search`) |

Differences from the Python tier, all invisible to the frontend:

* Indexes are memory-mapped once at startup and shared; there is no process
  spawn per request. A typical query answers in a few milliseconds.
* A search is a resumable **session** cached by (dictionary, query). Paging
  with `offset` continues the same search instead of recomputing it from
  scratch, and the results already computed are served instantly.
* A query is compiled and searched on a worker thread, and requests for the
  same query share the work, so a slow one doesn't hold up the others.
* Queries are bounded in automaton size (`--max-states`; plain anagrams may
  have four times as many, enough for 20 different letters), search steps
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

* **Ties are ordered differently.** The search uses a radix heap (see
  *Performance*) instead of a binary heap, so results with exactly equal
  scores can appear in a different order than the C++ prints them. The set
  of results and every score are identical.

Everything else — query grammar, implicit spaces outside quotes, restart
penalties, decreasing-score ordering, `%.8g` score formatting, index
encoding, `make-index` windowing, `merge-indexes` frequency cutoffs — is
reproduced exactly.

## Performance

Both binaries built natively on the same Apple M-series machine (C++ with
Apple clang `-O3` and Homebrew OpenFST 1.8.4), warm page cache, best of
three runs; `scripts/bench-inner.sh` reproduces the table. "steps" rows
apply the API's 1M-step budget through the `# N` progress lines.

| Query (Wikipedia unless noted) | Measured | C++ find-expr | rustomatic | speedup |
|-------------------------------|----------|--------------:|-----------:|--------:|
| `<listen>` | all 20,325 results | 0.25 s | 0.07 s | 3.4x |
| `_a_e_` | first 100,000 | 0.38 s | 0.15 s | 2.5x |
| `"the ___ of the ____"` | first 20,000 | 0.56 s | 0.17 s | 3.3x |
| `A{9}` | first 20,000 | 0.53 s | 0.22 s | 2.5x |
| `<eelqsuuu>` | first 5,000 | 0.17 s | 0.06 s | 2.6x |
| `_a_e_` (12dicts) | all 215,980 | 0.38 s | 0.21 s | 1.8x |
| `a_*&_*z` (12dicts) | first 300 | 5.62 s | 1.08 s | 5.2x |
| `<thequickbrown>` | 1M steps | 0.81 s | 0.25 s | 3.3x |
| `<abcdefghijklmnop>` | 1M steps | 0.74 s | 0.40 s | 1.8x |
| 13 optional 4-letter parts `& _{24}` | 1M steps | 0.94 s | 0.55 s | 1.7x |
| `<abcdefghijklmn>&zzzz` (12dicts) | compile only | 0.073 s | 0.029 s | 2.5x |
| `<(cs)(dy)(er)(i)(mo)(n)(th)(__?)>&zzzz` (12dicts) | compile only | 0.079 s | 0.018 s | 4.4x |

Where the speed comes from:

* **A radix heap instead of a binary heap.** The best-first search is
  monotone: nothing pushed ever scores higher than what was just popped
  (a child's count is at most its parent's; restarts only scale down). A
  radix heap turns that into amortized O(1) pushes and pops with sequential
  memory access, where the binary heap's sift touched O(log n) random cache
  lines per pop. This alone made the search loop 3-5x faster.
* **Decode only accepted children.** The trie decoder skips the count and
  offset bytes of children the filter rejects, and the root's children (hit
  by every restart) are decoded once.
* **Faster automata.** Anagrams are built by a direct subset construction
  over remaining multisets, and minimization uses Valmari-Lehtinen
  partition refinement on the partial transition function.

Through the API the gains compound with the architectural ones: no process
spawn or fresh mmap per request, and paging that resumes a cached session.
`<listen>` returns its first page in about 50 ms and the next page in under
20 ms.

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
