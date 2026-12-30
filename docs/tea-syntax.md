# TEA syntax

words.ninja can read patterns in the language of Ross Beresford's *TEA
Crossword Helper* (Crossword Man) as an alternative to the standard
Nutrimatic syntax. It searches the same dictionaries; no index was rebuilt
for it.

## Turning it on

Settings (the gear in the header, or the link at the bottom of the front
page) → **TEA syntax**. The choice is stored in a cookie, `wordsninja-tea`,
for a year. There is no cookie unless TEA is on, and turning TEA off deletes
it. The in-app reference is at `/tea`.

A TEA search has `syntax=tea` in its URL, so a shared link works for people
who haven't turned TEA on, and an ordinary link still works for people who
have.

## What works

Every feature in TEA's own [feature table][features] works. The answers below
are from the 12Dicts dictionary.

| Feature | Pattern | Finds |
|---------|---------|-------|
| Template (`.` or `?` is any letter) | `.l...r.n` | electron |
| Choice list, `[^...]` to exclude | `.e.[jklm].r.` | perjury, deplore |
| Wildcard (any number of letters) | `.e.y.r*` | dehydrate |
| Anagram | `;lobikes` | obelisk |
| Anagram with a choice list | `;diners[ai]` | insider, sardine |
| Anagram with a wildcard | `;opqr*` | propinquity |
| Template and anagram | `g......;tangier` | granite |
| Scrabble search | `*;aehirlp` | hailer, harelip |
| Countdown-style search | `*;rexagdoni` | organdie |
| Punctuation | `...-..-.....` | fly by night ([see below](#limits-set-by-the-dictionaries)) |
| Macros (`@` vowel, `#` consonant) | `*@@@@@*` | queueing (TEA's example, *miaoued*, isn't in the dictionaries) |
| Subpattern | `p*(;kea)*t` | parakeet |
| Subpattern in an anagram (stays in one piece) | `;quarry(...)` | reliquary |
| Logic (`&`, `\|`, `!`) | `;aefgiln & !*ing` | finagle |
| Cryptogram (letter variables `0`-`9`) | `.112.....12` | coordinator |
| Palindrome | `123454321` | rotavator |
| Isogram | `;1122334455` | arraigning |

So do these parts of TEA's window and options dialog:

| TEA | Here |
|-----|------|
| Shortest and Longest | "Letters ... to ..." under the search box |
| `@ becomes`, `# becomes` | Settings |
| Exclusive letter variables | Settings |
| Anagram balances (`+QS`, `-B`) | Shown after each answer |
| Filtering out phrases | "Include phrases" under the search box |

Spaces are ignored unless a template contains a space or other punctuation
mark; then word breaks must be exactly where the template has them. Spaces
around a pattern and inside an anagram never matter. Capitals in a pattern
are the same as small letters.

## What doesn't work

### Limits set by the dictionaries

When the indexes were built, text was reduced to `a`-`z`, `0`-`9` and spaces.
Fixing any of these would mean rebuilding them.

- **Hyphens match any word break.** Every punctuation mark except the
  apostrophe became a space, so `-`, `,`, `:` and `/` all match a space.
  `...-..-.....` finds *fly by night* but also *out of doors*. The results
  carry a note saying so.
- **Apostrophes can't be checked.** They were deleted: *don't* is stored as
  *dont*. An apostrophe in a pattern is skipped, so `...'.` finds every
  four-letter word. This too gets a note.
- **Capitals are gone**, so proper names can't be told apart or filtered out.
- **Accented letters** became spaces in the Wikipedia dictionary (*príncipe*
  is *pr ncipe*). A pattern containing one is an error.
- **Fragments of phrases turn up.** The Wikipedia dictionary holds stretches
  of text, not headwords, so answers include *player in*. 12Dicts has a few
  too (*mother in*, from *mother in law*). Turning off phrases removes them.
- **Some words are missing**, such as *miaoued* and *illude*.

### Limits of this implementation

- **Entries with digits are never found.** In TEA syntax `0`-`9` are letter
  variables, so a pattern can't ask for a digit, and `.` and `*` only match
  letters. The standard syntax can find these.
- **Answers are in order of frequency.** TEA puts the shortest anagram
  balance first. Use the length limits to get at the longest answers.
- **Phrases aren't made up.** Unlike the standard syntax, TEA syntax only
  finds entries in the dictionary, as TEA does. It won't string entries
  together to use up an anagram.
- **Searches have a budget** of steps, time and memory. On Wikipedia,
  patterns that start with `*` and letter-variable patterns with few answers
  can use it up before finding everything; the heading above the results then
  says "limit reached". For example `123454321` runs out before reaching
  *rotavator* on Wikipedia, but finishes with phrases turned off, or on
  12Dicts.
- **Very large anagrams** are refused as too complex. The limit is 20
  different letters; repeated ones add much less, so most phrases of up to 25
  letters or so fit. It is lower if the anagram is combined with a template or
  another pattern, or contains choice lists that overlap.
- **Letter variables inside parentheses** can't be used together with `&`,
  `!` or a template;anagram inside the same parentheses, as in `(1* & *1)2`.
  This is an error, not a wrong answer. Outside parentheses there is no such
  restriction.
- **Only the Rust backend** understands TEA syntax. TEA searches use it even
  if the C++ backend is selected in Settings.

### Not included

TEA's word lists (including the ENABLE dictionary), definitions, and result
filters for proper names and hyphenated words.

## Interpretations

This was written from TEA's feature table and the ten steps of its pattern
tutorial, whose examples are all in the tests. They don't cover everything,
and TEA's help file wasn't available, so a few details are the most sensible
reading rather than known behaviour:

- `!` binds tightest, then `&`, then `|`. Parentheses override this.
- Each pattern joined by `&` or `|` has its own letter variables: `11* & *11`
  finds words that start with one double letter and end with another.
- Letter variables have to differ from each other, but may equal a letter
  that is spelled out: `a1` matches *aa*.
- In a template;anagram, every letter of the answer has to come from the
  anagram, including letters spelled out in the template. If the anagram has
  a `*`, all of its letters have to be used and any others may be.
- `!` inside parentheses matches any run of letters, including an empty one,
  that the pattern doesn't.
- `[a-m]` in a choice list is a range.

If you know TEA behaves differently in any of these cases, it's a bug here.

## API

`GET /search` and `GET /search/stream` take these parameters:

| Parameter | Default | Meaning |
|-----------|---------|---------|
| `syntax` | `nutrimatic` | `tea` to read `q` as a TEA pattern |
| `macro_at`, `macro_hash` | `[aeiou]`, `[^aeiou]` | What `@` and `#` expand to |
| `exclusive` | `true` | Must different letter variables be different letters? |
| `min_length`, `max_length` | none | Fewest and most letters in an answer |
| `phrases` | `true` | Include answers of more than one word? |

`/search` responses have a `syntax` field, `notes` (remarks on how the
pattern was read) when there are any, and a `balance` on results that have
one. Remember to URL-encode the pattern: `;`, `&`, `#` and `+` are special.

```bash
curl -G 'https://api.words.ninja/search' \
  --data-urlencode 'q=*;aehirlp' -d syntax=tea -d dictionary=12dicts -d min_length=6
```

## Implementation

- `rustomatic/src/tea/`: the parser, the compiler and the letter-variable
  filter. Patterns without letter variables become a single automaton.
  Letter variables are tracked by a filter that builds its states as the
  search reaches them. The tests compare it with a separate brute-force
  matcher on random patterns.
- `frontend/src/services/tea.js`: the cookie and URL parameters.

[features]: https://web.archive.org/web/20150829073347/http://www.crosswordman.com/tea.html
