import { expect, it } from 'vitest';
import { parseAssignments, importMappings } from './environment-import';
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
