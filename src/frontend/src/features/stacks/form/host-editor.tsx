import {
  useImperativeHandle,
  type ReactNode,
  useState,
  useId,
  useRef,
  useLayoutEffect,
  useEffect,
  useEffectEvent,
  useMemo,
} from 'react';
import { useSetAtom } from 'jotai';
import type { editor as Monaco } from 'monaco-editor';
import { FileCode2, FileText, LockKeyhole } from 'lucide-react';
import type {
  HostFilesRequest,
  HostFilesView,
  LookupResourceInfo,
  PatchStackInput,
  SopsFile,
} from '@/api/generated/api.types';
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
import { DraftPreviewTabs } from './draft-preview';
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
      prior.encrypted ||= file.encrypted;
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
  draft,
  onAccessLost,
}: {
  platformId: string;
  stackId: string;
  path: string;
  applied: boolean;
  draft?: string;
  onAccessLost?: (error: unknown) => void;
}) {
  const { savePrivate } = useMutate('hostStackFiles', { meta: { suppressErrorToast: true } });
  const [file, setFile] = useState<File>();
  const [error, setError] = useState('');
  const load = useEffectEvent((signal: AbortSignal) =>
    savePrivate({ platformId, data: { action: 'Read', stackId, path }, params: { signal } })
      .then(({ data }) => {
        if (signal.aborted) return;
        const current = tabs(data.files).find((f) => f.path === path);
        if (draft != null) {
          if (!current || protectedRole(current) || current.content == null)
            setError('This file is unavailable for comparison.');
          else setFile(current);
        } else if (data.problem) setError(data.problem);
        else if (!data.changedFiles.includes(path)) setError('This file no longer differs from the saved version.');
        else if (!current || protectedRole(current) || (current.original == null && current.content == null))
          setError('No text comparison is available for this file.');
        else if (current.role === 'configs' && current.original == null)
          setError('Citadel does not store previous contents of host-mounted configuration files.');
        else setFile(current);
      })
      .catch((e) => {
        if (signal.aborted) return;
        if (!canShowCachedResource(e)) onAccessLost?.(e);
        setError(requestErrorMessage(e));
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
      title={
        draft != null
          ? 'Current host file → Draft'
          : applied
            ? 'Last deployed → Current host file'
            : 'Initial files → Current host file'
      }
      format="text"
      language={fileLanguage(file)}
      original={draft != null ? file.content : (file.original ?? '')}
      modified={draft ?? file.content ?? ''}
    />
  );
}

type EditorHandle = {
  save: (settings?: PatchStackInput) => Promise<void>;
  reset: () => void;
  failed: (error: unknown) => void;
};

// Only dirty/blocked transitions rerender FormBuilder. Keystrokes and
// original bytes stay inside this editor until the preview opens.
export function useHostEditor() {
  const ref = useRef<EditorHandle>(null);
  const [previewOpen, onPreviewChange] = useState(false);
  const [preview, setPreview] = useState<{ drafts: Map<string, Draft>; path?: string; updatedAt?: number }>();
  const [state, setState] = useState<'clean' | 'dirty' | 'blocked'>('clean');
  return {
    ref,
    setState,
    preview,
    setPreview,
    previewOpen,
    onPreviewChange,
    pendingChanges: state !== 'clean',
    saveDisabled: state === 'blocked',
    async save(settings?: PatchStackInput) {
      if (!ref.current || state !== 'dirty') throw new Error('Review the host files before saving.');
      await ref.current.save(settings);
    },
    reset() {
      ref.current?.reset();
    },
  };
}

type Controller = ReturnType<typeof useHostEditor>;

export function HostDraftPreview({
  controller,
  platformId,
  stackId,
  settings,
}: {
  controller: Controller;
  platformId: string;
  stackId: string;
  settings: ReactNode;
}) {
  const { onPreviewChange } = controller;
  useLayoutEffect(() => {
    onPreviewChange(true);
    return () => onPreviewChange(false);
  }, [onPreviewChange]);
  if (!controller.preview) return null;
  const { drafts: files, path } = controller.preview;
  return (
    <DraftPreviewTabs files={[...files.keys()]} initial={path} settings={settings}>
      {(selected) => (
        <HostFileDiff
          key={JSON.stringify([selected, controller.preview?.updatedAt])}
          platformId={platformId}
          stackId={stackId}
          path={selected}
          applied={false}
          draft={files.get(selected)?.content}
          onAccessLost={(error) => controller.ref.current?.failed(error)}
        />
      )}
    </DraftPreviewTabs>
  );
}

type Props = {
  controller: Controller;
  platformId: string;
  request: Pick<HostFilesRequest, 'stackId' | 'host' | 'project'>;
  preview?: HostFilesView;
  onInvalidPreview?: (message: string) => void;
  onReview?: (view?: HostFilesView) => void;
  sopsPanel?: ReactNode;
  sopsNames?: ReadonlyMap<string, string[]>;
  protectedFiles?: SopsFile[];
  pendingProtection?: boolean;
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
  controller,
  platformId,
  firstPath,
  request,
  preview,
  onInvalidPreview,
  onReview,
  sopsNames,
  sopsPanel,
  protectedFiles,
  pendingProtection,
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
  // A file replaced externally stays protected until the association is removed on Save.
  const isSops = (file: File) =>
    file.encrypted || protectedFiles?.some((input) => input.path === file.path || input.useAs === file.path);
  const editable =
    canView &&
    !!stackId &&
    writable &&
    !pendingProtection &&
    active?.writable &&
    !isSops(active) &&
    !protectedRole(active);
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
      .map((f) => ({ path: f.path, project: true, sopsNames: sopsNames?.get(f.path) }));
    return composeVariables(text, project, [], lookup);
  }, [active, text, files, lookup, sopsNames]);
  useEffect(() => {
    if (!variables || !editor?.getModel()) return;
    return highlightBindings(editor, variables.highlights, true);
  }, [editor, variables]);

  function failed(e: unknown) {
    if (!canShowCachedResource(e)) {
      setDrafts(new Map());
      setSnapshot(undefined);
      onReview?.();
      setOutcome('');
      setDenied(true);
      onInvalidPreview?.(requestErrorMessage(e));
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
        onReview?.(data);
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
        // A partial save or invalid Compose file can temporarily omit inputs.
        // Keep their drafts hidden and blocked until the same revisions return.
        setDrafts((previous) => {
          const protectedPaths = current.filter((f) => (protectedRole(f) || isSops(f)) && previous.has(f.path));
          if (!protectedPaths.length) return previous;
          const next = new Map(previous);
          for (const file of protectedPaths) next.delete(file.path);
          return next;
        });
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

  async function save(settings?: PatchStackInput) {
    if (!stackId || blocked || !dirty) throw new Error('Review the host files before saving.');
    setSaving(true);
    setLoaded(undefined);
    setOutcome('');
    try {
      const edits = [...drafts].map(([path, { revision, content }]) => ({ path, revision, content }));
      const { data } = await savePrivate({
        platformId,
        data: { action: 'Save', stackId, rowVersion, edits, ...(settings && { settings }) },
      });
      // A save returns fresh metadata without file bodies. Retire the old
      // editable text immediately, even if the follow-up private read fails.
      setSnapshot(data);
      onReview?.(data);
      const remaining = new Map(drafts);
      for (const path of data.saved) remaining.delete(path);
      setDrafts(remaining);
      const unsaved = [...remaining.keys()].filter((p) => !data.uncertain.includes(p));
      const summary = [
        data.problem,
        data.saved.length && 'Saved ' + data.saved.join(', '),
        unsaved.length && 'Unsaved ' + unsaved.join(', '),
        data.uncertain.length && 'Uncertain ' + data.uncertain.join(', '),
      ]
        .filter(Boolean)
        .join(' · ');
      setOutcome(summary);
      if (remaining.size || data.uncertain.length) {
        const detail = 'Check the host file results before retrying. Stack settings were not changed.';
        throw Object.assign(new Error(detail), { error: { detail } });
      }
      if (data.settingsError) {
        const detail = 'Host files saved. Stack settings were not saved. ' + data.settingsError;
        throw Object.assign(new Error(detail), { error: { detail } });
      }
    } catch (e) {
      if (!canShowCachedResource(e)) failed(e);
      reconcile();
      throw e;
    } finally {
      setSaving(false);
      setReload((n) => n + 1);
    }
  }

  function reset() {
    setDrafts(new Map());
    setOutcome('');
    setDenied(false);
    setReload((n) => n + 1);
  }
  const busy = saving || loading;
  const missing: string[] = [];
  const stale: string[] = [];
  for (const [key, draft] of drafts) {
    const file = files.find((f) => f.path === key);
    if (!file) missing.push(key);
    else if (!file.writable || isSops(file) || file.revision !== draft.revision) stale.push(key);
  }
  const blocked = !writable || busy || !!error || !!stale.length || !!missing.length;
  useImperativeHandle(controller.ref, () => ({ save, reset, failed }));
  const { setState, previewOpen, setPreview } = controller;
  useLayoutEffect(() => {
    if (!previewOpen || !dirty || !canView) return;
    setPreview({ drafts, path, updatedAt });
    return () => setPreview(undefined);
  }, [previewOpen, dirty, canView, drafts, path, updatedAt, setPreview]);
  useLayoutEffect(() => {
    setState(!dirty ? 'clean' : blocked ? 'blocked' : 'dirty');
    return () => setState('clean');
  }, [dirty, blocked, setState]);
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
      {!active && sopsPanel}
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
            }}
          />
          {sopsPanel}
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
            }>
            <span className="font-medium wrap-anywhere">{active.path}</span>
            {!active.present
              ? active.required
                ? 'Missing required file'
                : 'Optional file absent'
              : protectedRole(active)
                ? 'Contents unavailable for data mounts and secrets'
                : isSops(active)
                  ? 'SOPS · Read-only'
                  : pendingProtection
                    ? 'Save or reset SOPS changes before editing host files.'
                    : !stackId
                      ? 'Read-only until linked'
                      : !editable
                        ? ['configs', 'label_file'].includes(active.role)
                          ? 'Read-only configuration'
                          : 'Read-only · Editing requires Host file permission and a writable project directory.'
                        : null}
          </FileEditorToolbar>
          {text != null && !protectedRole(active) ? (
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
                completionMode={variables ? 'variable' : undefined}
                completionItems={variables && sopsNames ? [...sopsNames.values()].flat() : undefined}
                completionItemDetail="Verified project variable"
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
      {!!missing.length && (
        <p role="alert" className="text-destructive">
          The project no longer lists {missing.join(', ')}. Restore the file references on the host to recover your
          edits, or reset to discard them.
        </p>
      )}
      {!!stale.length && (
        <p role="alert" className="text-destructive">
          Changed on disk or no longer writable · {stale.join(', ')}. Use Preview to compare and copy your edits before
          resetting.
        </p>
      )}
      {dirty && (
        <p className="text-muted-foreground">
          Save Changes writes to the host without deploying. Live mounts and file watchers may react immediately.
        </p>
      )}
      {stackId && error && (
        <Button
          type="button"
          size="sm"
          variant="outline"
          disabled={busy}
          onClick={() => {
            setDenied(false);
            setReload((n) => n + 1);
          }}>
          Reload
        </Button>
      )}
    </div>
  );
}
