import { useEffect, useRef, useState } from 'react';
import { Download, Upload } from 'lucide-react';
import type { Monaco } from '@monaco-editor/react';
import type { editor, IPosition, CancellationToken, languages } from 'monaco-editor';
import type { WorkflowDefinitionView } from '@/api/generated/api.types';
import { ConfirmDialog } from '@/components/custom/confirm-delete-dialog';
import { downloadText } from '@/components/custom/workload-file-editor';
import { Button } from '@/components/ui/button';
import { MonacoEditor } from '@/lib/monaco';
import { useApiClientContext } from '@/api/api-client-context';
import { useQueryClient } from '@tanstack/react-query';
import { resourceReadOptions } from '@/api/read-options';
import { lookupKinds, targetLabel, type TargetCatalog } from './targets';
import { registry } from './nodes';
import { workflowYamlSchema } from './yaml-schema';
import {
  type Catalog,
  type YamlTargets,
  activeStack,
  lifecycleContext,
  dependencyCompletions,
  inputCompletions,
  policiesFor,
  outcomes,
  rulesFor,
  maxYamlBytes,
  type yamlDocument,
} from './yaml-definition';

const references: Record<string, keyof Catalog> = {
  ...Object.fromEntries(
    Object.values(registry)
      .filter((s) => s.input === 'target')
      .map((s) => [s.yaml, s.catalog]),
  ),
  stack: 'stacks',
  backupPolicy: 'policies',
  ...Object.fromEntries(outcomes.map((key) => [key, 'rules'])),
};

// Static keys, enum values and documentation come from the YAML language
// service. Only add values that depend on this draft or this user's access.
async function suggestions(
  model: editor.ITextModel,
  line: number,
  prefix: string,
  catalog: Catalog,
  lookup: (key: TargetCatalog, q: string, platform?: string) => Promise<{ value: string; label: string }[]>,
) {
  const inputs = inputCompletions(model.getValue(), line, prefix, catalog);
  if (inputs) return inputs;
  const match = /^\s*(?:-\s+)?(\w+):[ \t]*(.*)$/.exec(prefix);
  if (!match) return [];
  const [, key, typed] = match;
  const start = prefix.length - typed.length + 1;
  if (key === 'needs') {
    const previous = model.getValueInRange({ startLineNumber: 1, startColumn: 1, endLineNumber: line, endColumn: 1 });
    const suffix = model.getLineContent(line).slice(prefix.length);
    return dependencyCompletions(previous, prefix.trimStart().startsWith('-'), typed, suffix).map(
      ({ offset, ...item }) => ({ ...item, start: start + offset, detail: 'Dependencies' }),
    );
  }
  const context = ['platform', 'stack', 'deployment', 'container'].includes(key)
    ? lifecycleContext(model.getValue(), line)
    : undefined;
  if (!context && !Object.hasOwn(references, key)) return [];
  const kind = context?.catalog ?? references[key];
  const stack = activeStack(model.getValue(), catalog);
  const platform = catalog.platforms.find((p) => p.value === context?.platform || p.name === context?.platform)?.value;
  if (kind === 'containers' && !platform) return [];
  const options =
    kind === 'rules'
      ? rulesFor(catalog.rules, key, stack)
      : kind === 'policies'
        ? policiesFor(catalog.policies, stack)
        : kind === 'stacks'
          ? catalog.stacks
          : (await lookup(kind, typed.replace(/^["']/, '').trim(), platform)).filter(
              (o) => kind !== 'actionStacks' || o.value !== stack,
            );
  return options.map(({ value, label }) => ({ start, label, insertText: JSON.stringify(value), detail: value }));
}

export function WorkflowYaml({
  expanded = false,
  document,
  onApply,
  onChange,
  onTargets,
}: {
  expanded?: boolean;
  document: ReturnType<typeof yamlDocument>;
  onApply: (definition: WorkflowDefinitionView) => void;
  onChange: (source?: string) => void;
  onTargets?: (targets?: YamlTargets) => void;
}) {
  const { source, initial, catalog, dirty, definition: next, issue, targets } = document;
  const [incoming, setIncoming] = useState<string>();
  const [fileError, setFileError] = useState<string>();
  const file = useRef<HTMLInputElement>(null);
  const { apiClient } = useApiClientContext();
  const client = useQueryClient();
  const monaco = useRef<Monaco>(null);
  const [model, setModel] = useState<editor.ITextModel>();
  const requested = dirty && targets ? JSON.stringify(targets) : undefined;
  useEffect(() => {
    if (!requested) {
      onTargets?.(undefined);
      return;
    }
    const timer = setTimeout(() => onTargets?.(JSON.parse(requested)), 275);
    return () => clearTimeout(timer);
  }, [requested, onTargets]);

  // Restrict suggestions to this model. Other YAML editors (including Compose)
  // must never see workflow resource names.
  useEffect(() => {
    const api = monaco.current;
    if (!api || !model) return;
    const completion = api.languages.registerCompletionItemProvider('yaml', {
      triggerCharacters: [' ', '[', ',', '.'],
      async provideCompletionItems(
        target: editor.ITextModel,
        position: IPosition,
        _: languages.CompletionContext,
        token: CancellationToken,
      ) {
        if (target !== model) return { suggestions: [] };
        const line = position.lineNumber;
        const content = model.getLineContent(line);
        const prefix = content.slice(0, position.column - 1);
        // Replace the rest of an ID or auto-closed quote, leaving list separators and comments intact.
        const tail = content.slice(position.column - 1).match(/^[-\w'".]*([ \t]*\}\}['"]?)?/)?.[0] ?? '';
        return {
          incomplete: true,
          suggestions: (
            await suggestions(model, line, prefix, catalog, async (key, q, platformId) => {
              if (q) await new Promise((resolve) => setTimeout(resolve, 275));
              if (token.isCancellationRequested) return [];
              try {
                const result = await client.fetchQuery({
                  ...resourceReadOptions(apiClient, 'lookupTargets', {
                    query: { kind: lookupKinds[key], q, platformId },
                  }),
                  staleTime: 15000,
                });
                return token.isCancellationRequested
                  ? []
                  : result.data.items.map((r) => ({ value: r.id, label: targetLabel(r) }));
              } catch {
                return [];
              }
            })
          ).map(({ start, ...item }) => ({
            ...item,
            insertText: prefix.endsWith(':') ? ' ' + item.insertText : item.insertText,
            kind: api.languages.CompletionItemKind.Value,
            range: {
              startLineNumber: line,
              endLineNumber: line,
              startColumn: start,
              endColumn: position.column + tail.length,
            },
          })),
        };
      },
    });
    return () => completion.dispose();
  }, [model, catalog, client, apiClient]);

  function change(value: string) {
    onChange(value === initial ? undefined : value);
    setFileError(undefined);
  }
  return (
    <section
      className={expanded ? 'flex min-h-full flex-col rounded-lg border' : 'min-w-0 overflow-hidden rounded-lg border'}
      aria-label="Workflow YAML">
      <div className="flex flex-wrap items-center gap-2 border-b p-2">
        <input
          hidden
          ref={file}
          type="file"
          accept=".yaml,.yml"
          aria-label="Workflow YAML file"
          onChange={async (event) => {
            const selected = event.target.files?.[0];
            event.target.value = '';
            if (!selected) return;
            if (selected.size > maxYamlBytes) return setFileError('Choose a YAML file up to 64 KiB.');
            try {
              const contents = await selected.text();
              if (file.current) setIncoming(contents);
            } catch {
              setFileError('Could not read the selected file.');
            }
          }}
        />
        <Button size="sm" type="button" variant="ghost" onClick={() => file.current?.click()}>
          <Upload />
          Import
        </Button>
        <Button size="sm" type="button" variant="ghost" onClick={() => downloadText('workflow.yaml', source)}>
          <Download />
          Export
        </Button>
        <Button
          size="sm"
          type="button"
          className="ml-auto"
          disabled={!dirty || !next}
          title={issue?.message ?? (!dirty ? 'Edit or import YAML before applying.' : undefined)}
          onClick={() => next && onApply(next)}>
          Apply YAML
        </Button>
      </div>
      <details className="border-b px-3 py-2 text-xs text-muted-foreground">
        <summary className="cursor-pointer">
          Ctrl + Space shows suggestions. Choose Apply YAML or Visual to review changes before saving.
        </summary>
        <p className="mt-2">
          Use a resource ID or a unique name. Steps wait for the previous step by default. Use needs: [] to start a
          parallel branch. Delay values are seconds. Comments are discarded when you apply.
        </p>
        <p className="mt-2">
          Under a Script step, add <code>inputs</code> and use Ctrl + Space to choose a declared input or a compatible
          output from an earlier dependency. Values are saved with the workflow. Do not enter secrets.
        </p>
        <pre className="mt-2 overflow-auto rounded-md bg-muted p-2">{`name: verify-release
parallelism: 2
steps:
  - id: check
    script: Smoke test
  - id: notify
    needs: [check]
    condition: Failure
    script: Report incident`}</pre>
      </details>
      {dirty && next?.enabled && (next.schedule || next.event) && (
        <p className="border-b px-3 py-2 text-xs">
          Automatic runs will be enabled when you save. Check the trigger in Config before saving.
        </p>
      )}
      <div data-field-error-target className={expanded ? 'min-h-72 flex-1' : undefined}>
        <MonacoEditor
          language="yaml"
          filename="workflow.yaml"
          yamlSchema={workflowYamlSchema}
          configureMonaco={(api) => {
            monaco.current = api;
          }}
          onModel={setModel}
          value={source}
          onValueChange={change}
          folding
          minHeight={expanded ? 288 : 400}
          fillHeight={expanded}
          options={{ ariaLabel: 'Workflow YAML', occurrencesHighlight: 'off', suggest: { showWords: false } }}
          diagnostics={issue?.lineNumber ? [{ lineNumber: issue.lineNumber, message: issue.message }] : []}
        />
      </div>
      {fileError ? (
        <div className="border-t p-3 text-xs text-destructive" role="alert">
          {fileError}
        </div>
      ) : (
        next && (
          <div className="border-t p-3 text-xs text-muted-foreground" role="status">
            {next.nodes.length} {next.nodes.length === 1 ? 'step' : 'steps'} ·{' '}
            {dirty ? 'Ready to apply' : 'In sync with visual editor'}
          </div>
        )
      )}
      <ConfirmDialog
        open={incoming !== undefined}
        onOpenChange={(open) => {
          if (!open) setIncoming(undefined);
        }}
        title="Import workflow YAML?"
        description="This replaces the editor text. Review the imported settings before applying them to this workflow."
        confirmLabel="Import YAML"
        onConfirm={() => {
          if (incoming !== undefined) change(incoming);
          setIncoming(undefined);
        }}
      />
    </section>
  );
}
