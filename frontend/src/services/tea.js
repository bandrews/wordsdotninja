/**
 * TEA pattern syntax: its options, and how they travel. The patterns
 * themselves are parsed by the Rust backend; see docs/tea-syntax.md.
 *
 * - The preference for TEA syntax lives in a cookie. No cookie means the
 *   standard syntax, so nothing is stored unless TEA is turned on.
 * - A search carries its own syntax in the page URL (and in the API request,
 *   which uses the same parameters), so a shared link means the same thing to
 *   everyone whatever their preference. No `syntax` means the standard one.
 */

const COOKIE = 'wordsninja-tea';
const COOKIE_MAX_AGE = 60 * 60 * 24 * 365;

/** Answers have 1 to 31 letters in TEA; at the maximum there is no limit. */
export const MIN_LENGTH = 1;
export const MAX_LENGTH = 31;

export const TEA_DEFAULTS = {
  macroAt: '[aeiou]',
  macroHash: '[^aeiou]',
  // Different letter variables stand for different letters.
  exclusive: true,
  // Include answers of more than one word.
  phrases: true,
  shortest: MIN_LENGTH,
  longest: MAX_LENGTH,
};

/** Options remembered in the cookie. Lengths belong to a single search. */
const REMEMBERED = ['macroAt', 'macroHash', 'exclusive', 'phrases'];

/** Option name to query parameter. */
const PARAMS = {
  macroAt: 'macro_at',
  macroHash: 'macro_hash',
  exclusive: 'exclusive',
  phrases: 'phrases',
  shortest: 'min_length',
  longest: 'max_length',
};

/** Keep the known options whose values are usable; default the rest. */
const sanitise = (raw) => {
  const options = { ...TEA_DEFAULTS };
  for (const key of Object.keys(TEA_DEFAULTS)) {
    const value = raw?.[key];
    if (typeof value !== typeof TEA_DEFAULTS[key]) continue;
    if (typeof value === 'number' && !(value >= MIN_LENGTH && value <= MAX_LENGTH)) continue;
    options[key] = value;
  }
  return options;
};

/** The remembered options, or null if TEA syntax isn't turned on. */
export const readTeaCookie = () => {
  const entry = document.cookie.split('; ').find((c) => c.startsWith(`${COOKIE}=`));
  if (!entry) return null;
  try {
    return sanitise(JSON.parse(decodeURIComponent(entry.slice(COOKIE.length + 1))));
  } catch {
    return { ...TEA_DEFAULTS };
  }
};

/** Remember the options, or (given null) turn TEA off and forget them. */
export const writeTeaCookie = (options) => {
  const secure = window.location.protocol === 'https:' ? '; Secure' : '';
  const attributes = `; Path=/; SameSite=Lax${secure}`;
  if (!options) {
    document.cookie = `${COOKIE}=; Max-Age=0${attributes}`;
    return;
  }
  const changed = REMEMBERED.filter((key) => options[key] !== TEA_DEFAULTS[key]);
  const value = Object.fromEntries(changed.map((key) => [key, options[key]]));
  document.cookie = `${COOKIE}=${encodeURIComponent(JSON.stringify(value))}; Max-Age=${COOKIE_MAX_AGE}${attributes}`;
};

/** Query parameters for a search; empty for the standard syntax (null). */
export const teaToParams = (options) => {
  if (!options) return {};
  const params = { syntax: 'tea' };
  for (const [key, name] of Object.entries(PARAMS)) {
    if (options[key] !== TEA_DEFAULTS[key]) params[name] = String(options[key]);
  }
  return params;
};

/** The reverse: options from a page URL's parameters, or null. */
export const teaFromParams = (searchParams) => {
  if (searchParams.get('syntax') !== 'tea') return null;
  const raw = {};
  for (const [key, name] of Object.entries(PARAMS)) {
    const text = searchParams.get(name);
    if (text === null) continue;
    if (typeof TEA_DEFAULTS[key] === 'number') raw[key] = parseInt(text, 10);
    else if (typeof TEA_DEFAULTS[key] === 'boolean') raw[key] = text !== 'false';
    else raw[key] = text;
  }
  return sanitise(raw);
};

/** Put a search's syntax into a page URL, replacing what was there. */
export const setTeaParams = (searchParams, options) => {
  ['syntax', ...Object.values(PARAMS)].forEach((name) => searchParams.delete(name));
  Object.entries(teaToParams(options)).forEach(([name, value]) => searchParams.set(name, value));
};

/** A link that runs `pattern` as a TEA pattern in the given dictionary. */
export const teaSearchLink = (pattern, dict) =>
  `/?${new URLSearchParams({ q: pattern, dict, ...teaToParams(TEA_DEFAULTS) })}`;

/**
 * The syntax the page should start in: that of the search in the URL if
 * there is one, otherwise the user's preference.
 */
export const initialTea = (preference) => {
  const params = new URLSearchParams(window.location.search);
  return params.get('q')?.trim() ? teaFromParams(params) : preference;
};
