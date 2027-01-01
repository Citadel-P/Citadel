import { useEffect, useMemo, useRef, useState } from 'react';
import { Download, Upload } from 'lucide-react';
import type { Monaco } from '@monaco-editor/react';
import type { editor, IPosition } from 'monaco-editor';
import type { WorkflowDefinitionView } from '@/api/generated/api.types';
import { ConfirmDialog } from '@/components/custom/confirm-delete-dialog';
import { downloadText } from '@/components/custom/workload-file-editor';
import { Button } from '@/components/ui/button';
import { registry, singleton } from './nodes';
import { MonacoEditor } from '@/lib/monaco';
import {
  type Catalog,
  type YamlTargets,
  actions,
  activeStack,
  earlierSteps,
  policiesFor,
  fields,
  outcomes,
  rulesFor,
  maxYamlBytes,
  readWorkflowYaml,
  workflowYaml,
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
const flags = new Set<string>(
  Object.values(registry)
    .filter((s) => singleton(s.initial.kind))
    .map((s) => s.yaml),
);

function suggestions(prefix: string, previous: string, catalog: Catalog, model: editor.ITextModel) {
  const match = /^\s*(?:-\s+)?(\w+):\s*(.*)$/.exec(prefix);
  if (match) {
    const [, key, typed] = match;
    const start = prefix.length - typed.length + 1;
    if (Object.hasOwn(references, key)) {
      const kind = references[key];
      const options =
        kind === 'rules'
          ? rulesFor(catalog.rules, key, activeStack(model.getValue(), catalog))
          : kind === 'policies'
            ? policiesFor(catalog.policies, activeStack(model.getValue(), catalog))
            : catalog[kind];
      return options.map(({ value, label }) => ({
        start,
        label,
        insertText: JSON.stringify(value),
        detail: value,
      }));
    }
    const options: Record<string, string[]> = {
      condition: ['Success', 'Failure', 'Always'],
      outcome: ['Succeeded', 'Failed'],
      enabled: ['true', 'false'],
    };
    if (key === 'needs')
      options.needs = [
        '[]',
        ...earlierSteps(previous, prefix.trimStart().startsWith('-')).map((id) => JSON.stringify([id])),
      ];
    return Object.hasOwn(options, key)
      ? options[key].map((label) => ({ start, label, insertText: label, detail: key }))
      : [];
  }
  const indent = /^\s*(?:-\s+)?/.exec(prefix)?.[0] ?? '';
  const group = Array.from(previous.matchAll(/^(\w+):/gm)).at(-1)?.[1];
  const choices = !indent
    ? fields
    : group === 'schedule'
      ? ['cron', 'timeZone']
      : group === 'event'
        ? ['script', 'outcome']
        : group === 'alerts'
          ? outcomes
          : ['id', ...actions, 'needs', 'condition', 'at'];
  return choices.map((label) => ({
    start: indent.length + 1,
    label,
    insertText: label + ': ' + (flags.has(label) ? 'true' : ''),
    detail: 'Workflow field',
  }));
}

export function WorkflowYaml({
  definition,
  catalog,
  onApply,
  onDirtyChange,
  onTargets,
}: {
  definition: WorkflowDefinitionView;
  catalog: Catalog;
  onApply: (definition: WorkflowDefinitionView) => void;
  onDirtyChange: (dirty: boolean) => void;
  onTargets?: (targets?: YamlTargets) => void;
}) {
  const [draft, setDraft] = useState<{ initial: string; source: string }>();
  const [incoming, setIncoming] = useState<string>();
  const [fileError, setFileError] = useState<string>();
  const file = useRef<HTMLInputElement>(null);
  const monaco = useRef<Monaco>(null);
  const [model, setModel] = useState<editor.ITextModel>();
  const source = draft?.source ?? workflowYaml(definition, catalog);
  const {
    issue,
    definition: next,
    targets,
  } = useMemo(() => readWorkflowYaml(source, definition, catalog), [source, definition, catalog]);

  const dirty = !!draft;
  const { stacks, scripts, deployments, rules } = targets ?? {};
  useEffect(() => {
    if (!dirty) onTargets?.(undefined);
    else if (stacks !== undefined)
      onTargets?.({ stacks, scripts: !!scripts, deployments: !!deployments, rules: !!rules });
  }, [dirty, stacks, scripts, deployments, rules, onTargets]);

  // Restrict suggestions to this model. Other YAML editors (including Compose)
  // must never see workflow resource names.
  useEffect(() => {
    const api = monaco.current;
    if (!api || !model) return;
    const completion = api.languages.registerCompletionItemProvider('yaml', {
      triggerCharacters: [' '],
      provideCompletionItems(target: editor.ITextModel, position: IPosition) {
        if (target !== model) return { suggestions: [] };
        const line = position.lineNumber;
        const prefix = model.getLineContent(line).slice(0, position.column - 1);
        const previous = model.getValueInRange({
          startLineNumber: 1,
          startColumn: 1,
          endLineNumber: line,
          endColumn: 1,
        });
        return {
          suggestions: suggestions(prefix, previous, catalog, model).map(({ start, ...item }) => ({
            ...item,
            insertText: prefix.endsWith(':') ? ' ' + item.insertText : item.insertText,
            kind: api.languages.CompletionItemKind.Property,
            range: { startLineNumber: line, endLineNumber: line, startColumn: start, endColumn: position.column },
          })),
        };
      },
    });
    return () => completion.dispose();
  }, [model, catalog]);

  function change(value: string) {
    const initial = draft?.initial ?? source;
    const dirty = initial !== value;
    setDraft(dirty ? { initial, source: value } : undefined);
    onDirtyChange(dirty);
    setFileError(undefined);
  }
  return (
    <section className="min-w-0 overflow-hidden rounded-lg border" aria-label="Workflow YAML">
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
          disabled={!draft || !next}
          title={issue?.message ?? (!draft ? 'Edit or import YAML before applying.' : undefined)}
          onClick={() => next && onApply(next)}>
          Apply YAML
        </Button>
      </div>
      <details className="border-b px-3 py-2 text-xs text-muted-foreground">
        <summary className="cursor-pointer">
          Ctrl + Space shows suggestions. Apply YAML to review changes before saving.
        </summary>
        <p className="mt-2">
          Use a resource ID or a unique name. Steps wait for the previous step by default. Use needs: [] to start a
          parallel branch. Delay values are seconds. Comments are discarded when you apply.
        </p>
        <pre className="mt-2 overflow-auto rounded-md bg-muted p-2">{`name: Verify release
parallelism: 2
steps:
  - id: check
    script: Smoke test
  - id: notify
    needs: [check]
    condition: Failure
    script: Report incident`}</pre>
      </details>
      {draft && next?.enabled && (next.schedule || next.event) && (
        <p className="border-b px-3 py-2 text-xs">
          Automatic runs will be enabled when you save. Check the trigger in Config before saving.
        </p>
      )}
      <MonacoEditor
        language="yaml"
        filename="workflow.yaml"
        configureMonaco={(api) => {
          monaco.current = api;
        }}
        onModel={setModel}
        value={source}
        onValueChange={change}
        folding
        minHeight={400}
        options={{ ariaLabel: 'Workflow YAML', occurrencesHighlight: 'off' }}
        diagnostics={issue ? [issue] : []}
      />
      <div className="border-t p-3 text-xs" role="status">
        {fileError ? (
          <span className="text-destructive">{fileError}</span>
        ) : issue ? (
          <span className="text-destructive">
            Line {issue.lineNumber} · {issue.message}
          </span>
        ) : (
          <span className="text-muted-foreground">
            {next.nodes.length} {next.nodes.length === 1 ? 'step' : 'steps'} ·{' '}
            {draft ? 'Ready to apply' : 'In sync with visual editor'}
          </span>
        )}
      </div>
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
