import { readdirSync, readFileSync, realpathSync } from 'node:fs';
import path from 'node:path';
import GithubSlugger from 'github-slugger';
import { toString } from 'mdast-util-to-string';
import remarkGfm from 'remark-gfm';
import remarkParse from 'remark-parse';
import { unified } from 'unified';
import { visit } from 'unist-util-visit';

const markdown = unified().use(remarkParse).use(remarkGfm);
const pages = new Map();
const root = realpathSync('..');
const errors = [];

// Repository links point to files and GitHub headings, independent of site routes.
function page(file) {
  if (pages.has(file)) return pages.get(file);
  const tree = markdown.parse(readFileSync(file, 'utf8'));
  const slugger = new GithubSlugger();
  const headings = new Set();
  const links = [];
  const definitions = new Map();
  visit(tree, 'definition', node => {
    if (!definitions.has(node.identifier)) definitions.set(node.identifier, node.url);
  });
  visit(tree, node => {
    if (node.type === 'heading') headings.add(slugger.slug(toString(node)));
    if (['link', 'image', 'linkReference', 'imageReference'].includes(node.type)) {
      links.push({
        url: node.url ?? definitions.get(node.identifier),
        line: node.position.start.line,
        image: node.type.startsWith('image'),
      });
    }
  });
  pages.set(file, { headings, links });
  return pages.get(file);
}

function checkLinks(file) {
  const targets = new Set();
  for (const { url, line, image } of page(file).links) {
    if (/^(?:[a-z][a-z\d+.-]*:|\/\/)/i.test(url)) continue;
    const source = `${path.relative(root, file)}:${line}`;
    const [href, fragment] = url.split('#', 2);
    let target, anchor;
    try {
      const name = decodeURIComponent(href.split('?')[0]);
      anchor = decodeURIComponent(fragment ?? '');
      const base = name.startsWith('/') ? root : path.dirname(file);
      target = name ? realpathSync(path.resolve(base, name.replace(/^\//, ''))) : file;
    } catch {
      errors.push(`${source}: missing or invalid target ${url}`);
      continue;
    }
    if (!target.startsWith(root + path.sep) && target !== root) {
      errors.push(`${source}: link outside repository ${url}`);
      continue;
    }
    if (!image) targets.add(target);
    if (anchor && /\.mdx?$/i.test(target) && !page(target).headings.has(anchor.toLowerCase())) {
      errors.push(`${source}: missing heading in ${url}`);
    }
  }
  return targets;
}

for (const section of ['specifications', 'decisions']) {
  const directory = path.join(root, 'docs', section);
  const index = path.join(directory, 'README.md');
  const entries = readdirSync(directory, { recursive: true, withFileTypes: true });
  if (!entries.some(entry => entry.isFile() && entry.parentPath === directory && entry.name === 'README.md')) {
    errors.push(`docs/${section}/README.md: missing index`);
    continue;
  }
  const indexed = checkLinks(index);
  for (const entry of entries) {
    if (!entry.isFile() || !/\.mdx?$/i.test(entry.name)) continue;
    const file = path.join(entry.parentPath, entry.name);
    if (file === index) continue;
    if (!indexed.has(file)) {
      errors.push(`docs/${section}/README.md: missing index entry for ${path.relative(directory, file)}`);
    }
    checkLinks(file);
  }
}

if (errors.length) {
  console.error(errors.join('\n'));
  process.exitCode = 1;
} else {
  console.log('Engineering specification and decision links and indexes passed.');
}
