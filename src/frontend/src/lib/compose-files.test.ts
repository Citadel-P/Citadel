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
