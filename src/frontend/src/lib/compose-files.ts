import { parse } from 'yaml';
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
type ComposeVariable = {
  key: string;
  source: string;
  status: 'resolved' | 'missing' | 'default' | 'deferred' | 'conditional';
};

export function composeVariables(
  text: string,
  files: { path: string; project: boolean; content?: string | null }[],
  bindings: string[],
) {
  const known = new Set(bindings.map((name) => name.toLowerCase()));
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
      const file = selected.find((f) => !f.names || f.names.has(key));
      if (known.has(key.toLowerCase())) {
        variables.set(key, { key, source: 'Bindings', status: 'resolved' });
      } else if (file?.names) {
        variables.set(key, { key, source: file.path, status: 'resolved' });
      } else if (file) {
        variables.set(key, { key, source: 'Checked on deploy', status: 'deferred' });
      } else if (!operator || operator.endsWith('?')) {
        variables.set(key, { key, source: 'Missing', status: 'missing' });
        warn(`${key} is missing. Add a binding or define it in a Compose environment file.`);
      } else if (variables.get(key)?.status !== 'missing') {
        variables.set(
          key,
          operator.endsWith('-')
            ? { key, source: 'Using Compose default', status: 'default' }
            : { key, source: 'Optional', status: 'conditional' },
        );
      }
    }
  });
  return { sources: [...variables.values()], diagnostics };
}
