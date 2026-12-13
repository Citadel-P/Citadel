import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import test from 'node:test';

async function validate(text, page = 'index.mdx') {
  const directory = await mkdtemp(path.join(os.tmpdir(), 'citadel-links-'));
  try {
    const root = path.join(directory, 'content/docs');
    const file = path.join(root, page);
    await mkdir(path.dirname(file), { recursive: true });
    await mkdir(path.join(directory, 'public/screenshots'), { recursive: true });
    await writeFile(path.join(directory, 'public/screenshots/example.png'), '');
    await writeFile(file, text);
    return spawnSync(process.execPath, ['scripts/validate-links.mjs', root], {
      encoding: 'utf8',
    });
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
}

test('screenshots must resolve from the Markdown file on GitHub and in the docs build', async () => {
  for (const [page, prefix] of [
    ['guides/example.md', '../../../'],
    ['resources/stacks/example.mdx', '../../../../'],
  ]) {
    const result = await validate(`![Example](${prefix}public/screenshots/example.png)`, page);
    assert.equal(result.status, 0, result.stderr);
  }
  for (const target of [
    '/screenshots/example.png',
    '../../public/screenshots/example.png',
    '../../../public/screenshots/missing.png',
  ]) {
    const result = await validate(`![Example](${target})`, 'guides/example.md');
    assert.equal(result.status, 1, target);
    assert.match(result.stderr, /screenshot/);
  }
});

test('MDX navigation cards cannot point at missing pages', async () => {
  const result = await validate('<Card href="/missing" />');
  assert.equal(result.status, 1);
  assert.match(result.stderr, /missing internal page/);
});

test('headings inside example code are not valid navigation anchors', async () => {
  const result = await validate('[Example](#example)\n\n```md\n## Example\n```');
  assert.equal(result.status, 1);
  assert.match(result.stderr, /missing heading/);
});

test('examples do not create false broken links and real duplicate headings resolve', async () => {
  const result = await validate(
    '## Start\n## Start\n[Second](#start-1)\n<Card href="/#start" />\n' +
    '```md\n[Example](/missing)\n```',
  );
  assert.equal(result.status, 0, result.stderr);
});

test('links can target explicit tab IDs outside example code', async () => {
  const result = await validate('[Manual](#manual)\n<Tab id="manual" keepMounted>\n</Tab>');
  assert.equal(result.status, 0, result.stderr);
  const example = await validate('[Manual](#manual)\n```mdx\n<Tab id="manual" />\n```');
  assert.equal(example.status, 1);
});

test('nested Markdown links are reported as malformed', async () => {
  const result = await validate('[[Start](/)](/)');
  assert.equal(result.status, 1);
  assert.match(result.stderr, /malformed nested Markdown link/);
});
