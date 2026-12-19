import { filterByNameAndId, filterByText } from './resource-search';

const rows = [
  { id: '00aabbccddeeff123', name: 'Production', description: null },
  { id: '42', name: null, description: 'Shared Runner' },
];

it('preserves the original list for empty searches and matches any part of an ID', () => {
  expect(filterByNameAndId(rows, '   ')).toBe(rows);
  expect(filterByNameAndId(rows, 'PROD')).toEqual([rows[0]]);
  expect(filterByNameAndId(rows, '00AABB')).toEqual([rows[0]]);
  expect(filterByNameAndId(rows, 'fF123')).toEqual([rows[0]]);
});

it('searches only explicitly selected fields and leaves meaningful spaces intact', () => {
  const search = (term: string) => filterByText(rows, term, (row) => [row.name, row.description]);
  expect(search(' runner')).toEqual([rows[1]]);
  expect(search('42')).toEqual([]);
  expect(search('null')).toEqual([]);
  expect(search('prod ')).toEqual([]);
});
