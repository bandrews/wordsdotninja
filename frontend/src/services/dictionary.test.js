const load = () => {
  jest.resetModules();
  return require('./dictionary');
};

beforeEach(() => {
  localStorage.clear();
  window.history.replaceState({}, '', '/');
});

test('new visitors get 12dicts', () => {
  expect(load().getPageDictionary()).toBe('12dicts');
});

test('everyone who had the old default is moved to 12dicts', () => {
  localStorage.setItem('nutrimatic-dictionary', 'wikipedia');
  expect(load().getPageDictionary()).toBe('12dicts');
  expect(localStorage.getItem('nutrimatic-dictionary')).toBeNull();
});

test('choosing Wikipedia is remembered', () => {
  load().saveDictionary('wikipedia');
  expect(load().getPageDictionary()).toBe('wikipedia');
});

test('a link decides its own dictionary without saving it', () => {
  window.history.replaceState({}, '', '/?q=cat&dict=wikipedia');
  const { getPageDictionary, getSavedDictionary } = load();
  expect(getPageDictionary()).toBe('wikipedia');
  expect(getSavedDictionary()).toBe('12dicts');
});
