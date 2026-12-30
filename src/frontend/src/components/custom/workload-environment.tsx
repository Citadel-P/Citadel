import { useEffect, useMemo, useState } from 'react';
import { Braces, CircleHelp, Loader2, LockKeyhole, X } from 'lucide-react';
import type { editor as Monaco } from 'monaco-editor';
import { useApiClientContext } from '@/api/api-client-context';
import { invokeResource } from '@/api/dispatch';
import type { LookupResourceInfo, WorkloadSops } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { bindingEditorClass, highlightBindings, type BindingHighlight } from '@/lib/file-bindings';
import { MonacoEditor, MonacoToArrayEditor } from '@/lib/monaco';
import { requestErrorMessage } from '@/lib/request-error';
import { createEnvironmentParser } from '@/lib/utils';
import { FileEditorToolbar, WorkloadFileTabs } from './workload-file-editor';
import { LoadEnvironmentFile } from './load-environment-file';
import { VariableReferences } from './file-binding-review';

type Source = BindingHighlight['binding'] | undefined;

type Props = {
  value?: string[];
  saved?: string[] | null;
  names: string[];
  lookup?: LookupResourceInfo[];
  resource: 'deployment' | 'Service';
  disabled?: boolean;
  canLoad: boolean;
  sops?: WorkloadSops | null;
  savedPreview?: { actor: string; id: string; revision: string };
  onEncrypted?: (file: { path: string; content: string } | null) => void;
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
  canLoad,
  sops,
  savedPreview,
  onEncrypted,
  onChange,
}: Props) {
  const [expanded, setExpanded] = useState(false);
  const [showEncrypted, setShowEncrypted] = useState(!!sops?.content);
  const file = showEncrypted ? sops : null;
  const preview = file?.content ? undefined : savedPreview;
  const sources = useMemo(() => {
    const known = new Map<string, Source>(names.map((name) => [name, undefined]));
    for (const { name, binding } of lookup ?? []) if (binding) known.set(name, binding);
    return known;
  }, [names, lookup]);
  const items = useMemo(() => [...sources.keys()].sort(), [sources]);
  const lookupReady = lookup != null;
  const parse = useMemo(() => createEnvironmentParser(items, resource, lookupReady), [items, resource, lookupReady]);
  // Display saved shorthand as a reference without rewriting its case-insensitive mapping.
  const savedLines = new Set(saved);
  const originals = new Map<string, string>();
  const displayed = value.map((line) => {
    if (line.includes('=') || !savedLines.has(line) || line.trimStart().startsWith('#')) return line;
    const [reference] = parse(line).references;
    if (!reference) return line;
    const assignment = line + '=${' + reference.name + '}';
    originals.set(assignment, line);
    return assignment;
  });
  const canUpload = canLoad && !disabled && (!file || !!onEncrypted);
  const minHeight = expanded ? 500 : 150;
  return (
    <div role="group" aria-label="Environment editor" className="min-w-0 overflow-hidden rounded-md border">
      {sops && (
        <WorkloadFileTabs
          tabs={[
            { name: 'Environment', icon: Braces, selected: !file },
            { name: sops.path, icon: LockKeyhole, selected: !!file, encrypted: true, dirty: !!sops.content },
          ]}
          onSelect={(index) => setShowEncrypted(index === 1)}
        />
      )}
      <FileEditorToolbar
        className="bg-muted/15"
        expanded={expanded}
        environment={canUpload}
        toggle={!file || file.content || savedPreview ? () => setExpanded(!expanded) : undefined}>
        {file ? (
          <span className="text-muted-foreground">
            {file.content
              ? 'Read-only preview. Save, then connect an age credential in Bindings.'
              : file.credentialId
                ? 'Connected. All keys are added at deployment.'
                : 'Connect an age credential in Bindings.'}
          </span>
        ) : (
          <div className="flex items-center gap-1 text-xs text-muted-foreground">
            Literal values are visible in configuration and may appear in browser drafts. Use Bindings for secrets.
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
                  <code>{'$${NAME}'}</code> passes the placeholder literally.
                </p>
                <p>
                  <code>APP_NAME</code> is shorthand that ignores case when matching the binding.
                </p>
                <p>
                  <code>{'DB_PASSWORD=${POSTGRES_PASSWORD}'}</code> uses a binding under a different name.
                </p>
                {onEncrypted && (
                  <p>
                    Load .env also accepts one SOPS-encrypted file. Its keys are added directly to the container
                    environment.
                  </p>
                )}
              </TooltipContent>
            </Tooltip>
          </div>
        )}
        {canUpload && (
          <div className="ml-auto flex flex-wrap items-center gap-2">
            <LoadEnvironmentFile
              key={file ? 'encrypted' : 'environment'}
              value={value}
              onLoad={onChange}
              encryptedOnly={!!file}
              onEncrypted={
                onEncrypted &&
                ((upload) => {
                  onEncrypted(upload);
                  setShowEncrypted(true);
                })
              }
            />
            {file && onEncrypted && (
              <Button
                type="button"
                size="sm"
                variant="ghost"
                aria-label="Remove encrypted file"
                onClick={() => {
                  onEncrypted(null);
                  setShowEncrypted(false);
                }}>
                <X /> Remove
              </Button>
            )}
          </div>
        )}
      </FileEditorToolbar>
      <div className="border-t">
        {file ? (
          file.content || savedPreview ? (
            <EncryptedPreview
              resource={resource}
              key={preview ? [resource, preview.actor, preview.id, preview.revision].join(':') : 'upload'}
              upload={file.content}
              saved={preview}
              minHeight={minHeight}
            />
          ) : (
            <p className="px-3 py-4 text-xs text-muted-foreground">
              Saved file contents are private. Preview requires permission to manage this workload’s bindings.
            </p>
          )
        ) : (
          <MonacoToArrayEditor
            value={displayed}
            preserveLines
            language="key_value"
            className={bindingEditorClass}
            options={editorOptions}
            minHeight={minHeight}
            readOnly={disabled}
            completionMode="environment"
            completionItems={items}
            completionItemDetail="Citadel variable or secret"
            validateItem={(line) => parse(line).error}
            onChange={(edited = []) => {
              if (disabled) return;
              onChange(edited.map((line) => originals.get(line) ?? line));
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
        )}
      </div>
    </div>
  );
}

function EncryptedPreview({
  resource,
  upload,
  saved,
  minHeight,
}: {
  resource: Props['resource'];
  upload?: string | null;
  saved?: Props['savedPreview'];
  minHeight: number;
}) {
  const { apiClient } = useApiClientContext();
  const [content, setContent] = useState<string>();
  const [error, setError] = useState<string>();
  const { id, revision } = saved ?? {};
  // Keep the private read in this tab only, outside form drafts and the query cache.
  useEffect(() => {
    if (!id || !revision || error) return;
    const controller = new AbortController();
    const { signal } = controller;
    const read =
      resource === 'Service'
        ? invokeResource(apiClient, 'getSwarmServiceSopsFile', { id, revision }, { signal })
        : invokeResource(apiClient, 'getDeploymentSopsFile', { deploymentId: id, revision }, { signal });
    read
      .then(({ data }) => {
        if (signal.aborted) return;
        if (data?.revision === revision && data.content) setContent(data.content);
        else setError('Could not load the encrypted file.');
      })
      .catch((reason) => {
        if (!signal.aborted) setError(requestErrorMessage(reason));
      });
    return () => controller.abort();
  }, [apiClient, resource, id, revision, error]);

  if (error)
    return (
      <div role="alert" className="flex items-center gap-2 px-3 py-2 text-xs text-destructive">
        {error}
        <Button type="button" variant="outline" size="sm" onClick={() => setError(undefined)}>
          Retry
        </Button>
      </div>
    );
  const value = upload ?? content;
  if (value == null)
    return (
      <div role="status" className="flex items-center gap-2 px-3 py-4 text-xs text-muted-foreground">
        <Loader2 className="size-4 animate-spin" /> Loading encrypted file…
      </div>
    );
  return (
    <MonacoEditor
      value={value}
      readOnly
      language="key_value"
      options={{ ariaLabel: 'Encrypted environment file', links: false }}
      className={bindingEditorClass}
      minHeight={minHeight}
    />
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
        const binding = sources.get(name);
        if (binding) highlights.push({ lineNumber: index + 1, startColumn, endColumn: startColumn + length, binding });
      }
    });
    const rows = [...groups.values()].map((row) => ({
      ...row,
      binding: sources.get(row.key),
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
      defaultExpanded={rows.length <= 4}
      rows={rows}
      missingHint="You can save now. Check capitalization or add missing names in Bindings before deploying."
      goTo={(line) => {
        editor?.setPosition({ lineNumber: line, column: 1 });
        editor?.revealLineInCenter(line);
        editor?.focus();
      }}
    />
  );
}
