import { expect, it } from 'vitest';
import { createEnvironmentParser } from './utils';
import { editImport, parseAssignments, importMappings } from './environment-import';
it('previews literal text, skips conflicts and never expands substitutions', () => {
  const rows = parseAssignments(
    "export A=x=y # hello\r\nB=''\nTOKEN='a\nb'\nC=$HOME\nD=foo\nE=bar\nF=a\nf=b",
    ['d=${OTHER}'],
    ['e'],
  );
  expect(rows.map((r) => r.choice)).toEqual(['Variable', 'Variable', 'Secret', 'Skip', 'Skip', 'Skip', 'Skip', 'Skip']);
  expect(rows.slice(0, 4).map((r) => r.value)).toEqual(['x=y', '', 'a\nb', '$HOME']);
  expect(importMappings(['A=${OTHER}', 'B'], [{ name: 'a', secret: false, value: 'new' }])).toEqual(['B', 'a']);
});
it('does not echo invalid assignments', () => {
  expect(() => parseAssignments("A=ok\nB='sentinel", [], [])).toThrow(/^Unclosed quote on line 2\.$/);
});
it('recognizes comments only after whitespace', () => {
  expect(parseAssignments('EMPTY= # comment\nA=#literal\nB=text # comment', [], []).map((row) => row.value)).toEqual([
    '',
    '#literal',
    'text',
  ]);
});

it('keeps replaced mappings in the draft and removes cancelled keys from the import', () => {
  const previous = ['PORT=80', 'OLD=true'];
  const entries = [
    { name: 'PORT', value: '8000', secret: false },
    { name: 'TOKEN', value: 'sensitive', secret: true },
  ];
  const staged = { entries, mappings: importMappings(previous, entries) };
  const edited = editImport(previous, staged, ['NEW=true', 'PORT', 'TOKEN']);
  expect(edited.manual).toEqual(['PORT=80', 'NEW=true']);
  expect(edited.pending).toEqual({ entries, mappings: ['NEW=true', 'PORT', 'TOKEN'] });
  const removed = editImport(edited.manual, edited.pending!, ['NEW=true', 'PORT']);
  expect(removed.pending?.entries).toEqual([entries[0]]);
  expect(editImport(removed.manual, removed.pending!, ['NEW=true', 'PORT=81'])).toEqual({
    pending: null,
    manual: ['NEW=true', 'PORT=81'],
  });
});

it('matches bare names without case and requires exact syntax in interpolated values', () => {
  const parse = createEnvironmentParser(['PORT', 'HOST'], 'deployment', true);
  expect(parse('port').references).toEqual([{ name: 'PORT', startColumn: 1, length: 4 }]);
  expect(parse('PORT=${PORT}').references).toEqual([{ name: 'PORT', startColumn: 6, length: 7 }]);
  expect(parse('PORT={PORT}').references).toEqual([]);
  expect(parse('MODE=prod').references).toEqual([]);
  expect(parse('URL=${HOST}:${PORT}').references).toEqual([
    { name: 'HOST', startColumn: 5, length: 7 },
    { name: 'PORT', startColumn: 13, length: 7 },
  ]);
  for (const line of ['X=${port}', 'X=${ PORT }', 'X=${', 'X=${}', 'X=${HOST']) {
    expect(parse(line).error).toBeTruthy();
  }
  expect(createEnvironmentParser([], 'deployment', false)('PORT').error).toBeNull();
});
