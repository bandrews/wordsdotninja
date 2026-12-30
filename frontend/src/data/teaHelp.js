// Help content for TEA pattern syntax (docs/tea-syntax.md has the details).

/** Quick reference tables, in the shape QuickReference.js expects. */
export const TEA_PATTERNS = [
  { pattern: '.l...r.n', desc: 'Template: . or ? is any letter', example: 'electron' },
  { pattern: '*gry', desc: '* is any number of letters', example: 'angry, hungry' },
  { pattern: 'q[^u]*', desc: 'Choice list, [^…] to exclude', example: 'qatar, qwerty' },
  { pattern: ';lobikes', desc: 'Anagram', example: 'obelisk' },
  { pattern: ';opqr*', desc: 'Anagram plus extra letters', example: 'propinquity' },
  { pattern: '*;aehirlp', desc: 'Template from these tiles', example: 'hailer, harelip' },
];

export const TEA_VARIABLES = [
  { pattern: '1221', desc: '0-9: the same letter each time', example: 'noon, deed' },
  { pattern: ';1122', desc: 'Variables in an anagram', example: 'noon, toot' },
  { pattern: '#@#', desc: '@ vowel, # consonant', example: 'cat, dog' },
  { pattern: '... .. ...', desc: 'Punctuation makes spaces exact', example: 'tug of war' },
];

export const TEA_COMBINING = [
  { pattern: 'a & b', desc: 'Both patterns', example: ';aeiou* & e*' },
  { pattern: 'a | b', desc: 'Either pattern', example: 'earth* | *earth' },
  { pattern: '!a', desc: 'Not this pattern', example: ';aefgiln & !*ing' },
  { pattern: '(…)', desc: 'Subpattern', example: 'p*(;kea)*t' },
];

/**
 * Every feature in TEA's own syntax table. `finds` are answers in the 12Dicts
 * dictionary.
 */
export const TEA_FEATURES = [
  { name: 'Template', pattern: '.l...r.n', finds: 'electron', note: '. and ? both stand for one letter' },
  { name: 'Choice list', pattern: '.e.[jklm].r.', finds: 'perjury, deplore', note: 'Start it with ^ to exclude letters' },
  { name: 'Wildcard', pattern: '.e.y.r*', finds: 'dehydrate', note: 'Any number of letters, including none' },
  { name: 'Anagram', pattern: ';lobikes', finds: 'obelisk' },
  { name: 'Anagram with a choice list', pattern: ';diners[ai]', finds: 'insider, sardine' },
  { name: 'Anagram with a wildcard', pattern: ';opqr*', finds: 'propinquity', note: 'All the letters, plus any others' },
  { name: 'Template and anagram', pattern: 'g......;tangier', finds: 'granite', note: 'The answer uses only the anagram’s letters' },
  { name: 'Scrabble® search', pattern: '*;aehirlp', finds: 'hailer, harelip', note: 'Unused letters are shown after the answer' },
  { name: 'Countdown-style search', pattern: '*;rexagdoni', finds: 'organdie', note: 'Set the shortest length to skip little words' },
  { name: 'Punctuation', pattern: '...-..-.....', finds: 'fly by night', note: 'See the limits below' },
  { name: 'Macros', pattern: '*@@@@@*', finds: 'queueing', note: '@ is a vowel and # a consonant until you change them' },
  { name: 'Subpattern', pattern: 'p*(;kea)*t', finds: 'parakeet', note: 'Any pattern can go inside the parentheses' },
  { name: 'Logic', pattern: ';aefgiln & !*ing', finds: 'finagle', note: '! binds tightest, then &, then |' },
  { name: 'Cryptogram', pattern: '.112.....12', finds: 'coordinator', note: 'Each digit is one letter throughout' },
  { name: 'Palindrome', pattern: '123454321', finds: 'rotavator' },
  { name: 'Isogram', pattern: ';1122334455', finds: 'arraigning, intestines' },
];

/** What can't be reproduced, most noticeable first. `Backquotes` mark patterns. */
export const TEA_LIMITS = [
  {
    title: 'Hyphens match any word break',
    text: 'The dictionaries were built with every punctuation mark turned into a space, so `-`, `,`, `:` and `/` all match a space. `...-..-.....` finds “fly by night”, but also “out of doors”.',
  },
  {
    title: 'Apostrophes can’t be checked',
    text: 'They were removed, so “don’t” is stored as “dont”. An apostrophe in a pattern is skipped: `...\'.` finds every four-letter word.',
  },
  {
    title: 'No capitals, accents or digits',
    text: 'Proper names can’t be told apart from other words. In the Wikipedia dictionary accented letters were turned into spaces, so “príncipe” is stored as “pr ncipe”. Entries containing digits are never found, because `0`-`9` are letter variables.',
  },
  {
    title: 'Fragments of phrases turn up',
    text: 'The Wikipedia dictionary holds stretches of text rather than headwords, so answers include runs such as “player in”. There are far fewer in the 12Dicts dictionary, and none if you turn off phrases.',
  },
  {
    title: 'Most frequent first',
    text: 'TEA lists the answers with the shortest anagram balance first. Here answers are always in order of frequency; set the shortest length to get at the long ones.',
  },
  {
    title: 'Searches can hit a limit',
    text: 'Each search has a budget of time, steps and memory. Patterns that start with `*` and rare letter-variable patterns can use it up on Wikipedia before finding everything. The heading above the results says when that happened. Turning off phrases makes a search go much further.',
  },
  {
    title: 'Letter variables inside parentheses',
    text: 'They work, but not together with `&`, `!` or a template;anagram in the same parentheses. Outside parentheses there is no restriction. Each pattern joined by `&` or `|` has its own variables.',
  },
  {
    title: 'Not included',
    text: 'TEA’s word lists, definitions, and its filters for proper names and hyphenated words.',
  },
];
