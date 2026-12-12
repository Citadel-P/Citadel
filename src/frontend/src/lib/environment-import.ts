import { useState } from 'react';
import type { EnvironmentImport } from '@/api/generated/api.types';

export type Choice = 'Skip' | 'Variable' | 'Secret';
export type Assignment = {
  name: string;
  value: string;
  choice: Choice;
  warning: string;
  line: number;
  duplicate: boolean;
};

export function parseAssignments(source: string, mappings: string[], bindings: string[]): Assignment[] {
  if (new TextEncoder().encode(source).length > 256 * 1024 || source.includes('\0'))
    throw new Error('Choose a text file up to 256 KiB.');
  const rows: Assignment[] = [];
  const lines = source.split(/\r?\n/);
  const known = new Set(bindings.map((name) => name.toLowerCase()));
  const mapped = new Set(mappings.map((entry) => entry.split('=')[0].trim().toLowerCase()));
  const first = new Map<string, Assignment>();
  for (let i = 0; i < lines.length; i++) {
    const line = i + 1;
    const text = lines[i].trimStart();
    if (!text || text.startsWith('#')) continue;
    const match = /^(?:export\s+)?([a-zA-Z_][a-zA-Z_0-9]{0,127})\s*=\s*(.*)$/.exec(text);
    if (!match) throw new Error('Expected KEY=value on line ' + line + '.');
    const name = match[1];
    let value = /^[^=]+=\s+#/.test(text) ? '' : match[2];
    const quote = value[0];
    if (quote === "'" || quote === '"') {
      let result = '';
      let part = value.slice(1);
      for (;;) {
        let j = 0;
        for (; j < part.length && part[j] !== quote; j++) {
          if (part[j] === '\\' && (part[j + 1] === quote || part[j + 1] === '\\')) j++;
          result += part[j];
        }
        if (j < part.length) {
          if (!/^\s*(?:#.*)?$/.test(part.slice(j + 1)))
            throw new Error('Unexpected text after the quote on line ' + (i + 1) + '.');
          break;
        }
        if (++i >= lines.length) throw new Error('Unclosed quote on line ' + line + '.');
        result += '\n';
        part = lines[i];
      }
      value = result;
    } else value = value.replace(/\s+#.*$/, '').trimEnd();
    const key = name.toLowerCase();
    const previous = first.get(key);
    const warning = previous
      ? 'Duplicate key'
      : mapped.has(key)
        ? 'Replace mapping'
        : known.has(key)
          ? 'Binding exists'
          : /\$[({a-zA-Z_]|\x60/.test(value)
            ? 'Literal only, no expansion'
            : '';
    const choice = warning
      ? 'Skip'
      : /pass|secret|token|key|auth|credential|connection_string|database_url/i.test(name)
        ? 'Secret'
        : 'Variable';
    if (previous) Object.assign(previous, { duplicate: true, warning: 'Duplicate key', choice: 'Skip' });
    const row: Assignment = { line, name, value, warning, choice, duplicate: !!previous };
    first.set(key, row);
    rows.push(row);
    if (rows.length > 100) throw new Error('Import up to 100 assignments at once.');
  }
  return rows;
}

export function importMappings(existing: string[], entries: EnvironmentImport[]) {
  const keys = new Set(entries.map((e) => e.name.toLowerCase()));
  return [
    ...existing.filter((line) => !keys.has(line.split('=')[0].trim().toLowerCase())),
    ...entries.map((e) => e.name),
  ];
}

export type PendingImport = { entries: EnvironmentImport[]; mappings: string[] };

// Only manual edits belong to the browser draft. Keep displaced mappings there
// so clearing an import restores them, even after editing other lines.
export function editImport(previous: string[], pending: PendingImport, mappings: string[]) {
  const lines = new Set(mappings);
  const entries = pending.entries.filter(({ name }) => lines.has(name));
  const names = new Set(entries.map(({ name }) => name.toLowerCase()));
  const manual = mappings.filter((line) => !names.has(line.toLowerCase()));
  previous.forEach((line, index) => {
    if (names.has(line.split('=')[0].trim().toLowerCase())) manual.splice(index, 0, line);
  });
  return { manual, pending: entries.length ? { entries, mappings } : null };
}

// The form draft store persists to browser storage. Keep import values local.
export function usePendingImport(scope: string) {
  const [previousScope, setPreviousScope] = useState(scope);
  const [pending, setPending] = useState<PendingImport | null>(null);
  if (previousScope !== scope) {
    setPreviousScope(scope);
    setPending(null);
  }
  return [pending, setPending] as const;
}
