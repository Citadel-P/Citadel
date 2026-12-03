import { sortByName } from './utils';

it('orders by name, then node, without changing the source list', () => {
  const items = [
    { name: 'uploads', nodeHostname: null },
    { name: 'data', nodeHostname: 'node-b' },
    { name: 'data', nodeHostname: 'node-a' },
  ];
  expect(sortByName(items).map((item) => `${item.name}:${item.nodeHostname ?? ''}`)).toEqual([
    'data:node-a',
    'data:node-b',
    'uploads:',
  ]);
  expect(items[0].name).toBe('uploads');
});
