import { readdir, readFile, stat } from 'node:fs/promises';
import path from 'node:path';

const contentRoot = path.resolve(process.argv[2] ?? 'content/docs');
const screenshots = path.resolve(contentRoot, '../../public/screenshots');
const pages = new Map();
const errors = [];

for (const file of await walk(contentRoot)) {
  if (!/\.mdx?$/.test(file)) continue;
  const relative = path.relative(contentRoot, file).replaceAll('\\', '/');
  const route = relative
    .replace(/\.(?:md|mdx)$/, '')
    .replace(/(^|\/)index$/, '$1')
    .replace(/\/$/, '');
  const text = withoutCodeBlocks(await readFile(file, 'utf8'));
  pages.set(`/${route}`, {
    relative,
    anchors: pageAnchors(text),
  });
}

for (const [route, page] of pages) {
  const file = path.join(contentRoot, page.relative);
  const text = withoutCodeBlocks(await readFile(file, 'utf8'));
  if (/\[\[[^\]]+\]\([^)]+\)\]\(/.test(text)) {
    errors.push(`${page.relative}: malformed nested Markdown link`);
  }
  const links = [
    ...text.matchAll(/\[[^\]]*\]\(([^)]+)\)/g),
    ...text.matchAll(/\bhref\s*=\s*["']([^"']+)["']/g),
  ];
  for (const match of links) {
    const target = match[1].trim().replace(/^<|>$/g, '');
    if (/^(?:https?:|mailto:)/i.test(target)) continue;
    if (/(^|[\\/])screenshots[\\/]/.test(target)) {
      // GitHub resolves a leading slash from the repository root, while
      // Fumadocs resolves it from public/. Relative paths work in both.
      const image = path.resolve(path.dirname(file), target);
      if (path.isAbsolute(target) || target.includes('\\') || !image.startsWith(screenshots + path.sep)) {
        errors.push(`${page.relative}: use a file-relative path to public/screenshots for ${target}`);
      } else if (!(await stat(image).catch(() => undefined))?.isFile()) {
        errors.push(`${page.relative}: missing screenshot ${target}`);
      }
      continue;
    }
    if (target.startsWith('#')) {
      validateAnchor(page, route, target.slice(1));
      continue;
    }
    if (!target.startsWith('/') || target.startsWith('//')) continue;
    const [targetRouteRaw, anchor] = target.split('#', 2);
    const targetRoute = targetRouteRaw.replace(/\/$/, '') || '/';
    const destination = pages.get(targetRoute);
    if (!destination) {
      errors.push(`${page.relative}: missing internal page ${targetRoute}`);
      continue;
    }
    if (anchor) validateAnchor(destination, targetRoute, anchor, page.relative);
  }
}

// Redirects are exported separately from the content tree. Validate their
// canonical destinations, including sections split across resource pages.
if (!process.argv[2]) {
  const redirects = JSON.parse(await readFile('redirects.json', 'utf8'));
  for (const [legacy, rule] of Object.entries(redirects)) {
    if (pages.has(legacy)) errors.push(`Redirect shadows an existing page: ${legacy}`);
    for (const target of [rule.to, ...Object.values(rule.anchors ?? {})]) {
      const [route, anchor] = target.split('#', 2);
      const destination = pages.get(route);
      if (!destination) errors.push(`${legacy}: missing redirect destination ${target}`);
      else if (anchor) validateAnchor(destination, route, anchor, legacy);
    }
  }
}

if (errors.length > 0) {
  console.error(errors.join('\n'));
  process.exitCode = 1;
} else {
  console.log(`Documentation link validation passed for ${pages.size} pages.`);
}

function withoutCodeBlocks(text) {
  let fence;
  return text.split('\n').map((line) => {
    const marker = line.match(/^ {0,3}(`{3,}|~{3,})/);
    if (!fence && marker) {
      fence = marker[1];
      return '';
    }
    if (fence) {
      if (marker && marker[1][0] === fence[0] && marker[1].length >= fence.length) {
        fence = undefined;
      }
      return '';
    }
    return line;
  }).join('\n');
}

function validateAnchor(page, route, anchor, source = page.relative) {
  if (!page.anchors.has(anchor.toLowerCase())) {
    errors.push(`${source}: missing heading #${anchor} on ${route}`);
  }
}

function pageAnchors(text) {
  const seen = new Map();
  const anchors = new Set();
  for (const match of text.matchAll(/^[ \t]*<Tab\s+[^>]*?\bid=["']([^"']+)["']/gm)) {
    anchors.add(match[1]);
  }
  for (const match of text.matchAll(/^#{2,6}\s+(.+)$/gm)) {
    const base = match[1]
      .replace(/<[^>]+>/g, '')
      .replace(/[`*_~]/g, '')
      .toLowerCase()
      .replace(/[^\p{L}\p{N}\s-]/gu, '')
      .trim()
      .replace(/\s+/g, '-');
    const count = seen.get(base) ?? 0;
    seen.set(base, count + 1);
    anchors.add(count === 0 ? base : `${base}-${count}`);
  }
  return anchors;
}

async function walk(directory) {
  const files = [];
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const item = path.join(directory, entry.name);
    if (entry.isDirectory()) files.push(...(await walk(item)));
    else files.push(item);
  }
  return files;
}
