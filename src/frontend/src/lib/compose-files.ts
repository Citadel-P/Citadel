import { parse } from 'yaml';
import {
  HostEnvMode,
  type HostSelection,
  type FileBinding,
  type LookupResourceInfo,
  type SopsFile,
  type StackFileView,
  type StackSpecView,
} from '@/api/generated/api.types';
import type { MonacoDiagnostic } from './monaco';
import type { BindingHighlight } from './file-bindings';
import { DiagnosticSeverity } from './monaco/diagnostics';

type Reference = { service: string; path: string; kind: 'Environment' | 'Config'; optional: boolean; dynamic: boolean };
type Entry = string | { path?: string; required?: boolean; type?: string; source?: string };
type Document = {
  configs?: Record<string, { file?: string }>;
  services?: Record<string, { env_file?: Entry | Entry[]; configs?: Entry[]; volumes?: Entry[] }>;
};

export function savedStackSpec(spec: StackSpecView) {
  if (spec?.$type !== 'Host') return spec;
  // These observations describe the live host, not the saved configuration.
  const {
    applied: _applied,
    changedFiles: _files,
    sourceProblem: _problem,
    needsContainerReview: _review,
    ...settings
  } = spec;
  return settings;
}

export function hostFromPath(path: string, prior?: HostSelection): HostSelection {
  const slash = path.lastIndexOf('/');
  const within = prior?.directory && prior.composePaths[0]?.includes('/') && path.startsWith(prior.directory + '/');
  const directory = within ? prior.directory : slash < 0 ? '' : path.slice(0, slash) || '/';
  return {
    directory,
    composePaths: [path.slice(within ? directory.length + 1 : slash + 1), ...(prior?.composePaths.slice(1) ?? [])],
    envMode: prior?.envMode ?? HostEnvMode.Default,
    envFilePaths: prior?.envFilePaths ?? [],
    profiles: prior?.profiles ?? [],
    workingDirectory: prior?.workingDirectory,
  };
}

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

// A hint for upload and editor presentation. Core validates the document.
export function isSopsDotenv(text?: string | null) {
  return !!text && /^[ \t\uFEFF]*(?:sops_(?:mac=|age__|version=)|[^=\r\n]*=[ \t]*ENC\[AES256_GCM,)/m.test(text);
}

export type EncryptedFileInputs = {
  files: SopsFile[];
  moving?: boolean;
  restricted?: boolean;
  names?: ReadonlyMap<string, string[]>;
  servicePaths?: string[];
};

export function composeDestination(path: string, inputs?: EncryptedFileInputs) {
  return inputs?.files.find((file) => file.path === path)?.useAs || path;
}

export function isEncryptedEnvironment(file: StackFileView, content = file.content, inputs?: EncryptedFileInputs) {
  return (
    file.kind === 'Environment' && (isSopsDotenv(content) || !!inputs?.files.some((item) => item.path === file.path))
  );
}

// Validate the whole batch before the editor applies any of it. Never surface
// input bytes or decoder errors, even when a file is malformed.
export async function readWorkloadUploads(
  picked: File[],
  options: {
    fileLimit: number;
    existing: number;
    replacing: boolean;
    managed: boolean;
    newHostProject?: boolean;
    git: boolean;
    references: Pick<Reference, 'path' | 'kind'>[];
    reference: Pick<Reference, 'path' | 'kind'> | null;
    sops?: EncryptedFileInputs;
  },
): Promise<StackFileView[] | string> {
  const { fileLimit, existing, replacing, managed, newHostProject, git, references, reference, sops } = options;
  if (
    picked.length + existing > fileLimit + Number(replacing) ||
    picked.some((f) => f.size > 500 * 1024) ||
    picked.reduce((sum, f) => sum + f.size, 0) > 4 * 1024 * 1024
  ) {
    return `Select up to ${fileLimit} text files, 500 KiB each and 4 MiB total.`;
  }
  let contents: string[];
  try {
    const decoder = new TextDecoder('utf-8', { fatal: true });
    contents = await Promise.all(picked.map(async (file) => decoder.decode(await file.arrayBuffer())));
  } catch {
    return 'Choose UTF-8 text files only.';
  }
  if (contents.some((text) => text.includes('\0'))) return 'Choose UTF-8 text files only.';

  const items: StackFileView[] = [];
  for (const [index, content] of contents.entries()) {
    const encrypted = isSopsDotenv(content);
    if (encrypted) {
      if (reference?.kind === 'Config') return 'Upload encrypted dotenv files as environment files.';
      if (managed || newHostProject)
        return 'Upload encrypted dotenv files in a Web Editor or Git Stack, or load an existing Host project.';
      if (sops?.restricted) return 'You need permission to manage private Stack files to upload a SOPS file.';
      if (sops?.moving) return 'Save the platform change before uploading a SOPS file.';
    } else if (replacing) return 'Choose an encrypted SOPS dotenv file.';

    const path = reference?.path ?? picked[index].name;
    const destination = composeDestination(path, sops);
    // Unknown Git usage must not broaden an encrypted file to project scope.
    const serviceFile = git
      ? !sops?.servicePaths || sops.servicePaths.includes(path) || sops.servicePaths.includes(destination)
      : references.some((entry) => entry.kind === 'Environment' && entry.path === destination);
    const kind =
      reference?.kind ?? (encrypted || git || serviceFile || /(^|\.)env($|\.)/i.test(path) ? 'Environment' : 'Config');
    items.push({ path, kind, project: encrypted && !serviceFile, content });
  }
  return items;
}

// Report only names referenced by the document. An unopened private file may
// supersede earlier values, so never guess its keys or fetch it for a preview.
export type ComposeVariable = {
  key: string;
  lines: number[];
  binding?: FileBinding;
  sops?: boolean;
  hint?: string;
  source: string;
  status: 'resolved' | 'missing' | 'default' | 'deferred' | 'conditional';
};

export function composeVariables(
  text: string,
  files: { path: string; project: boolean; content?: string | null; sopsNames?: string[] }[],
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
      sops: f.sopsNames !== undefined,
      names: f.sopsNames
        ? new Set(f.sopsNames)
        : f.content == null || isSopsDotenv(f.content)
          ? null
          : new Set(
              Array.from(f.content.matchAll(/^[ \t]*(?:export[ \t]+)?([A-Za-z_][A-Za-z0-9_]*)[ \t]*=/gm), (m) => m[1]),
            ),
    }));
  const variables = new Map<string, ComposeVariable>();
  const diagnostics: MonacoDiagnostic[] = [];
  const highlights: BindingHighlight[] = [];
  text.split('\n').forEach((line, index) => {
    if (line.trimStart().startsWith('#')) return;
    // Leave the next dollar for the next match so nested references such
    // as ${A:-${TOKEN}} get their own source and highlight.
    for (const match of line.matchAll(/\$\$|\$\{([^}$]+)(?:\}|(?=\$))|\$([A-Za-z_]\w*)/g)) {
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
          sops: file?.sops,
        });
      }
      if (previous?.status === 'resolved' || previous?.status === 'deferred') continue;
      if (bound) {
        variables.set(key, { key, lines, source: 'Bindings', status: 'resolved', binding });
      } else if (file?.names) {
        variables.set(key, { key, lines, source: file.path, status: 'resolved', hint, sops: file.sops });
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
  const items = new Set(bindings);
  for (const file of selected) if (file.sops) file.names?.forEach((name) => items.add(name));
  return { sources: [...variables.values()], diagnostics, highlights, items: [...items] };
}
