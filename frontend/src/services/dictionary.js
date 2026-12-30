/** Which dictionary to search: the one in the URL, a saved choice, or the default. */

export const DEFAULT_DICTIONARY = '12dicts';

const KEY = 'wordsninja-dictionary';

// Choices saved while Wikipedia was the default are dropped, so that everyone
// starts from the new default. (They were also saved without being chosen.)
const OLD_KEY = 'nutrimatic-dictionary';
localStorage.removeItem(OLD_KEY);

export const getSavedDictionary = () => localStorage.getItem(KEY) || DEFAULT_DICTIONARY;

export const saveDictionary = (dict) => localStorage.setItem(KEY, dict);

/** The dictionary the page's URL asks for, or else the saved one. */
export const getPageDictionary = () =>
  new URLSearchParams(window.location.search).get('dict') || getSavedDictionary();
