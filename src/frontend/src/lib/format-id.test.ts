import { formatId } from './utils';

it.each([
  ['nginx@sha256:65645c7bb6a0661892a8', '65645c7bb6a0'],
  ['registry.example.com:5000/web@sha256:abcdef0123456789', 'abcdef012345'],
  ['sha256:65645c7bb6a0661892a8', '65645c7bb6a0'],
  ['1f2e3d4c5b6a79887766', '1f2e3d4c5b6a'],
])('shortens %s to its identifier', (id, expected) => {
  expect(formatId(id)).toBe(expected);
});
