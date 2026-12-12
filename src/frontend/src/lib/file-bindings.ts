import type { FileBinding, LookupResourceInfo } from '@/api/generated/api.types';

type Reference = {
  name: string;
  local: boolean;
  lines: number[];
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
  function scan(value: string, destination?: string) {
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
      const row = groups.get(key) ?? ({ name, local, lines: [], destinations: [] } as Reference);
      row.lines.push(index + 1);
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
    const quote = value[0];
    if (quote === "'" || quote === '"') {
      let line = value.slice(1);
      while (index < lines.length) {
        let end = 0;
        for (; end < line.length; end++) {
          if (line[end] === quote) break;
          if (line[end] === '\\') end++;
        }
        if (quote === '"') scan(line.slice(0, end), key);
        if (end < line.length) break;
        line = lines[++index];
      }
    } else {
      if (!/^[^=]+=\s+#/.test(lines[index])) scan(value.split(/\s#/)[0], key);
    }
    if (!assignments.has(key)) assignments.set(key, index + 1);
  }
  return { rows: [...groups.values()], assignments };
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
      saved.bindingId === proposed.bindingId &&
      saved.scope === proposed.scope &&
      saved.kind === proposed.kind &&
      (saved.secretRef ?? null) === (proposed.secretRef ?? null) &&
      (saved.destinations ?? []).length === (proposed.destinations ?? []).length &&
      (saved.destinations ?? []).every((key) => proposed.destinations?.includes(key))
    );
    return { ...row, source, proposed, blocked, linked, stale: !!saved && !linked };
  });
  const items = new Set(references.assignments.keys());
  for (const binding of sources.values()) {
    if ((allowSecrets || binding.kind === 'Variable') && /^[A-Za-z_]\w*$/.test(binding.name)) items.add(binding.name);
  }
  return {
    rows,
    items: [...items],
    detail(name: string, line: number, hover = false) {
      if (hover) {
        const row = rows.find((item) => item.name === name && item.lines.includes(line));
        if (!row || row.local) return row ? 'Local file' : 'Native expression';
        if (row.stale) return 'Review source';
        if (!row.linked)
          return row.proposed
            ? 'Native expression · Available to link as ' + row.proposed.scope + ' ' + row.proposed.kind.toLowerCase()
            : 'Native expression';
      }
      if ((references.assignments.get(name) ?? Infinity) < line) return 'Local file';
      const source = sources.get(name.toLowerCase());
      if (!source) return 'Native expression';
      return source.scope + ' ' + source.kind.toLowerCase();
    },
  };
}
