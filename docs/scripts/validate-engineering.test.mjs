import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';

async function validate(t, files) {
  const root = await mkdtemp(path.join(os.tmpdir(), 'citadel-engineering-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  for (const [name, text] of Object.entries(files)) {
    const file = path.join(root, name);
    await mkdir(path.dirname(file), { recursive: true });
    await writeFile(file, text);
  }
  return spawnSync(process.execPath, [path.resolve('scripts/validate-engineering.mjs')], {
    cwd: path.join(root, 'docs'),
    encoding: 'utf8',
  });
}

test('engineering indexes and evidence links resolve across the repository', async t => {
  const result = await validate(t, {
    'docs/specifications/README.md': '| Topic |\n| --- |\n| [Apply](./apply.md#retry-1) |',
    'docs/specifications/apply.md': [
      '# Apply', '## Retry', '## Retry', '[Top](#apply)', '[Source](../../src/apply.rs#L1)',
      '[Decision](../decisions/0001.md#why-retry)', '[Directory](/src/)', '[External](https://example.org)',
      '`[inline](missing.md)`', '```md', '[example](missing.md)', '```',
    ].join('\n'),
    'docs/decisions/README.md': '[First][record]\n\n[record]: 0001.md',
    'docs/decisions/0001.md': '## Why *retry*?',
    'src/apply.rs': '',
  });
  assert.equal(result.status, 0, result.stderr);
});

test('reports missing files, headings and unindexed pages together', async t => {
  const result = await validate(t, {
    'docs/specifications/README.md': '`[Apply](apply.md)`',
    'docs/specifications/apply.md': '[Source](../../src/gone.rs)\n[Decision](../decisions/0001.md#removed)',
    'docs/decisions/README.md': '[Missing](0002.md)',
    'docs/decisions/0001.md': '# Decision\n\n```md\n## Removed\n```',
  });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /missing index entry for apply.md/);
  assert.match(result.stderr, /missing index entry for 0001.md/);
  assert.match(result.stderr, /apply.md:1: missing or invalid target .*gone.rs/);
  assert.match(result.stderr, /apply.md:2: missing heading .*#removed/);
  assert.match(result.stderr, /README.md:1: missing or invalid target 0002.md/);
});
