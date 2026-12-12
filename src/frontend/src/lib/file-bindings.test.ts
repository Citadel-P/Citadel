import { bindingReview, fileReferences } from './file-bindings';

const source = { bindingId: 'id', scope: 'Stack', kind: 'Secret', secretRef: 'opaque', name: 'TOKEN' };
const lookup = [{ id: 'id', name: 'TOKEN', binding: source }];

it('distinguishes assignments, exact local case, self references, comments, escapes and native defaults', () => {
  const text = [
    '# ${TOKEN}',
    'HOST=${HOST}',
    'A="${HOST}:${host} # ${TOKEN}" # ${ignored}',
    "B='${TOKEN}'",
    'C=$${TOKEN}',
    'D=${X:-${TOKEN}}',
    'E=$TOKEN',
    'TOKEN=${token}',
    'F=${TOKEN}',
    'G="${HOST}\n${HOST}"',
    'EMPTY= # ${IGNORED}',
  ].join('\r\n');
  expect(fileReferences(text, true).rows).toEqual([
    { name: 'HOST', local: false, lines: [2], destinations: ['HOST'] },
    { name: 'HOST', local: true, lines: [3, 10, 11], destinations: ['A', 'G'] },
    { name: 'host', local: false, lines: [3], destinations: ['A'] },
    { name: 'TOKEN', local: false, lines: [3], destinations: ['A'] },
    { name: 'token', local: false, lines: [8], destinations: ['TOKEN'] },
    { name: 'TOKEN', local: true, lines: [9], destinations: ['F'] },
  ]);
});

it('skips multiline native defaults and resumes on the closing line', () => {
  const text = ['LABEL="${FALLBACK:-', '${TOKEN}', '}${VISIBLE}"', 'NEXT=${TOKEN}'].join('\r\n');
  expect(fileReferences(text, true).rows).toEqual([
    { name: 'VISIBLE', local: false, lines: [3], destinations: ['LABEL'] },
    { name: 'TOKEN', local: false, lines: [4], destinations: ['NEXT'] },
  ]);
  expect(fileReferences(text, false).rows.map(({ name, lines }) => [name, lines])).toEqual([
    ['VISIBLE', [3]],
    ['TOKEN', [4]],
  ]);
  expect(fileReferences('A=${OPEN\nB=${TOKEN}', true).rows[0].destinations).toEqual(['B']);
});

it('requires review without offering a revoked secret or a fallback', () => {
  const saved = { ...source, destinations: ['PASS'] };
  const review = bindingReview(fileReferences('PASS=${TOKEN}', true), [{ id: 'id', name: 'TOKEN' }], [saved], true);
  expect(review.rows[0]).toMatchObject({ stale: true, linked: false, proposed: undefined });
  expect(review.items).toEqual(['PASS']);
  expect(review.detail('TOKEN', 1, true)).toBe('Review source');
});

it('matches only eligible sources, notices a different secret and never links by name alone', () => {
  const refs = fileReferences('PASS=${token}', true);
  const link = { ...source, name: 'token', destinations: ['PASS'] };
  expect(bindingReview(refs, lookup, [], true).rows[0]).toMatchObject({ linked: false, proposed: link });
  expect(bindingReview(refs, lookup, [link], true).rows[0].linked).toBe(true);
  expect(bindingReview(refs, lookup, [{ ...link, secretRef: 'new' }], true).rows[0].stale).toBe(true);
  expect(bindingReview(refs, lookup, [link], false).rows[0]).toMatchObject({ blocked: true, stale: true });
  expect(bindingReview(refs, [], [link], true).rows[0].stale).toBe(true);
});

it('shows occurrences inside configuration comments and strings without offering secrets', () => {
  const refs = fileReferences('# ${TOKEN}\n"${TOKEN}" $${TOKEN}', false);
  const { rows, items } = bindingReview(refs, lookup, [], false);
  expect(items).toEqual([]);
  expect(rows[0]).toMatchObject({ lines: [1, 2], blocked: true, proposed: undefined });
});
