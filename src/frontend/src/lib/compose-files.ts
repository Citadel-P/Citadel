import { parse } from 'yaml';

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
export function composeSources(
  text: string,
  files: { path: string; project: boolean; content?: string | null }[],
  bindings: string[],
) {
  const keys = new Set(Array.from(text.replaceAll('$$', '').matchAll(/\$\{?([A-Za-z_][A-Za-z_0-9]*)/g), (m) => m[1]));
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
  return [...keys].map((key) => {
    const file = selected.find((f) => !f.names || f.names.has(key));
    const source = known.has(key.toLowerCase())
      ? 'Bindings'
      : file?.names
        ? file.path
        : file
          ? 'Checked on deploy'
          : 'Compose default or missing';
    return { key, source };
  });
}
