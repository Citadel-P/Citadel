import { useState, useId, useRef, useLayoutEffect, useEffect, useEffectEvent, useMemo } from 'react';
import { useSetAtom } from 'jotai';
import type { editor as Monaco } from 'monaco-editor';
import { FileCode2, FileText, LockKeyhole } from 'lucide-react';
import type { HostFilesRequest, HostFilesView, LookupResourceInfo } from '@/api/generated/api.types';
import { StateBadge } from '@/components/custom/state-badge';
import {
  FileEditorPane,
  FileEditorToolbar,
  WorkloadFileTabs,
  languageFor,
  downloadText,
} from '@/components/custom/workload-file-editor';
import { Button } from '@/components/ui/button';
import { useWorkloadReconciliation } from '@/hooks/useWorkloadReconciliation';
import { composeVariables } from '@/lib/compose-files';
import { bindingEditorClass, highlightBindings } from '@/lib/file-bindings';
import { useDraftUnloadWarning } from '@/lib/form-drafts';
import { useMutate } from '@/lib/hooks';
import { MonacoEditor, MonacoDiff } from '@/lib/monaco';
import { canShowCachedResource, requestErrorMessage } from '@/lib/request-error';
import { dirtyHostStack } from './host-state';

type File = HostFilesView['files'][number];
type Draft = { revision: string; original: string; content: string };

const fileOptions = { occurrencesHighlight: 'off' } as const;
const isEnvironment = (file: File) => ['project', 'env_file'].includes(file.role);
const protectedRole = (file: File) => ['secrets', 'bind'].includes(file.role);

function tabs(files: File[]) {
  const paths = new Map<string, File>();
  for (const file of files) {
    const prior = paths.get(file.path);
    if (!prior) paths.set(file.path, { ...file });
    else {
      prior.required ||= file.required;
      prior.writable &&= file.writable;
      if (protectedRole(file) || (isEnvironment(file) && prior.role !== 'project' && !protectedRole(prior)))
        prior.role = file.role;
    }
  }
  return [...paths.values()];
}

function fileLanguage(file: File) {
  return file.role === 'compose' ? 'yaml' : isEnvironment(file) ? 'key_value' : languageFor(file.path);
}

// Mount only for the selected file. Replacing the component on a host change
// discards the old text before the next private read starts.
export function HostFileDiff({
  platformId,
  stackId,
  path,
  applied,
}: {
  platformId: string;
  stackId: string;
  path: string;
  applied: boolean;
}) {
  const { savePrivate } = useMutate('hostStackFiles', { meta: { suppressErrorToast: true } });
  const [file, setFile] = useState<File>();
  const [error, setError] = useState('');
  const load = useEffectEvent((signal: AbortSignal) =>
    savePrivate({ platformId, data: { action: 'Read', stackId, path }, params: { signal } })
      .then(({ data }) => {
        if (signal.aborted) return;
        const current = tabs(data.files).find((f) => f.path === path);
        if (data.problem) setError(data.problem);
        else if (!data.changedFiles.includes(path)) setError('This file no longer differs from the saved version.');
        else if (!current || protectedRole(current) || (current.original == null && current.content == null))
          setError('No text comparison is available for this file.');
        else if (current.role === 'configs' && current.original == null)
          setError('Citadel does not store previous contents of host-mounted configuration files.');
        else setFile(current);
      })
      .catch((e) => {
        if (!signal.aborted) setError(requestErrorMessage(e));
      }),
  );
  useLayoutEffect(() => {
    const controller = new AbortController();
    void load(controller.signal);
    return () => controller.abort();
  }, []);
  if (error) return <p role="alert">{error}</p>;
  if (!file) return <p role="status">Loading changes…</p>;
  return (
    <MonacoDiff
      title={applied ? 'Last deployed → Current host file' : 'Initial files → Current host file'}
      format="text"
      language={fileLanguage(file)}
      original={file.original ?? ''}
      modified={file.content ?? ''}
    />
  );
}

type Props = {
  platformId: string;
  request: Pick<HostFilesRequest, 'stackId' | 'host' | 'project'>;
  preview?: HostFilesView;
  onInvalidPreview?: (message: string) => void;
  firstPath: string;
  updatedAt?: number;
  rowVersion: number;
  canView: boolean;
  writable: boolean;
  lookup?: LookupResourceInfo[];
};

// Private bytes and drafts live only in this selection's mounted editor.
// A stack refresh rechecks the visible file, never all environment files.
export function HostEditor({
  platformId,
  firstPath,
  request,
  preview,
  onInvalidPreview,
  updatedAt,
  rowVersion,
  canView,
  writable,
  lookup,
}: Props) {
  const { stackId } = request;
  const scope = useId();
  const { savePrivate } = useMutate('hostStackFiles', { meta: { suppressErrorToast: true } });
  const reconcile = useWorkloadReconciliation('Stack', stackId ?? undefined);
  const [snapshot, setSnapshot] = useState(preview);
  const [selected, setSelected] = useState('');
  const [drafts, setDrafts] = useState(new Map<string, Draft>());
  const [expanded, setExpanded] = useState(false);
  const [editor, setEditor] = useState<Monaco.IStandaloneCodeEditor>();
  const [compare, setCompare] = useState(false);
  const [error, setError] = useState('');
  const [denied, setDenied] = useState(false);
  const [outcome, setOutcome] = useState('');
  const [saving, setSaving] = useState(false);
  const [reload, setReload] = useState(0);
  const [loaded, setLoaded] = useState<string>();
  const download = useRef(false);
  const setDirty = useSetAtom(dirtyHostStack);
  const dirty = drafts.size > 0;
  useDraftUnloadWarning(dirty);
  useLayoutEffect(() => {
    if (!stackId || !dirty) return;
    setDirty(stackId);
    return () => setDirty(undefined);
  }, [dirty, stackId, setDirty]);

  const files = useMemo(() => tabs(snapshot?.files ?? []), [snapshot]);
  const active = files.find((f) => f.path === selected) ?? files[0];
  const path = active?.path;
  const draft = path ? drafts.get(path) : undefined;
  const disk = canView && active && !protectedRole(active) ? active.content : undefined;
  const text = canView ? (draft?.content ?? disk) : undefined;
  const conflict = draft && (active?.revision !== draft.revision || !!outcome);
  const editable = canView && !!stackId && writable && active?.writable && !protectedRole(active);
  const changes = snapshot?.changedFiles ?? [];
  const readPath = !canView
    ? undefined
    : !active
      ? firstPath
      : !protectedRole(active) && (active.present || changes.includes(active.path))
        ? path
        : undefined;
  const variables = useMemo(() => {
    if (!active || active.role !== 'compose' || text == null) return;
    const project = files
      .filter((f) => f.present && f.role === 'project')
      .map((f) => ({ path: f.path, project: true }));
    return composeVariables(text, project, [], lookup);
  }, [active, text, files, lookup]);
  useEffect(() => {
    if (!variables || compare || !editor?.getModel()) return;
    return highlightBindings(editor, variables.highlights, true);
  }, [editor, variables, compare]);

  function failed(e: unknown) {
    if (!canShowCachedResource(e)) {
      setDrafts(new Map());
      setSnapshot(undefined);
      setDenied(true);
      onInvalidPreview?.(requestErrorMessage(e));
      setCompare(false);
    }
    setError(requestErrorMessage(e));
  }

  const readKey = JSON.stringify([updatedAt, reload, readPath]);
  const loading = !denied && !!(readPath || stackId) && readKey !== loaded;
  const read = useEffectEvent((signal: AbortSignal) => {
    if (!stackId && !readPath) return;
    const downloading = download.current;
    download.current = false;
    return savePrivate({
      platformId,
      data: { ...request, action: 'Read', path: readPath },
      params: { signal },
    })
      .then(({ data }) => {
        if (signal.aborted) return;
        if (!stackId && preview?.revision !== data.revision) {
          onInvalidPreview?.('Source files changed. Load the Compose file again before continuing.');
          setSnapshot(preview);
          return;
        }
        setError('');
        setSnapshot(data);
        // A file can become protected when the Compose definition changes.
        const current = tabs(data.files);
        // Reauthorize the selected file on download, including local drafts.
        if (
          downloading &&
          readPath &&
          text != null &&
          current.some((f) => f.path === readPath && f.content != null && !protectedRole(f))
        )
          downloadText(readPath, text);
        setDrafts(
          (previous) =>
            new Map([...previous].filter(([key]) => current.some((f) => f.path === key && !protectedRole(f)))),
        );
      })
      .catch((e) => {
        if (!signal.aborted) failed(e);
      })
      .finally(() => {
        if (!signal.aborted) setLoaded(readKey);
      });
  });
  useLayoutEffect(() => {
    if (saving || denied) return;
    const controller = new AbortController();
    void read(controller.signal);
    return () => controller.abort();
  }, [updatedAt, reload, readPath, saving, denied]);

  function edit(content: string) {
    const original = draft?.original ?? disk;
    if (!active || original == null || !editable || saving) return;
    if (original.includes('\r\n')) content = content.replace(/\r?\n/g, '\r\n');
    const next = new Map(drafts);
    if (content === original) next.delete(active.path);
    else next.set(active.path, { revision: draft?.revision ?? active.revision, original, content });
    setDrafts(next);
    setOutcome('');
  }

  async function save() {
    if (!stackId || saving || !dirty) return;
    setSaving(true);
    setLoaded(undefined);
    setOutcome('');
    try {
      const edits = [...drafts].map(([path, { revision, content }]) => ({ path, revision, content }));
      const { data } = await savePrivate({ platformId, data: { action: 'Save', stackId, rowVersion, edits } });
      const remaining = new Map(drafts);
      for (const path of data.saved) remaining.delete(path);
      setDrafts(remaining);
      const unsaved = [...remaining.keys()].filter((p) => !data.uncertain.includes(p));
      setOutcome(
        [
          data.problem,
          data.saved.length && 'Saved ' + data.saved.join(', '),
          unsaved.length && 'Unsaved ' + unsaved.join(', '),
          data.uncertain.length && 'Uncertain ' + data.uncertain.join(', '),
        ]
          .filter(Boolean)
          .join(' · '),
      );
      setCompare(false);
    } catch (e) {
      if (!canShowCachedResource(e)) failed(e);
      else setOutcome(requestErrorMessage(e) + ' Check these files before retrying · ' + [...drafts.keys()].join(', '));
    } finally {
      setSaving(false);
      reconcile();
    }
  }

  function reset() {
    if (dirty && !window.confirm('Discard all unsaved file edits and reload from the Docker host?')) return;
    setDrafts(new Map());
    setCompare(false);
    setOutcome('');
    setDenied(false);
    setReload((n) => n + 1);
  }
  const busy = saving || loading;
  const stale = [...drafts]
    .filter(([key, d]) => !files.some((f) => f.path === key && f.writable && f.revision === d.revision))
    .map(([key]) => key);
  return (
    <div className="space-y-2 text-xs">
      {snapshot?.problem && (
        <p role="alert" className="text-destructive">
          {snapshot.problem}
        </p>
      )}
      {loading && !active && <p role="status">Loading files…</p>}
      {error && (
        <p role="alert" className="text-destructive">
          {error}
        </p>
      )}
      {outcome && (
        <p role={dirty ? 'alert' : 'status'} className={dirty ? 'text-destructive' : undefined}>
          {outcome}
        </p>
      )}
      {!canView && <p>Private file access is required to open these files.</p>}
      {active && (
        <div className="overflow-hidden rounded-md border">
          <WorkloadFileTabs
            tabs={files.map((f) => ({
              name: f.path,
              icon: f.role === 'compose' ? FileCode2 : isEnvironment(f) ? LockKeyhole : FileText,
              selected: active === f,
              dirty: drafts.has(f.path),
              hint: !f.present ? 'Missing' : changes.includes(f.path) ? 'Changed on host' : undefined,
              status: changes.includes(f.path) && (
                <StateBadge
                  tone="warning"
                  value={drafts.has(f.path) ? 'Changed · Unsaved' : 'Changed'}
                  className="min-h-5 px-1.5 py-0"
                />
              ),
            }))}
            onSelect={(index) => {
              setSelected(files[index].path);
              setCompare(false);
            }}
          />
          <FileEditorToolbar
            expanded={expanded}
            toggle={text != null ? () => setExpanded(!expanded) : undefined}
            download={
              !busy && text != null
                ? () => {
                    download.current = true;
                    setReload((v) => v + 1);
                  }
                : undefined
            }
            actions={
              draft && (
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  onClick={() => {
                    setCompare(true);
                    setReload((v) => v + 1);
                  }}>
                  {conflict ? 'Compare with disk' : 'Preview'}
                </Button>
              )
            }>
            <span className="font-medium wrap-anywhere">{active.path}</span>
            {!active.present
              ? active.required
                ? 'Missing required file'
                : 'Optional file absent'
              : protectedRole(active)
                ? 'Contents unavailable for data mounts and secrets'
                : !stackId
                  ? 'Read-only until linked'
                  : !editable
                    ? ['configs', 'label_file'].includes(active.role)
                      ? 'Read-only configuration'
                      : 'Read-only · Editing requires administrator access and a writable file in a readWrite host directory'
                    : null}
          </FileEditorToolbar>
          {compare && (
            <Button type="button" size="sm" variant="ghost" onClick={() => setCompare(false)}>
              Back to editor
            </Button>
          )}
          {canView && compare && !busy && !error && !protectedRole(active) && draft ? (
            <MonacoDiff
              key={path}
              title="Current host file → Draft"
              format="text"
              language={fileLanguage(active)}
              original={disk ?? ''}
              modified={draft.content}
            />
          ) : !compare && text != null && !protectedRole(active) ? (
            <FileEditorPane
              editor={editor}
              expanded={expanded}
              references={
                variables && {
                  rows: variables.sources,
                  missingHint: 'Check project environment files and Stack bindings before deploying.',
                }
              }>
              {/* Monaco owns the live buffer while typing. Dispose private text on tab change or unmount. */}
              <MonacoEditor
                key={active.path + (draft?.revision ?? active.revision)}
                modelPath={'file:///citadel-' + encodeURIComponent(scope) + '/input'}
                keepCurrentModel={false}
                options={fileOptions}
                language={fileLanguage(active)}
                value={text}
                readOnly={!editable || saving}
                onValueChange={edit}
                onEditor={setEditor}
                minHeight={340}
                fillHeight={expanded}
                className={bindingEditorClass}
              />
            </FileEditorPane>
          ) : loading ? (
            'Loading…'
          ) : null}
        </div>
      )}
      {!!stale.length && (
        <p role="alert" className="text-destructive">
          Changed on disk or no longer writable · {stale.join(', ')}. Compare and copy your edits before reloading.
        </p>
      )}
      {stackId && (
        <div className="flex flex-wrap items-center gap-2">
          {dirty && (
            <Button type="button" size="sm" disabled={!writable || busy || !!error || !!stale.length} onClick={save}>
              Save to host
            </Button>
          )}
          <Button type="button" size="sm" variant="outline" disabled={busy} onClick={reset}>
            {stale.length || error ? 'Reload' : 'Reset'}
          </Button>
          <span className="text-muted-foreground">
            {dirty
              ? 'Saving won’t deploy. Live mounts and external watchers can react immediately.'
              : 'Save Changes updates Citadel settings only.'}
          </span>
        </div>
      )}
    </div>
  );
}
