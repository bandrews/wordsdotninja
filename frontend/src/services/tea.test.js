import {
  TEA_DEFAULTS,
  readTeaCookie,
  writeTeaCookie,
  teaToParams,
  teaFromParams,
  setTeaParams,
  teaSearchLink,
  initialTea,
} from './tea';

const visit = (path) => window.history.replaceState({}, '', path);

beforeEach(() => {
  writeTeaCookie(null);
  visit('/');
});

describe('cookie', () => {
  test('is absent until TEA is turned on, and gone when turned off', () => {
    expect(readTeaCookie()).toBeNull();
    writeTeaCookie(TEA_DEFAULTS);
    expect(document.cookie).toContain('wordsninja-tea=');
    expect(readTeaCookie()).toEqual(TEA_DEFAULTS);
    writeTeaCookie(null);
    expect(document.cookie).not.toContain('wordsninja-tea');
    expect(readTeaCookie()).toBeNull();
  });

  test('remembers options, but not the lengths of one search', () => {
    const options = {
      ...TEA_DEFAULTS, macroAt: '[scotland]; a=b', exclusive: false, phrases: false, shortest: 5, longest: 8,
    };
    writeTeaCookie(options);
    expect(readTeaCookie()).toEqual({ ...options, shortest: 1, longest: 31 });
  });

  test('is not confused by other cookies or a damaged value', () => {
    document.cookie = 'other=wordsninja-tea=1';
    expect(readTeaCookie()).toBeNull();
    document.cookie = 'wordsninja-tea=%7Bnope';
    expect(readTeaCookie()).toEqual(TEA_DEFAULTS);
    document.cookie = `wordsninja-tea=${encodeURIComponent('{"macroAt":7,"phrases":false,"extra":1}')}`;
    expect(readTeaCookie()).toEqual({ ...TEA_DEFAULTS, phrases: false });
  });
});

describe('parameters', () => {
  test('standard syntax adds none', () => {
    expect(teaToParams(null)).toEqual({});
    expect(teaFromParams(new URLSearchParams('q=<cat>&dict=wikipedia'))).toBeNull();
  });

  test('only options that differ from the defaults are spelled out', () => {
    expect(teaToParams(TEA_DEFAULTS)).toEqual({ syntax: 'tea' });
    expect(teaToParams({ ...TEA_DEFAULTS, phrases: false, longest: 8 }))
      .toEqual({ syntax: 'tea', phrases: 'false', max_length: '8' });
  });

  test('survive a round trip through a URL', () => {
    const options = {
      macroAt: '[a&b]', macroHash: '#=+', exclusive: false, phrases: false, shortest: 3, longest: 9,
    };
    const url = new URL('http://localhost/?q=x');
    setTeaParams(url.searchParams, options);
    expect(teaFromParams(new URL(url.href).searchParams)).toEqual(options);
    // Going back to the standard syntax leaves nothing behind.
    setTeaParams(url.searchParams, null);
    expect(url.search).toBe('?q=x');
  });

  test('nonsense lengths fall back to no limit', () => {
    const params = new URLSearchParams('syntax=tea&min_length=abc&max_length=900');
    expect(teaFromParams(params)).toEqual(TEA_DEFAULTS);
  });

  test('links keep characters that are special in URLs', () => {
    const link = teaSearchLink(';aefgiln & !*ing | #@+', '12dicts');
    const params = new URL(link, 'http://localhost').searchParams;
    expect(params.get('q')).toBe(';aefgiln & !*ing | #@+');
    expect(params.get('dict')).toBe('12dicts');
    expect(teaFromParams(params)).toEqual(TEA_DEFAULTS);
  });
});

describe('initial syntax', () => {
  test('follows the preference when there is no search', () => {
    expect(initialTea(null)).toBeNull();
    expect(initialTea(TEA_DEFAULTS)).toBe(TEA_DEFAULTS);
  });

  test('follows the link, not the preference, when there is one', () => {
    visit('/?q=%3Clisten%3E');
    expect(initialTea(TEA_DEFAULTS)).toBeNull();
    visit('/?q=%3Blisten&syntax=tea&min_length=4');
    expect(initialTea(null)).toEqual({ ...TEA_DEFAULTS, shortest: 4 });
  });
});
