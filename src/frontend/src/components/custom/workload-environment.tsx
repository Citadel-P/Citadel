import { useEffect, useMemo, useState } from 'react';
import { CircleHelp, Maximize2, Minimize2 } from 'lucide-react';
import type { editor as Monaco } from 'monaco-editor';
import type { LookupResourceInfo } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { editImport, importMappings, type PendingImport } from '@/lib/environment-import';
import { bindingEditorClass, highlightBindings, type BindingHighlight } from '@/lib/file-bindings';
import { MonacoToArrayEditor } from '@/lib/monaco';
import { createEnvironmentParser } from '@/lib/utils';
import { EnvironmentImportDialog } from './environment-import';
import { VariableReferences } from './file-binding-review';

type Source = { binding?: BindingHighlight['binding']; staged?: boolean };

type Props = {
  value?: string[];
  saved?: string[] | null;
  names: string[];
  lookup?: LookupResourceInfo[];
  resource: 'deployment' | 'Service';
  disabled?: boolean;
  canImport: boolean;
  pending: PendingImport | null;
  onImport: (pending: PendingImport | null) => void;
  onChange: (lines: string[]) => void;
};

const editorOptions = {
  ariaLabel: 'Environment variables',
  placeholder: 'APP_ENV=production\nAPP_NAME=${APP_NAME}\nDB_PASSWORD=${POSTGRES_PASSWORD}',
};

export function WorkloadEnvironment({
  value = [],
  saved,
  names,
  lookup,
  resource,
  disabled = false,
  canImport,
  pending,
  onImport,
  onChange,
}: Props) {
  const [expanded, setExpanded] = useState(false);
  const sources = useMemo(() => {
    const known = new Map<string, Source>(names.map((name) => [name, {}]));
    for (const { name, binding } of lookup ?? []) if (binding) known.set(name, { binding });
    if (!pending) return known;
    // Binding precedence ignores case, but interpolation uses the winner's exact spelling.
    const staged = new Set(pending.entries.map(({ name }) => name.toLowerCase()));
    for (const name of known.keys()) if (staged.has(name.toLowerCase())) known.delete(name);
    for (const { name, secret } of pending.entries) {
      known.set(name, { binding: { kind: secret ? 'Secret' : 'Variable', scope: 'Resource' }, staged: true });
    }
    return known;
  }, [names, lookup, pending]);
  const items = useMemo(() => [...sources.keys()].sort(), [sources]);
  const lookupReady = lookup != null;
  const parse = useMemo(() => createEnvironmentParser(items, resource, lookupReady), [items, resource, lookupReady]);
  // Show saved shorthand and staged imports as references. Keep their original
  // mappings for Save and leave new lines alone while the user types a key.
  const mappings = pending?.mappings ?? value;
  const savedLines = new Set(saved);
  const originals = new Map<string, string>();
  const displayed = mappings.map((line) => {
    if (line.includes('=') || !(savedLines.has(line) || sources.get(line)?.staged)) return line;
    const [reference] = parse(line).references;
    if (!reference) return line;
    const assignment = line + '=${' + reference.name + '}';
    originals.set(assignment, line);
    return assignment;
  });
  const expandLabel = expanded ? 'Collapse editor' : 'Expand editor';
  return (
    <div className="min-w-0 overflow-hidden rounded-md border">
      <div className="flex flex-wrap items-center justify-between gap-2 bg-muted/15 px-3 py-2">
        <div className="flex items-center gap-1 text-xs text-muted-foreground">
          One entry per line. Use Bindings for secrets.
          <Tooltip>
            <TooltipTrigger asChild>
              <Button type="button" variant="ghost" size="icon-xs" aria-label="Environment syntax">
                <CircleHelp className="text-muted-foreground" />
              </Button>
            </TooltipTrigger>
            <TooltipContent className="space-y-1">
              <p>
                <code>APP_ENV=production</code> sets a literal value.
              </p>
              <p>
                <code>{'APP_NAME=${APP_NAME}'}</code> uses the exact binding name.
              </p>
              <p>
                <code>APP_NAME</code> is shorthand that ignores case when matching the binding.
              </p>
              <p>
                <code>{'DB_PASSWORD=${POSTGRES_PASSWORD}'}</code> uses a binding under a different name.
              </p>
            </TooltipContent>
          </Tooltip>
        </div>
        <div className="ml-auto flex flex-wrap items-center gap-2">
          {canImport && !disabled && (
            <EnvironmentImportDialog
              mappings={value}
              bindings={names}
              pending={pending?.entries ?? []}
              onChange={(entries) =>
                onImport(entries.length ? { entries, mappings: importMappings(value, entries) } : null)
              }
            />
          )}
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label={expandLabel}
            title={expandLabel}
            onClick={() => setExpanded(!expanded)}>
            {expanded ? <Minimize2 /> : <Maximize2 />}
          </Button>
        </div>
      </div>
      {pending && (
        <p className="border-t px-3 py-2 text-xs text-muted-foreground">
          Save to create the staged bindings. Editing or removing a staged key cancels its import.
        </p>
      )}
      <div className="border-t">
        <MonacoToArrayEditor
          value={displayed}
          language="key_value"
          className={bindingEditorClass}
          options={editorOptions}
          minHeight={expanded ? 500 : 150}
          readOnly={disabled}
          completionMode="environment"
          completionItems={items}
          completionItemDetail="Citadel variable or secret"
          validateItem={(line) => parse(line).error}
          onChange={(edited = []) => {
            if (disabled) return;
            const lines = edited.map((line) => originals.get(line) ?? line);
            if (!pending) return onChange(lines);
            const next = editImport(value, pending, lines);
            onImport(next.pending);
            if (next.manual.join('\n') !== value.join('\n')) onChange(next.manual);
          }}
          renderFooter={(text, editor) => (
            <EnvironmentReferences
              text={text}
              editor={editor}
              sources={sources}
              parse={parse}
              lookupReady={lookupReady}
            />
          )}
        />
      </div>
    </div>
  );
}

function EnvironmentReferences({
  text,
  editor,
  sources,
  parse,
  lookupReady,
}: {
  text: string;
  editor?: Monaco.IStandaloneCodeEditor;
  parse: ReturnType<typeof createEnvironmentParser>;
  lookupReady: boolean;
  sources: Map<string, Source>;
}) {
  const { rows, highlights } = useMemo(() => {
    const groups = new Map<string, { key: string; lines: number[]; destinations: string[] }>();
    const highlights: BindingHighlight[] = [];
    text.split('\n').forEach((line, index) => {
      const entry = line.trim();
      if (!entry || entry.startsWith('#')) return;
      const { key: destination, references } = parse(line);
      for (const { name, startColumn, length } of references) {
        const row = groups.get(name) ?? { key: name, lines: [], destinations: [] };
        row.lines.push(index + 1);
        if (destination !== name && !row.destinations.includes(destination)) row.destinations.push(destination);
        groups.set(name, row);
        const binding = sources.get(name)?.binding;
        if (binding) highlights.push({ lineNumber: index + 1, startColumn, endColumn: startColumn + length, binding });
      }
    });
    const rows = [...groups.values()].map((row) => ({
      ...row,
      binding: sources.get(row.key)?.binding,
      hint: sources.get(row.key)?.staged ? 'Staged' : undefined,
      ...(sources.has(row.key)
        ? { status: 'resolved' as const, source: 'Bindings' }
        : lookupReady
          ? { status: 'missing' as const, source: 'Missing' }
          : { status: 'deferred' as const, source: 'Unverified' }),
    }));
    return { rows, highlights };
  }, [text, sources, parse, lookupReady]);
  useEffect(() => {
    if (editor?.getModel()) return highlightBindings(editor, highlights, true);
  }, [editor, highlights]);
  return (
    <VariableReferences
      rows={rows}
      missingHint="Check the spelling and capitalization of each reference or define the missing binding before deploying."
      goTo={(line) => {
        editor?.setPosition({ lineNumber: line, column: 1 });
        editor?.revealLineInCenter(line);
        editor?.focus();
      }}
    />
  );
}
