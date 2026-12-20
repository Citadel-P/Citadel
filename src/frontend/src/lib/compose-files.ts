import { parse } from 'yaml';
import type { FileBinding, LookupResourceInfo } from '@/api/generated/api.types';
import type { MonacoDiagnostic } from './monaco';
import { DiagnosticSeverity } from './monaco/diagnostics';

type Reference = { service: string; path: string; kind: 'Environment' | 'Config'; optional: boolean; dynamic: boolean };
type Entry = string | { path?: string; required?: boolean; type?: string; source?: string };
type Document = {
  configs?: Record<string, { file?: string }>;
  services?: Record<string, { env_file?: Entry | Entry[]; configs?: Entry[]; volumes?: Entry[] }>;
};

export function fileReferences(text: string, saved: { kind: string; path: string }[] = []): Reference[] {
  const result: Reference[] = [];
  try {
    const doc = parse(text, { merge: true, maxAliasCount: 50 }) as Document;
    for (const [service, spec] of Object.entries(doc?.services ?? {})) {
      const add = (path: string | undefined, kind: Reference['kind'], optional = false) => {
        if (typeof path === 'string' && path)
          result.push({ service, path: path.replace(/^(\.\/)+/, ''), kind, optional, dynamic: path.includes('$') });
      };
      for (const entry of [spec?.env_file ?? []].flat()) {
        if (typeof entry === 'string') add(entry, 'Environment');
        else add(entry?.path, 'Environment', entry?.required === false);
      }
      for (const entry of spec?.configs ?? []) {
        const key = typeof entry === 'string' ? entry : entry?.source;
        if (key) add(doc.configs?.[key]?.file, 'Config');
      }
      for (const entry of spec?.volumes ?? []) {
        const src = typeof entry === 'string' ? entry.split(':')[0] : entry?.type === 'bind' ? entry.source : undefined;
        if (src?.startsWith('./')) {
          const parts: string[] = [];
          for (const part of src.split('/')) {
            if (part === '..' && parts.length && parts.at(-1) !== '..') parts.pop();
            else if (part && part !== '.') parts.push(part);
          }
          const path = parts.join('/');
          add(path, 'Config', !saved.some((f) => f.kind === 'Config' && f.path === path));
        }
      }
    }
  } catch {
    return [];
  }
  return result;
}

// Report only names referenced by the document. An unopened private file may
// supersede earlier values, so never guess its keys or fetch it for a preview.
export type ComposeVariable = {
  key: string;
  lines: number[];
  binding?: FileBinding;
  hint?: string;
  source: string;
  status: 'resolved' | 'missing' | 'default' | 'deferred' | 'conditional';
};

export function composeVariables(
  text: string,
  files: { path: string; project: boolean; content?: string | null }[],
  bindings: string[],
  lookup: LookupResourceInfo[] = [],
) {
  const known = new Map<string, FileBinding | undefined>(bindings.map((name) => [name.toLowerCase(), undefined]));
  for (const { name, binding } of lookup) if (binding) known.set(name.toLowerCase(), binding);
  // Match Core's collect_variables. A braced expression anywhere in the
  // document supplies that exact environment name to bare references too.
  const requested = new Set<string>();
  for (const match of text.matchAll(/(?<!\$)\$\{([^}]*)\}/g)) {
    const name = match[1].split(/[:?+-]/, 1)[0];
    if (/^[A-Za-z_]\w*$/.test(name)) requested.add(name);
  }
  const selected = files
    .filter((f) => f.project)
    .reverse()
    .map((f) => ({
      path: f.path,
      names:
        f.content == null
          ? null
          : new Set(
              Array.from(f.content.matchAll(/^[ \t]*(?:export[ \t]+)?([A-Za-z_][A-Za-z0-9_]*)[ \t]*=/gm), (m) => m[1]),
            ),
    }));
  const variables = new Map<string, ComposeVariable>();
  const diagnostics: MonacoDiagnostic[] = [];
  const highlights: { lineNumber: number; startColumn: number; endColumn: number; binding?: FileBinding }[] = [];
  text.split('\n').forEach((line, index) => {
    if (line.trimStart().startsWith('#')) return;
    for (const match of line.matchAll(/\$\$|\$\{([^}]+)\}|\$([A-Za-z_]\w*)/g)) {
      if (match[0] === '$$') continue;
      const parsed = /^([A-Za-z_]\w*)(?:(:?[-+?]).*)?$/.exec((match[1] ?? match[2]).trim());
      const warn = (message: string) =>
        diagnostics.push({
          lineNumber: index + 1,
          startColumn: match.index + 1,
          endColumn: match.index + 1 + match[0].length,
          severity: DiagnosticSeverity.Warning,
          message,
        });
      if (!parsed) {
        warn('Unsupported Compose variable expression.');
        continue;
      }
      const [, key, operator] = parsed;
      const previous = variables.get(key);
      const lines = previous?.lines ?? [];
      lines.push(index + 1);
      const name = key.toLowerCase();
      const bound = requested.has(key) && known.has(name);
      const binding = bound ? known.get(name) : undefined;
      const file = bound ? undefined : selected.find((f) => !f.names || f.names.has(key));
      const expression = '${' + key + '}';
      const hint = !bound && known.has(name) ? `Use ${expression} for the Citadel binding.` : undefined;
      // Defaults and required expressions can use the source value. Alternatives
      // (${NAME:+text} and ${NAME+text}) only test the name and substitute text.
      if ((binding || file?.names) && !operator?.endsWith('+')) {
        const startColumn = match.index + 1 + (operator ? match[0].indexOf(key) : 0);
        highlights.push({
          lineNumber: index + 1,
          startColumn,
          endColumn: startColumn + (operator ? key.length : match[0].length),
          binding,
        });
      }
      if (previous?.status === 'resolved' || previous?.status === 'deferred') continue;
      if (bound) {
        variables.set(key, { key, lines, source: 'Bindings', status: 'resolved', binding });
      } else if (file?.names) {
        variables.set(key, { key, lines, source: file.path, status: 'resolved', hint });
      } else if (file) {
        variables.set(key, { key, lines, source: 'Checked on deploy', status: 'deferred', hint });
      } else if (!operator || operator.endsWith('?')) {
        variables.set(key, { key, lines, source: 'Missing', status: 'missing', hint });
        warn(`${key} is missing. Define it in a Compose environment file or use ${expression} with a Citadel binding.`);
      } else if (previous?.status !== 'missing') {
        if (operator.endsWith('-'))
          variables.set(key, { key, lines, source: 'Using Compose default', status: 'default' });
        else if (!previous) variables.set(key, { key, lines, source: 'Optional', status: 'conditional' });
      }
    }
  });
  return { sources: [...variables.values()], diagnostics, highlights };
}
