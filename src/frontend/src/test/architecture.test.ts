import { readdirSync, readFileSync } from 'node:fs';
import { dirname, relative, resolve } from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';

const root = resolve(process.cwd(), 'src');

function sources(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = resolve(directory, entry.name);
    if (entry.isDirectory()) return entry.name === 'test' ? [] : sources(path);
    return /\.(ts|tsx)$/.test(path) && !/\.(test|spec|d)\.tsx?$/.test(path) ? [path] : [];
  });
}

function imports(file: string, source: string): string[] {
  const dependencies: string[] = [];
  const visit = (node: ts.Node) => {
    const specifier =
      ts.isImportDeclaration(node) || ts.isExportDeclaration(node)
        ? node.moduleSpecifier
        : ts.isCallExpression(node) && node.expression.kind === ts.SyntaxKind.ImportKeyword
          ? node.arguments[0]
          : undefined;
    if (specifier && ts.isStringLiteral(specifier)) {
      const name = specifier.text;
      if (name.startsWith('@/') || name.startsWith('.')) {
        const target = name.startsWith('@/') ? resolve(root, name.slice(2)) : resolve(dirname(file), name);
        dependencies.push(relative(root, target).replaceAll('\\', '/'));
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true));
  return dependencies;
}

function violation(owner: string, dependency: string): boolean {
  if (/^(main|router)(\.|$)/.test(dependency)) return true;
  if (owner.startsWith('api/')) return /^(features|pages|layout|components)\//.test(dependency);
  if (owner.startsWith('components/ui/')) return /^(features|pages|layout|api|components\/custom)\//.test(dependency);
  return false;
}

describe('frontend dependency boundaries', () => {
  it('keeps the API and UI primitives independent of resource screens and routing', () => {
    const violations: string[] = [];
    for (const file of sources(root)) {
      const owner = relative(root, file).replaceAll('\\', '/');
      if (owner === 'main.tsx') continue; // Application composition owns the router.
      for (const dependency of imports(file, readFileSync(file, 'utf8'))) {
        if (violation(owner, dependency)) violations.push(`${owner} -> ${dependency}`);
      }
    }
    expect(violations).toEqual([]);
  });

  it('checks aliases, relative paths, re-exports and lazy imports', () => {
    const dependencies = imports(
      resolve(root, 'api/example.ts'),
      `
      import type { Model } from '@/features/example';
      export { Screen } from '../pages/example';
      const load = () => import('../router');
    `,
    );
    expect(dependencies).toEqual(['features/example', 'pages/example', 'router']);
    expect(dependencies.every((dependency) => violation('api/example.ts', dependency))).toBe(true);
    // Shared page templates are deliberately consumed by features in Citadel.
    expect(violation('features/example.ts', 'pages/types')).toBe(false);
    expect(violation('components/ui/button.tsx', 'lib/utils')).toBe(false);
  });
});

const RAW_PALETTE_CLASS =
  /\b(?:text|bg|border|ring|fill|stroke|from|to|via|outline|decoration|divide|shadow|accent|caret)-(?:red|green|blue|yellow|orange|amber|emerald|rose|slate|gray|zinc|neutral|stone|sky|violet|indigo|purple|lime|teal|cyan|pink|fuchsia)-\d{2,3}\b/g;
// Fixed sizes only; em-relative sizes (such as inline code in markdown) scale with their text.
const ARBITRARY_FONT_SIZE = /\btext-\[\d+(?:\.\d+)?(?:px|rem)\]/g;
// Categorical palettes: colors that identify a kind of thing, never a state.
const PALETTE_MODULES = new Set([
  'components/custom/category-colors.ts',
  'components/custom/container-series-colors.ts',
]);
// The breadcrumb separator is collapsed to 1px on purpose; it is not part of the type scale.
const FONT_SIZE_EXCEPTIONS = new Set(['layout/breadcrumb.tsx:text-[1px]']);

function designViolations(owner: string, source: string): string[] {
  const found: string[] = [];
  if (!PALETTE_MODULES.has(owner)) {
    for (const match of source.matchAll(RAW_PALETTE_CLASS)) found.push(`${owner}: ${match[0]}`);
  }
  for (const match of source.matchAll(ARBITRARY_FONT_SIZE)) {
    if (!FONT_SIZE_EXCEPTIONS.has(`${owner}:${match[0]}`)) found.push(`${owner}: ${match[0]}`);
  }
  return found;
}

describe('design tokens', () => {
  it('keeps raw palette colors and arbitrary font sizes out of screens and components', () => {
    // States use components/custom/status-tone.ts; kinds of things use category-colors.ts;
    // type sizes come from the scale in main.css.
    const violations = sources(root).flatMap((file) =>
      designViolations(relative(root, file).replaceAll('\\', '/'), readFileSync(file, 'utf8')),
    );
    expect(violations).toEqual([]);
  });

  it('detects palette classes, variants and arbitrary sizes', () => {
    expect(
      designViolations(
        'features/example.tsx',
        "cn('bg-red-500 dark:text-green-300 hover:border-sky-500/20 text-[11px]')",
      ),
    ).toEqual([
      'features/example.tsx: bg-red-500',
      'features/example.tsx: text-green-300',
      'features/example.tsx: border-sky-500',
      'features/example.tsx: text-[11px]',
    ]);
    expect(designViolations('components/custom/category-colors.ts', "'text-sky-500'")).toEqual([]);
    expect(
      designViolations('features/example.tsx', "'bg-status-success text-status-danger-foreground text-2xs'"),
    ).toEqual([]);
  });
});

it('sends action requests through the shared feedback hooks', () => {
  const violations = sources(root)
    .filter((file) => /(^|\/)actions\.tsx?$/.test(file) && /\buseMutate\(/.test(readFileSync(file, 'utf8')))
    .map((file) => relative(root, file));
  expect(violations).toEqual([]);
});

it('renders page titles through the shared heading', () => {
  const allowed = new Set([
    'components/custom/page-error.tsx',
    'features/auth/auth-shell.tsx',
    'features/tags/components.tsx',
  ]);
  const violations = sources(root)
    .filter((file) => /<h1[\s>]/.test(readFileSync(file, 'utf8')))
    .map((file) => relative(root, file).replaceAll('\\', '/'))
    .filter((file) => !allowed.has(file));
  expect(violations).toEqual([]);
});
