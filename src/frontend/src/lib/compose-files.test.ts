import { expect, it } from 'vitest';
import { composeVariables, fileReferences } from './compose-files';
it('distinguishes required files from optional env files and possible bind directories', () => {
  const refs = fileReferences(`services:
  app:
    env_file: [./.env, {path: overrides.env, required: false}, "\${NAME}.env"]
    configs: [app]
    volumes: ['./data:/data', 'cache:/cache']
configs:
  app:
    file: ./app.conf`);
  expect(refs.map((r) => [r.path, r.optional, r.dynamic])).toEqual([
    ['.env', false, false],
    ['overrides.env', true, false],
    ['${NAME}.env', false, true],
    ['app.conf', false, false],
    ['data', true, false],
  ]);
});

it('reports later project files and explicit bindings without reading masked files', () => {
  const env = [
    { path: '.env', content: 'TAG=first\nSIZE=small', project: true },
    { path: 'selected.env', content: 'TAG=second', project: true },
    { path: 'service.env', content: 'TAG=service-only', project: false },
  ];
  const text = 'image: app:${TAG}\ncommand: echo ${SIZE} $$LITERAL';
  expect(composeVariables(text, env, ['size']).sources).toMatchObject([
    { key: 'TAG', source: 'selected.env' },
    { key: 'SIZE', source: 'Bindings' },
  ]);
  expect(composeVariables(text, [...env, { path: 'hidden', project: true }], []).sources[0].source).toBe(
    'Checked on deploy',
  );
});

it('uses only verified project keys from SOPS and ignores encrypted metadata and service keys', () => {
  const project = {
    path: 'input.env',
    project: true,
    content: 'TAG=ENC[...]\nPUBLIC=visible\nsops_mac=ENC[...]',
  };
  const text = '${TAG} ${PUBLIC} ${sops_mac} ${SERVICE}';
  expect(composeVariables(text, [project], []).sources.every((s) => s.status === 'deferred')).toBe(true);
  const { sources, highlights, items } = composeVariables(
    text,
    [
      { ...project, sopsNames: ['TAG', 'PUBLIC'] },
      { path: 'api.env', project: false, sopsNames: ['SERVICE'] },
    ],
    ['BINDING', 'OTHER'],
  );
  expect(items).toEqual(['BINDING', 'OTHER', 'TAG', 'PUBLIC']);
  expect(sources.map((s) => s.status)).toEqual(['resolved', 'resolved', 'missing', 'missing']);
  expect(highlights).toHaveLength(2);
  expect(highlights.every((h) => h.sops)).toBe(true);
});

it('uses secret highlighting for approved SOPS project keys while respecting overrides and escapes', () => {
  const project = { path: 'demo.enc.env', project: true, sopsNames: ['MODE', 'MESSAGE', 'TOKEN'] };
  const override = { path: 'override.env', project: true, content: 'MESSAGE=public' };
  const binding = { name: 'TOKEN', bindingId: 'v', kind: 'Variable', scope: 'Stack' };
  const text = '${MODE:-development} ${MESSAGE} ${TOKEN} $$MODE ${MODE:+alternative}';
  const { highlights } = composeVariables(text, [project, override], [], [{ id: 'v', name: 'TOKEN', binding }]);
  expect(highlights.map((h) => [text.slice(h.startColumn - 1, h.endColumn - 1), !!h.sops, h.binding?.kind])).toEqual([
    ['MODE', true, undefined],
    ['${MESSAGE}', false, undefined],
    ['${TOKEN}', false, 'Variable'],
  ]);
  expect(composeVariables('${MODE}', [project, { path: 'unknown.env', project: true }], []).highlights).toEqual([]);
});

it('highlights nested SOPS references in Compose defaults and alternatives without highlighting escapes', () => {
  const text = '${A:-${B:-${TOKEN}}} ${A:+$TOKEN} ${B:-$${TOKEN}}';
  const project = { path: '.env', project: true, sopsNames: ['TOKEN'] };
  // Core does not request a scalar binding from an inner expression alone.
  const { sources, highlights, diagnostics } = composeVariables(text, [project], ['TOKEN']);
  expect(sources).toContainEqual(
    expect.objectContaining({ key: 'TOKEN', sops: true, status: 'resolved', lines: [1, 1] }),
  );
  expect(highlights.map((h) => [text.slice(h.startColumn - 1, h.endColumn - 1), h.sops])).toEqual([
    ['${TOKEN}', true],
    ['$TOKEN', true],
  ]);
  expect(diagnostics).toEqual([]);
});

it('only attributes exact names requested by braced expressions to Citadel', () => {
  const binding = { name: 'TAG', bindingId: 'v', scope: 'Stack', kind: 'Variable' };
  const env = { path: '.env', project: true, content: 'TAG=canary' };
  const check = (text: string, file: Omit<typeof env, 'content'> = env) =>
    composeVariables(text, [file], [], [{ id: 'v', name: 'TAG', binding }]);
  for (const text of ['image: app:$TAG', '$TAG $${TAG}', '$TAG ${tag}', '$TAG $$TAG']) {
    const result = check(text);
    expect(result.sources[0]).toMatchObject({ source: '.env', status: 'resolved' });
    expect(result.sources[0].hint).toContain('${TAG}');
    expect(result.highlights[0].binding).toBeUndefined();
  }
  expect(check('$TAG', { path: '.env', project: true }).sources[0].status).toBe('deferred');
  for (const text of ['${TAG}', '${TAG:-latest}', '$TAG ${TAG}', '${TAG:-latest} $TAG']) {
    expect(check(text).sources[0]).toMatchObject({ source: 'Bindings', binding });
  }
  expect(check('$TAG ${TAG}').highlights.map((h) => h.binding)).toEqual([binding, binding]);
});

it('requires previously managed bind files but leaves data directories optional', () => {
  const refs = fileReferences(
    "services: {web: {volumes: ['./data:/data', {type: bind, source: ./dir/../Caddyfile, target: /etc/caddy}]}}",
    [{ path: 'Caddyfile', kind: 'Config' }],
  );
  expect(refs.map((r) => [r.service, r.path, r.optional])).toEqual([
    ['web', 'data', true],
    ['web', 'Caddyfile', false],
  ]);
});

it('distinguishes defaults and optional expressions from missing inputs and skips escapes', () => {
  const { sources, diagnostics } = composeVariables(
    [
      'image: app:${TAG:-latest}',
      'command: echo ${USER:?required} $PORT ${TAG} ${OPT:+yes} $$IGNORE $${SKIP}',
      '# ${COMMENT}',
    ].join('\n'),
    [],
    [],
  );
  expect(sources.map(({ key, status }) => [key, status])).toEqual([
    ['TAG', 'missing'],
    ['USER', 'missing'],
    ['PORT', 'missing'],
    ['OPT', 'conditional'],
  ]);
  expect(diagnostics.map((d) => d.lineNumber)).toEqual([2, 2, 2]);
  expect(composeVariables('image: app:${TAG:-latest}', [], []).sources[0].status).toBe('default');
  expect(composeVariables('image: app:${TAG}', [{ path: '.env', project: true }], []).diagnostics).toEqual([]);
});

it('counts all Compose references, retaining the most actionable source and every line', () => {
  const { sources } = composeVariables(
    ['image: app:${TAG:-latest}', 'command: echo $TAG ${TAG:+suffix} $TAG $$TAG', '# $TAG', 'entrypoint: $TAG'].join(
      '\n',
    ),
    [],
    [],
  );
  expect(sources).toMatchObject([{ key: 'TAG', status: 'missing', lines: [1, 2, 2, 2, 4] }]);
});

it('highlights resolved names inside defaults without coloring the fallback or an adjacent reference', () => {
  const port = { name: 'COUNTER_PORT', bindingId: 'v', scope: 'Stack', kind: 'Variable' };
  const secret = { name: 'connection_string', bindingId: 's', scope: 'Stack', kind: 'Secret' };
  const text = '127.0.0.1:${COUNTER_PORT:-18405}${connection_string}:8000 ${HOST-localhost} ${OTHER:-x}';
  const { highlights, diagnostics } = composeVariables(
    text,
    [{ path: '.env', project: true, content: 'HOST=example' }],
    [],
    [port, secret].map((binding) => ({ id: binding.bindingId, name: binding.name, binding })),
  );
  expect(
    highlights.map(({ startColumn, endColumn, binding }) => [text.slice(startColumn - 1, endColumn - 1), binding]),
  ).toEqual([
    ['COUNTER_PORT', port],
    ['${connection_string}', secret],
    ['HOST', undefined],
  ]);
  expect(diagnostics).toEqual([]);
});

it('highlights only resolved references and skips alternatives, escapes and unknown sources', () => {
  const variable = { name: 'TAG', bindingId: 'v', scope: 'Stack', kind: 'Variable' };
  const secret = { name: 'KEY', bindingId: 's', scope: 'Global', kind: 'Secret' };
  const text = [
    'image: app:${TAG:-latest}-$TAG-${TAG}${TAG:+suffix}',
    'command: echo ${KEY} ${KEY:?required} $PORT $$KEY $${TAG} $UNKNOWN',
    '# comment: ${KEY}',
  ];
  const { highlights, diagnostics } = composeVariables(
    text.join('\n'),
    [{ path: '.env', project: true, content: 'TAG=other\nPORT=8080' }],
    [],
    [variable, secret].map((binding) => ({ id: binding.bindingId, name: binding.name, binding })),
  );
  expect(
    highlights.map(({ lineNumber, startColumn, endColumn, binding }) => [
      text[lineNumber - 1].slice(startColumn - 1, endColumn - 1),
      binding?.kind,
    ]),
  ).toEqual([
    ['TAG', 'Variable'],
    ['$TAG', 'Variable'],
    ['${TAG}', 'Variable'],
    ['${KEY}', 'Secret'],
    ['KEY', 'Secret'],
    ['$PORT', undefined],
  ]);
  expect(diagnostics).toHaveLength(1);
  expect(diagnostics[0].message).toContain('UNKNOWN');
  expect(composeVariables('image: app:$TAG', [{ path: '.env', project: true }], []).highlights).toEqual([]);
});
