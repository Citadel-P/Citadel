import type { FileBinding, LookupResourceInfo } from '@/api/generated/api.types';
import type { editor as Monaco } from 'monaco-editor';
import type { MonacoDiagnostic } from '@/lib/monaco';
import { DiagnosticSeverity } from '@/lib/monaco/diagnostics';

type Reference = {
  name: string;
  local: boolean;
  occurrences: { lineNumber: number; startColumn: number }[];
  destinations: string[];
};

// The editor only proposes choices. Core parses the submitted revision again.
export function fileReferences(text: string, environment: boolean) {
  const groups = new Map<string, Reference>();
  const assignments = new Map<string, number>();
  const lines = text.split(/\r?\n/);
  let index = 0;
  // A native default can span lines in a config or a double-quoted value.
  // Its nested references belong to the native parser until the matching }.
  let depth = 0;
  function scan(value: string, destination?: string, offset = 0) {
    for (let cursor = 0; cursor < value.length;) {
      const start = cursor++;
      if (depth) {
        if (value[start] === '{') depth++;
        if (value[start] === '}') depth--;
        continue;
      }
      if (value[start] !== '$') continue;
      const escaped = value[cursor] === '$';
      if (escaped) cursor++;
      if (value[cursor] !== '{') continue;
      const begin = ++cursor;
      depth = 1;
      while (depth && cursor < value.length) {
        const ch = value[cursor++];
        if (ch === '{') depth++;
        if (ch === '}') depth--;
      }
      const name = value.slice(begin, cursor - 1);
      if (escaped || depth || !/^[a-zA-Z_][a-zA-Z_0-9]*$/.test(name)) continue;
      const local = assignments.has(name);
      const key = String(local) + name;
      const row: Reference = groups.get(key) ?? { name, local, occurrences: [], destinations: [] };
      row.occurrences.push({ lineNumber: index + 1, startColumn: offset + start + 1 });
      if (destination && !row.destinations.includes(destination)) row.destinations.push(destination);
      groups.set(key, row);
    }
  }
  for (; index < lines.length; index++) {
    if (!environment) {
      scan(lines[index]);
      continue;
    }
    const match = /^\s*(?:export +)?([a-zA-Z_]\w*)\s*=\s*(.*)$/.exec(lines[index]);
    if (!match) continue;
    depth = 0;
    const [, key, value] = match;
    const offset = lines[index].length - value.length;
    const quote = value[0];
    if (quote === "'" || quote === '"') {
      let line = value.slice(1);
      let columnOffset = offset + 1;
      while (index < lines.length) {
        let end = 0;
        for (; end < line.length; end++) {
          if (line[end] === quote) break;
          if (line[end] === '\\') end++;
        }
        if (quote === '"') scan(line.slice(0, end), key, columnOffset);
        if (end < line.length) break;
        line = lines[++index];
        columnOffset = 0;
      }
    } else {
      if (!/^[^=]+=\s+#/.test(lines[index])) scan(value.split(/\s#/)[0], key, offset);
    }
    if (!assignments.has(key)) assignments.set(key, index + 1);
  }
  return { rows: [...groups.values()], assignments };
}

export const bindingEditorClass =
  'm-0 md:mx-0 [&_.file-variable]:bg-status-success/15 [&_.file-secret]:bg-status-warning/15 [&_.file-env]:bg-foreground/10';

export function goToReference(editor: Monaco.IStandaloneCodeEditor | undefined, line: number) {
  editor?.setPosition({ lineNumber: line, column: 1 });
  editor?.revealLineInCenter(line);
  editor?.focus();
}

type Highlight = {
  lineNumber: number;
  startColumn: number;
  endColumn: number;
  inlineClassName: 'file-secret' | 'file-variable' | 'file-env';
  message?: string;
};

export function highlightReferences<T>(
  editor: Monaco.IStandaloneCodeEditor,
  references: T[],
  describe: (reference: T) => Highlight,
) {
  if (!references.length) return;
  const highlights = editor.createDecorationsCollection(
    references.map((reference) => {
      const { lineNumber, startColumn, endColumn, inlineClassName, message } = describe(reference);
      return {
        range: { startLineNumber: lineNumber, endLineNumber: lineNumber, startColumn, endColumn },
        options: { inlineClassName, hoverMessage: message ? { value: message } : undefined },
      };
    }),
  );
  return () => highlights.clear();
}

export type BindingHighlight = {
  lineNumber: number;
  startColumn: number;
  endColumn: number;
  binding?: Pick<FileBinding, 'kind' | 'scope'>;
  sops?: boolean;
};

export function highlightBindings(
  editor: Monaco.IStandaloneCodeEditor,
  references: BindingHighlight[],
  automatic: boolean,
) {
  return highlightReferences(editor, references, ({ binding, sops, ...range }) => ({
    ...range,
    inlineClassName: sops || binding?.kind === 'Secret' ? 'file-secret' : binding ? 'file-variable' : 'file-env',
    message: !automatic
      ? undefined
      : sops
        ? 'SOPS secret · Decrypted on deploy'
        : (binding ? bindingLabel(binding) : 'Environment file') + ' · Automatically resolved',
  }));
}

export function bindingLabel(binding: Pick<FileBinding, 'kind' | 'scope'>) {
  return binding.scope === 'Global' ? `Global ${binding.kind.toLowerCase()}` : binding.kind;
}

function sameBindingSource(saved: FileBinding, source?: FileBinding) {
  return (
    saved.bindingId === source?.bindingId &&
    saved.scope === source.scope &&
    saved.kind === source.kind &&
    (saved.secretRef ?? null) === (source.secretRef ?? null)
  );
}

export function bindingReview(
  references: ReturnType<typeof fileReferences>,
  lookup: LookupResourceInfo[],
  links: FileBinding[],
  allowSecrets: boolean,
) {
  const sources = new Map(
    lookup.flatMap(({ binding }) => (binding ? [[binding.name.toLowerCase(), binding] as const] : [])),
  );
  const savedSources = new Map(links.map((link) => [link.name, link]));
  const diagnostics: MonacoDiagnostic[] = [];
  const rows = references.rows.map((row) => {
    const source = row.local ? undefined : sources.get(row.name.toLowerCase());
    const blocked = source?.kind === 'Secret' && !allowSecrets;
    const proposed =
      !blocked && source
        ? {
            ...source,
            name: row.name,
            destinations: source.kind === 'Secret' ? row.destinations : undefined,
          }
        : undefined;
    const saved = !row.local && savedSources.get(row.name);
    const linked = !!(
      saved &&
      proposed &&
      sameBindingSource(saved, proposed) &&
      (saved.destinations ?? []).length === (proposed.destinations ?? []).length &&
      (saved.destinations ?? []).every((key) => proposed.destinations?.includes(key))
    );
    const linkLabel = saved ? 'Confirm source' : source?.kind === 'Secret' ? 'Link secret' : 'Link variable';
    if (source && !saved) {
      const message = blocked
        ? `Citadel secret "${row.name}" can only be linked in a service-only environment file.`
        : `Citadel ${source.kind.toLowerCase()} "${row.name}" is not linked. Choose “${linkLabel}” under Variable references to use it at deploy time.`;
      for (const { lineNumber, startColumn } of row.occurrences) {
        diagnostics.push({
          lineNumber,
          startColumn,
          endColumn: startColumn + row.name.length + 3,
          severity: DiagnosticSeverity.Warning,
          message,
        });
      }
    }
    const lines = row.occurrences.map(({ lineNumber }) => lineNumber);
    return { ...row, lines, source, proposed, blocked, linked, linkLabel, stale: !!saved && !linked };
  });
  const items = new Set(references.assignments.keys());
  for (const binding of sources.values()) {
    if ((allowSecrets || binding.kind === 'Variable') && /^[A-Za-z_]\w*$/.test(binding.name)) items.add(binding.name);
  }
  return {
    rows,
    diagnostics,
    sourceChanged: (link: FileBinding) => !sameBindingSource(link, sources.get(link.name.toLowerCase())),
    items: [...items],
    detail(name: string, line: number, hover = false) {
      if (hover) {
        const row = rows.find((item) => item.name === name && item.lines.includes(line));
        if (!row || row.local) return row ? 'Defined in this file' : 'Not linked to Citadel';
        if (row.stale) return 'Review source';
        if (!row.linked) return row.proposed ? 'Not linked · ' + bindingLabel(row.proposed) : 'Not linked to Citadel';
      }
      if ((references.assignments.get(name) ?? Infinity) < line) return 'Defined in this file';
      const source = sources.get(name.toLowerCase());
      if (!source) return 'Not linked to Citadel';
      return bindingLabel(source);
    },
  };
}

// Keep approvals in the draft while typing. Only prune removed references at
// submission. The server checks the original secret destinations on Save.
export function fileForSave<T extends { content?: string | null; bindings?: FileBinding[] | null; kind?: string }>(
  file: T,
): T {
  if (file.content == null || !file.bindings?.length) return file;
  const names = new Set(
    fileReferences(file.content, file.kind === 'Environment')
      .rows.filter((row) => !row.local)
      .map((row) => row.name),
  );
  return { ...file, bindings: file.bindings.filter((link) => names.has(link.name)) };
}
