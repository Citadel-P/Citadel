import { bindingReview, fileReferences, fileForSave } from './file-bindings';
import { DiagnosticSeverity } from './monaco/diagnostics';

const source = { bindingId: 'id', scope: 'Stack', kind: 'Secret', secretRef: 'opaque', name: 'TOKEN' };
const lookup = [{ id: 'id', name: 'TOKEN', binding: source }];

function references(text: string, environment: boolean) {
  return bindingReview(fileReferences(text, environment), [], [], environment).rows.map(
    ({ name, local, lines, destinations }) => ({ name, local, lines, destinations }),
  );
}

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
  expect(references(text, true)).toEqual([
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
  expect(references(text, true)).toEqual([
    { name: 'VISIBLE', local: false, lines: [3], destinations: ['LABEL'] },
    { name: 'TOKEN', local: false, lines: [4], destinations: ['NEXT'] },
  ]);
  expect(references(text, false).map(({ name, lines }) => [name, lines])).toEqual([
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
  const { rows, items, diagnostics } = bindingReview(refs, lookup, [], false);
  expect(items).toEqual([]);
  expect(rows[0]).toMatchObject({ lines: [1, 2], blocked: true, proposed: undefined });
  expect(diagnostics).toHaveLength(2);
  expect(diagnostics[0].message).toContain('service-only environment file');
});

it('marks only eligible unlinked env references at their exact columns', () => {
  const refs = fileReferences(
    [
      '  export PASS = "${token}\r\n  ${token}" # ${token}',
      'KEY=${token}',
      'token=local',
      'LOCAL=${token}',
      'SKIP=$${TOKEN} ${X:-${TOKEN}} ${UNKNOWN}',
      "SINGLE='${TOKEN}'",
    ].join('\r\n'),
    true,
  );
  const { diagnostics, rows } = bindingReview(refs, lookup, [], true);
  const warning = {
    severity: DiagnosticSeverity.Warning,
    message: expect.stringContaining('"token" is not linked. Choose “Link secret”'),
  };
  expect(diagnostics).toEqual([
    { ...warning, lineNumber: 1, startColumn: 18, endColumn: 26 },
    { ...warning, lineNumber: 2, startColumn: 3, endColumn: 11 },
    { ...warning, lineNumber: 3, startColumn: 5, endColumn: 13 },
  ]);
  expect(bindingReview(refs, lookup, [rows[0].proposed!], true).diagnostics).toEqual([]);
});

it('marks repeated config variables but skips escaped and nested expressions', () => {
  const variable = { name: 'HOST', scope: 'Stack', bindingId: 'host', kind: 'Variable' };
  const catalog = [{ id: 'host', name: 'HOST', binding: variable }];
  const refs = fileReferences('$${HOST} ${HOST}:${HOST} ${X:-${HOST}}', false);
  const { diagnostics } = bindingReview(refs, catalog, [], false);
  expect(diagnostics[0].message).toContain('“Link variable”');
  expect(diagnostics).toMatchObject([
    { lineNumber: 1, startColumn: 10, endColumn: 17, severity: DiagnosticSeverity.Warning },
    { lineNumber: 1, startColumn: 18, endColumn: 25, severity: DiagnosticSeverity.Warning },
  ]);
  expect(bindingReview(refs, catalog, [variable], false).diagnostics).toEqual([]);
});
it.each(['Environment', 'Config'])('prunes only removed %s links on save', (kind) => {
  const link =
    kind === 'Environment' ? { ...source, destinations: ['PASS'] } : { ...source, kind: 'Variable', secretRef: null };
  const draft = { kind, content: 'PASS=${TOKEN}', bindings: [link] };
  expect(fileForSave({ ...draft, content: 'PASS=' }).bindings).toEqual([]);
  const saved = fileForSave(draft);
  expect(saved.bindings).toEqual([link]);
  expect(fileForSave({ ...saved, bindings: [] }).bindings).toEqual([]);
  expect(fileForSave({ ...saved, content: 'OTHER=${TOKEN}' }).bindings).toEqual([link]);
});

it.each(['Stack', 'Deployment', 'SwarmService', 'Global'])(
  'labels only inherited sources in %s editor details',
  (scope) => {
    const binding = { ...source, scope };
    const label = scope === 'Global' ? 'Global secret' : 'Secret';
    const review = bindingReview(fileReferences('PASS=${TOKEN}', true), [{ ...lookup[0], binding }], [], true);
    expect(review.detail('TOKEN', 1)).toBe(label);
    expect(review.detail('TOKEN', 1, true)).toBe('Not linked · ' + label);
  },
);
