import {
  cloneElement,
  useId,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
  type ReactElement,
  type ComponentProps,
} from 'react';
import {
  ArrowDown,
  ArrowUp,
  Boxes,
  Info,
  ChevronDown,
  FileCode2,
  FileText,
  Loader2,
  LockKeyhole,
  MoreHorizontal,
  Pencil,
  Plus,
  Trash2,
  Upload,
  CircleAlert,
  TriangleAlert,
} from 'lucide-react';
import {
  bindingEditorClass,
  highlightBindings,
  bindingReview,
  fileReferences as scanReferences,
} from '@/lib/file-bindings';
import type { ConfigFile, LookupResourceInfo, StackFileView } from '@/api/generated/api.types';
import { useApiClientContext } from '@/api/api-client-context';
import { invokeResource } from '@/api/dispatch';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { downloadText, languageFor, WorkloadFileTabs, FileEditorToolbar, FileEditorPane } from './workload-file-editor';
import { Switch } from '@/components/ui/switch';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import type { editor as Monaco } from 'monaco-editor';
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
} from '@/components/ui/dropdown-menu';
import { cn } from '@/lib/utils';
import { fileLocationError, WorkloadFileDialog } from './workload-file-dialog';
import {
  composeDestination,
  composeVariables,
  fileReferences,
  isEncryptedEnvironment,
  readWorkloadUploads,
  type EncryptedFileInputs,
} from '@/lib/compose-files';
import { MonacoEditor, MonacoDiff } from '@/lib/monaco';
import { notifyRequestError, requestErrorMessage } from '@/lib/request-error';

const interpolationHelp =
  'Use values from this file to resolve ${VARIABLE} in compose.yml. To pass values to a container, add the file to the service’s env_file. Turn off interpolation to use Citadel secrets.';
const privateFileHint = 'Opening this file requires the Reveal private env files permission.';

type Draft = StackFileView & { target?: string };
type Props = {
  managed?: boolean;
  host?: boolean;
  fileDraftStatus?: 'saving' | 'saved' | 'failed' | 'missing' | 'restoring';
  compose?: string;
  savedCompose?: string;
  bindings?: string[];
  lookup?: LookupResourceInfo[];
  saved?: Draft[];
  stackId?: string;
  git: boolean;
  canWrite: boolean;
  canWriteEnv?: boolean;
  canReveal: boolean;
  directory?: string;
  sops?: EncryptedFileInputs & { panel?: ReactNode };
  files: Draft[];
  change: (files: Draft[]) => void;
  children?: ReactElement<ComponentProps<typeof MonacoEditor>>;
};

// Both the editor and draft comparison open one authorized revision outside the query cache.
async function readStackFile(
  apiClient: ReturnType<typeof useApiClientContext>['apiClient'],
  stackId: string,
  revision: string,
  signal: AbortSignal,
  download = false,
) {
  const { data } = await invokeResource(
    apiClient,
    'getStackFiles',
    { stackId, query: { revision, download } },
    { signal },
  );
  const result = data[0];
  if (!signal.aborted && result?.revision === revision && result.content != null) return result;
}

export function FileDraftDiff({
  stackId,
  before,
  after,
}: {
  stackId: string;
  before?: StackFileView;
  after?: StackFileView;
}) {
  const { apiClient } = useApiClientContext();
  const [saved, setSaved] = useState<StackFileView>();
  const [error, setError] = useState('');
  const revision = before?.revision;
  useEffect(() => {
    if (!revision) return;
    const controller = new AbortController();
    readStackFile(apiClient, stackId, revision, controller.signal)
      .then((file) => {
        if (controller.signal.aborted) return;
        if (file) setSaved(file);
        else setError('The saved file revision is unavailable.');
      })
      .catch((e) => {
        if (!controller.signal.aborted) setError(requestErrorMessage(e));
      });
    return () => controller.abort();
  }, [apiClient, stackId, revision]);

  if (error) return <p role="alert">{error}</p>;
  if (revision && !saved) return <p role="status">Loading changes…</p>;
  const original = saved?.content ?? before?.content ?? '';
  const modified = after?.content ?? (after?.revision === revision && revision ? original : undefined);
  if (after && modified == null) return <p role="alert">Re-enter the file contents to preview this change.</p>;
  const file = (after ?? before)!;
  const bindingsChanged = after?.bindings && JSON.stringify(after.bindings) !== JSON.stringify(saved?.bindings ?? []);
  return (
    <>
      {bindingsChanged && <p>File bindings changed.</p>}
      <MonacoDiff
        title={!before ? 'Added file' : !after ? 'Removed file' : 'Saved file → Draft'}
        format="text"
        language={file.kind === 'Environment' ? 'key_value' : languageFor(file.path)}
        original={original}
        modified={modified ?? ''}
      />
    </>
  );
}

export function StackFiles({
  managed = false,
  host = false,
  fileDraftStatus,
  compose,
  savedCompose,
  bindings = [],
  lookup,
  saved = [],
  stackId,
  git,
  canWrite: writable,
  canWriteEnv = false,
  canReveal,
  directory,
  sops,
  files,
  change,
  children,
}: Props) {
  const composePath = host ? 'compose.yaml' : 'compose.yml';
  const fileLimit = host ? 63 : 64;
  const interpolationHint = host
    ? 'Use this file to resolve ${VARIABLE} in Compose. To pass values to a container, add the file to the service’s env_file.'
    : interpolationHelp;
  const { apiClient } = useApiClientContext();
  const scope = useId();
  const [models] = useState(() => new Map<string, { dispose: () => void }>());
  const [ids, setIds] = useState<string[]>([]);
  useEffect(
    () => () => {
      models.forEach((m) => m.dispose());
      models.clear();
    },
    [models],
  );
  const [selection, select] = useState<number>();
  const [opened, setOpened] = useState<Record<string, StackFileView>>({});
  const [requested, setRequested] = useState<string>();
  const [failedRead, setFailedRead] = useState<string>();
  const unreadRevision = (item?: Draft) =>
    stackId &&
    item?.revision &&
    item.content == null &&
    !opened[item.revision] &&
    (item.kind !== 'Environment' || canReveal)
      ? item.revision
      : undefined;
  // Writers can replace a private file without reading its saved contents.
  const isLocked = (item?: Draft) => item?.kind === 'Environment' && !canReveal && !(writable && canWriteEnv);
  // Git has no Compose editor. Prefer .env without changing interpolation order.
  const envIndex = git ? files.findIndex((f) => f.path === '.env') : -1;
  const defaultIndex = children ? -1 : Math.max(0, envIndex);
  const selectedIndex = selection != null && selection < files.length ? selection : defaultIndex;
  const selectedFile = files[selectedIndex];
  const unread = unreadRevision(selectedFile);
  const autoOpen = git && writable && canWriteEnv && canReveal && selectedFile?.kind === 'Environment';
  const active = isLocked(selectedFile) || (unread && !autoOpen && unread !== requested) ? -1 : selectedIndex;
  const revision = active >= 0 && unread !== failedRead ? unread : undefined;
  useEffect(() => {
    if (!stackId || !revision) return;
    const controller = new AbortController();
    const { signal } = controller;
    // Skip a selection discarded during mount before issuing an audited private read.
    queueMicrotask(async () => {
      if (signal.aborted) return;
      try {
        const result = await readStackFile(apiClient, stackId, revision, signal);
        if (signal.aborted) return;
        if (result) setOpened((old) => ({ ...old, [revision]: result }));
        else setFailedRead(revision);
      } catch (e) {
        if (signal.aborted) return;
        setFailedRead(revision);
        notifyRequestError(e);
      }
    });
    return () => controller.abort();
  }, [apiClient, stackId, revision]);
  const [editor, setEditor] = useState<Monaco.IStandaloneCodeEditor>();
  const [dialog, setDialog] = useState<'Config' | 'Environment' | 'rename'>();
  const [expanded, setExpanded] = useState(false);
  const [error, setError] = useState('');
  const nextId = useRef(0);
  const expected = useRef<(typeof references)[number] | null>(null);
  const replacement = useRef<Draft | null>(null);
  const upload = useRef<HTMLInputElement>(null);
  const downloadRequest = useRef<AbortController | null>(null);
  useEffect(
    () => () => {
      downloadRequest.current?.abort();
    },
    [],
  );
  const references = useMemo(() => fileReferences(compose ?? '', saved), [compose, saved]);
  const {
    sources,
    diagnostics,
    highlights: composeHighlights,
  } = useMemo(
    () =>
      composeVariables(
        compose ?? '',
        files.map((item) => ({
          ...item,
          content: item.content ?? opened[item.revision ?? '']?.content,
          sopsNames: sops?.names?.get(item.path),
        })),
        bindings,
        lookup,
      ),
    [compose, files, bindings, opened, lookup, sops?.names],
  );
  const logical = (path: string) => composeDestination(path, sops);
  const missing = references.filter(
    (r) => !r.optional && !files.some((f) => r.path === logical(f.path) && r.kind === f.kind),
  );
  const file = files[active];
  const canWrite = writable && (!git || canWriteEnv);
  const missingBody = file && !file.revision && file.content == null;
  const savedVersion = missingBody && saved.find((item) => item.path === file.path && item.kind === file.kind);
  const displayPath = file && git ? `${directory || '.'}/${file.path}` : file?.path;
  const environment = file?.kind === 'Environment';
  const fileIds = files.map((item, index) => item.revision ?? ids[index] ?? String(index));
  const originalFiles = fileIds.map((id) => saved.find((f) => f.revision === id));
  const retained = saved.filter((item) => originalFiles.includes(item));
  const order = originalFiles.filter((item) => item !== undefined);
  const changed = files.map((item, index) => {
    const previous = originalFiles[index];
    if (!previous) return true;
    const revealed = opened[previous.revision ?? ''];
    return (
      previous.path !== item.path ||
      previous.target !== item.target ||
      previous.project !== item.project ||
      (item.content != null && item.content !== (previous.content ?? revealed?.content)) ||
      (item.bindings != null &&
        JSON.stringify(item.bindings) !== JSON.stringify(previous.bindings ?? revealed?.bindings ?? [])) ||
      order.indexOf(previous) !== retained.indexOf(previous)
    );
  });
  const issues = files.map((item, index) =>
    fileLocationError(
      item,
      files.filter((_, i) => i !== index),
      composePath,
    ),
  );
  const services = [
    ...new Set(
      references.filter((r) => file && r.path === logical(file.path) && r.kind === file.kind).map((r) => r.service),
    ),
  ];
  const language = !file ? 'yaml' : environment ? 'key_value' : languageFor(file.path);
  const modelId = file ? fileIds[active] : 'compose.yaml';
  const editorProps = {
    onEditor: setEditor,
    minHeight: file ? 176 : 340,
    fillHeight: expanded,
    className: bindingEditorClass,
    modelPath: 'file:///citadel-' + encodeURIComponent(scope) + '/' + modelId,
    onModel: (model: { dispose: () => void }) => {
      models.set(modelId, model);
    },
  };
  const revealed = opened[file?.revision ?? ''];
  const content = file?.content ?? revealed?.content ?? (file && !file.revision ? '' : undefined);
  const encrypted = file && isEncryptedEnvironment(file, content, sops);
  const editable =
    canWrite && (!environment || canWriteEnv) && (!encrypted || (!sops?.restricted && (!stackId || canReveal)));
  const links = useMemo(() => file?.bindings ?? revealed?.bindings ?? [], [file?.bindings, revealed?.bindings]);
  const review = useMemo(
    () =>
      bindingReview(
        scanReferences(host || encrypted ? '' : (content ?? ''), environment),
        host ? [] : (lookup ?? []),
        links,
        !host && environment && !file?.project,
      ),
    [host, encrypted, content, environment, lookup, links, file?.project],
  );
  // Color the original text without changing its width, cursor positions or clipboard value.
  useEffect(() => {
    if (!editor?.getModel()) return;
    const references = file
      ? review.rows
          .filter((row) => row.linked)
          .flatMap((row) =>
            row.occurrences.map(({ lineNumber, startColumn }) => ({
              lineNumber,
              startColumn,
              endColumn: startColumn + row.name.length + 3,
              binding: row.proposed,
            })),
          )
      : composeHighlights;
    return highlightBindings(editor, references, !file);
  }, [editor, file, review, composeHighlights]);
  const patch = (changes: Partial<Draft>) => {
    select(active);
    change(files.map((item, i) => (i === active ? { ...item, ...changes } : item)));
  };
  const add = (items: Draft[]) => {
    if (!items.length) return;
    if (!managed && !canWriteEnv && items.some((item) => item.kind === 'Environment')) {
      setError('Editing private environment files requires permission to write Stack bindings.');
      return;
    }
    const all = [...files];
    if (files.length + items.length > fileLimit) {
      setError(`Attach at most ${fileLimit} files.`);
      return;
    }
    for (const item of items) {
      if (managed) {
        item.kind = 'Config';
        item.target ??= '/etc/' + item.path;
      }
      if (
        item.kind === 'Environment' &&
        item.path === '.env' &&
        !all.some((f) => f.project) &&
        !isEncryptedEnvironment(item)
      )
        item.project = true;
      const issue = fileLocationError(item, all, composePath);
      if (issue) {
        setError(item.path + ' — ' + issue);
        return;
      }
      all.push(item);
    }
    setIds([...fileIds, ...items.map(() => 'draft-' + nextId.current++)]);
    change(all);
    selectFile(files.length);
    setError('');
  };
  const move = (to: number) => {
    const order = [...fileIds];
    order.splice(to, 0, ...order.splice(active, 1));
    setIds(order);
    const next = files.slice();
    next.splice(to, 0, ...next.splice(active, 1));
    change(next);
    select(to);
  };
  function selectFile(index: number, item = files[index]) {
    select(index);
    setRequested(unreadRevision(item));
    setFailedRead(undefined);
  }
  async function authorizeDownload(revision: string) {
    if (!stackId) return;
    downloadRequest.current?.abort();
    const controller = new AbortController();
    downloadRequest.current = controller;
    try {
      return await readStackFile(apiClient, stackId, revision, controller.signal, true);
    } catch (e) {
      if (!controller.signal.aborted) notifyRequestError(e);
    }
  }

  const editorVisible = file ? content != null : !!children;
  const pickFiles = () => {
    expected.current = null;
    replacement.current = null;
    if (upload.current) {
      upload.current.multiple = true;
      upload.current.click();
    }
  };
  const downloadFile = async () => {
    if (file && content != null) {
      // Reauthorize saved private content and audit the download.
      // Keep unsaved edits in the downloaded copy.
      if (file.kind === 'Environment' && file.revision && (await authorizeDownload(file.revision)) == null) return;
      downloadText(file.path, content);
    } else if (!file && compose != null) {
      downloadText(composePath, compose);
    }
  };
  return (
    <div className="min-w-0 space-y-3">
      <div
        className={cn(
          'flex flex-wrap items-center justify-between gap-2',
          !git && (children || files.length > 0) && 'border-b pb-3',
        )}>
        {git ? (
          <h4 className="flex items-center gap-2 text-sm font-medium">
            <LockKeyhole aria-hidden className="size-4 text-primary" />
            Private environment files
          </h4>
        ) : (
          <span className="text-sm text-muted-foreground">
            {managed
              ? 'Mount read-only configuration files in the container.'
              : host
                ? 'Add environment and configuration files referenced by this project.'
                : 'Manage Compose, environment and configuration files.'}
          </span>
        )}
        {canWrite && (
          <div className="flex flex-wrap gap-2">
            {!git && canWriteEnv ? (
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button type="button" variant="outline" size="sm" aria-label="Add file menu">
                    <Plus /> Add file <ChevronDown />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  <DropdownMenuItem onSelect={() => setDialog('Environment')}>
                    <LockKeyhole />
                    <div>
                      Environment file
                      <p className="text-xs text-muted-foreground">
                        {host ? 'Compose or service environment' : 'Private variables and credentials'}
                      </p>
                    </div>
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => setDialog('Config')}>
                    <FileText />
                    <div>
                      Configuration file
                      <p className="text-xs text-muted-foreground">
                        {host ? 'Configuration referenced by Compose' : 'Text visible to Stack readers'}
                      </p>
                    </div>
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onSelect={pickFiles}>
                    <Upload /> Upload files
                  </DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            ) : (
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => setDialog(git ? 'Environment' : 'Config')}>
                <Plus /> {git ? 'Add environment file' : 'Add configuration file'}
              </Button>
            )}
            <input
              type="file"
              multiple
              hidden
              ref={upload}
              onChange={async (event) => {
                const input = event.currentTarget;
                const picked = Array.from(input.files ?? []);
                const reference = expected.current;
                const replace = replacement.current;
                replacement.current = null;
                expected.current = null;
                input.value = '';
                if (!picked.length || (replace && (active < 0 || !editable || file !== replace || picked.length !== 1)))
                  return;
                const items = await readWorkloadUploads(picked, {
                  fileLimit,
                  existing: files.length,
                  replacing: !!replace,
                  managed,
                  host,
                  git,
                  references,
                  reference,
                  sops,
                });
                if (upload.current !== input) return;
                if (typeof items === 'string') setError(items);
                else if (replace) {
                  setError('');
                  patch({ content: items[0].content, bindings: [] });
                } else add(items);
              }}
            />
            {(git || !canWriteEnv) && (
              <Button type="button" variant="outline" size="sm" onClick={pickFiles}>
                <Upload />
                Upload files
              </Button>
            )}
          </div>
        )}
      </div>
      {fileDraftStatus && fileDraftStatus !== 'missing' && (
        <p
          className={cn(
            'flex items-center gap-2 text-xs',
            fileDraftStatus === 'failed' ? 'text-status-warning-foreground' : 'text-muted-foreground',
          )}>
          <LockKeyhole className="size-3.5 shrink-0" />
          {fileDraftStatus === 'failed'
            ? 'Private edits are only in memory. Save or download the files before leaving.'
            : fileDraftStatus === 'restoring'
              ? 'Restoring private edits…'
              : fileDraftStatus === 'saving'
                ? 'Saving private edits in this tab…'
                : 'Private edits are encrypted in this tab. Save before closing it or signing out.'}
        </p>
      )}
      {dialog && canWrite && (dialog !== 'rename' || (file && editable)) && (
        <WorkloadFileDialog
          managed={managed}
          host={host}
          environment={dialog === 'rename' ? environment : dialog === 'Environment'}
          initial={dialog === 'rename' ? file : undefined}
          others={dialog === 'rename' ? files.filter((_, i) => i !== active) : files}
          onClose={() => setDialog(undefined)}
          onSave={(location) => {
            if (dialog === 'rename') patch(location);
            else add([{ ...location, kind: dialog, content: '', project: false }]);
            setDialog(undefined);
          }}
        />
      )}
      {!children && !files.length && sops?.panel}
      {missing.map((r, i) => (
        <div key={i} className="flex flex-wrap items-center gap-2 break-all text-sm text-muted-foreground">
          {r.dynamic ? 'Checked at deploy time' : 'Service ' + r.service + ' needs'} {r.path}
          {canWrite && (r.kind !== 'Environment' || canWriteEnv) && !r.dynamic && (
            <>
              <Button
                type="button"
                size="sm"
                variant="outline"
                onClick={() => {
                  expected.current = r;
                  replacement.current = null;
                  if (upload.current) {
                    upload.current.multiple = false;
                    upload.current.click();
                  }
                }}>
                Upload
              </Button>
              <Button
                type="button"
                size="sm"
                variant="outline"
                onClick={() => add([{ path: r.path, kind: r.kind, project: false, content: '' }])}>
                Add file
              </Button>
            </>
          )}
        </div>
      ))}
      {error && (
        <p role="alert" className="break-all text-sm text-destructive">
          {error}
        </p>
      )}

      {(children || files.length > 0) && (
        <div className="min-w-0 overflow-hidden rounded-md border">
          <WorkloadFileTabs
            onSelect={(index) => selectFile(children ? index - 1 : index)}
            tabs={[...(children ? [-1] : []), ...files.map((_, i) => i)].map((i) => {
              const item = files[i];
              const name = item?.path || (item ? 'Untitled' : composePath);
              const dirty = item ? changed[i] : savedCompose !== undefined && compose !== savedCompose;
              const Icon = !item ? FileCode2 : item.kind === 'Environment' ? LockKeyhole : FileText;
              const selected = item ? active === i : !file;
              const locked = isLocked(item);
              const stale = managed && lookup && item?.bindings?.some(review.sourceChanged);

              return {
                name,
                icon: Icon,
                selected,
                dirty,
                disabled: locked,
                hint: locked ? privateFileHint : undefined,
                status:
                  item && !item.revision && item.content == null ? (
                    <TriangleAlert aria-label="File contents needed" className="size-3.5 text-status-warning" />
                  ) : issues[i] ? (
                    <CircleAlert aria-label="Invalid path" className="size-3.5 text-destructive" />
                  ) : stale ? (
                    <TriangleAlert aria-label="Review variable references" className="size-3.5 text-status-warning" />
                  ) : null,
              };
            })}
          />
          {sops?.panel}
          <FileEditorToolbar
            environment={environment}
            expanded={expanded}
            toggle={editorVisible ? () => setExpanded(!expanded) : undefined}
            download={editorVisible ? downloadFile : undefined}
            actions={
              file &&
              editable && (
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <Button type="button" variant="ghost" size="icon-sm" aria-label="File actions" title="File actions">
                      <MoreHorizontal />
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end">
                    <DropdownMenuItem disabled={encrypted} onSelect={() => setDialog('rename')}>
                      <Pencil />
                      {managed ? 'Edit file location' : 'Rename'}
                    </DropdownMenuItem>
                    {files.length > 1 && (
                      <>
                        <DropdownMenuItem disabled={active === 0} onSelect={() => move(active - 1)}>
                          <ArrowUp />
                          Move earlier
                        </DropdownMenuItem>
                        <DropdownMenuItem disabled={active === files.length - 1} onSelect={() => move(active + 1)}>
                          <ArrowDown />
                          Move later
                        </DropdownMenuItem>
                      </>
                    )}
                    <DropdownMenuSeparator />
                    <DropdownMenuItem
                      variant="destructive"
                      onSelect={() => {
                        setRequested(undefined);
                        setFailedRead(undefined);
                        setIds(fileIds.filter((_, i) => i !== active));
                        change(files.filter((_, i) => i !== active));
                        select(children ? -1 : Math.max(0, active - 1));
                      }}>
                      <Trash2 />
                      Remove file
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              )
            }>
            {file ? (
              <>
                <div className="flex min-w-0 items-center gap-1">
                  <span className="truncate font-mono" title={displayPath}>
                    {displayPath}
                  </span>
                  {editable && !encrypted && (
                    <Button
                      type="button"
                      size="icon-xs"
                      variant="ghost"
                      aria-label={managed ? 'Edit file location' : 'Rename file'}
                      title={managed ? 'Edit file location' : 'Rename file'}
                      onClick={() => setDialog('rename')}>
                      <Pencil />
                    </Button>
                  )}
                </div>
                <Badge
                  variant="secondary"
                  className="font-normal"
                  title={
                    environment || host
                      ? undefined
                      : `Visible to ${managed ? 'workload' : 'Stack'} readers. Keep credentials out of this file.`
                  }>
                  {environment ? (
                    <>
                      <LockKeyhole /> {encrypted ? 'SOPS · Read-only' : 'Private'}
                    </>
                  ) : (
                    <>
                      <FileText /> Configuration
                    </>
                  )}
                </Badge>
                {encrypted && editable && (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={() => {
                      expected.current = null;
                      replacement.current = file;
                      if (upload.current) {
                        upload.current.multiple = false;
                        upload.current.click();
                      }
                    }}>
                    <Upload /> Replace encrypted file
                  </Button>
                )}
                {file.target && <span className="break-all font-mono text-muted-foreground">→ {file.target}</span>}
                {services.length > 0 && (
                  <Badge
                    variant="outline"
                    className="max-w-full gap-1.5 border-primary/20 bg-primary/5 font-normal text-primary">
                    <Boxes className="shrink-0" />
                    <span className="truncate" title={services.join(', ')}>
                      Used by {services.join(', ')}
                    </span>
                  </Badge>
                )}
              </>
            ) : children ? (
              <span className="font-medium">
                Compose file <span className="text-destructive">*</span>
              </span>
            ) : git && unread ? (
              <Button
                type="button"
                size="sm"
                variant="outline"
                className="max-w-full"
                onClick={() => selectFile(selectedIndex)}>
                <span className="truncate">Open {selectedFile.path}</span>
              </Button>
            ) : (
              <span className="text-muted-foreground">
                {isLocked(selectedFile) ? privateFileHint : 'Select a file to view its contents.'}
              </span>
            )}
            {environment && (
              <div className="ml-auto flex items-center gap-1">
                <label htmlFor={scope + '-project'} className="flex items-center gap-2">
                  <Switch
                    id={scope + '-project'}
                    aria-describedby={scope + '-project-help'}
                    checked={file.project}
                    disabled={!editable}
                    onCheckedChange={(project) => patch({ project })}
                  />
                  Compose interpolation
                </label>
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      type="button"
                      size="icon-xs"
                      variant="ghost"
                      className="text-muted-foreground"
                      aria-label="About Compose interpolation">
                      <Info />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent>{interpolationHint}</TooltipContent>
                </Tooltip>
                <span className="sr-only" id={scope + '-project-help'}>
                  {interpolationHint}
                </span>
              </div>
            )}
          </FileEditorToolbar>
          {missingBody && fileDraftStatus !== 'restoring' && (
            <div className="flex items-center gap-2 px-3 pb-2 text-sm text-status-warning-foreground">
              Unsaved contents unavailable in this tab. Re-enter them before saving.
              {editable && savedVersion && (
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={() => {
                    change(files.map((item, index) => (index === active ? savedVersion : item)));
                    selectFile(active, savedVersion);
                  }}>
                  Restore saved version
                </Button>
              )}
            </div>
          )}
          {managed && lookup && review.rows.some((row) => row.stale) && (
            <p role="status" className="px-3 pb-2 text-xs text-status-warning-foreground">
              A linked variable is missing or changed. Review Variable references below before deploying.
            </p>
          )}
          {issues[active] && (
            <p role="alert" className="px-3 pb-2 text-sm text-destructive">
              {issues[active]}
            </p>
          )}
          {file && content == null && (
            <div className="flex flex-wrap items-center justify-center gap-3 border-t bg-muted/20 p-6 text-sm">
              {unread ? (
                failedRead !== unread ? (
                  <p role="status" className="flex items-center gap-2 text-muted-foreground">
                    <Loader2 className="size-4 animate-spin" /> Loading file…
                  </p>
                ) : (
                  <>
                    <p role="alert">Couldn’t load this file.</p>
                    <Button type="button" size="sm" variant="outline" onClick={() => selectFile(active)}>
                      Retry
                    </Button>
                  </>
                )
              ) : (
                environment && (
                  <p className="flex items-center gap-2 text-muted-foreground">
                    <LockKeyhole className="size-4" />
                    You don’t have permission to view this private file.
                  </p>
                )
              )}
              {editable && !encrypted && !unread && (
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={() => {
                    setIds(fileIds);
                    patch({ content: '', revision: undefined, bindings: undefined });
                  }}>
                  Replace contents
                </Button>
              )}
            </div>
          )}
          {editorVisible && (
            <FileEditorPane
              key={modelId}
              expanded={expanded}
              editor={editor}
              references={{
                rows: file ? review.rows : sources,
                links,
                editable: editable && !host && !encrypted,
                change: (bindings) => patch({ bindings }),
              }}>
              {file ? (
                <MonacoEditor
                  key={modelId}
                  {...editorProps}
                  readOnly={!editable || encrypted}
                  language={language}
                  value={content}
                  diagnostics={review.diagnostics}
                  completionMode="variable"
                  completionItems={review.items}
                  variableDetail={review.detail}
                  onValueChange={(text) => {
                    if (editable && !encrypted) patch({ content: text, bindings: links });
                  }}
                />
              ) : (
                children &&
                cloneElement(children, {
                  ...editorProps,
                  diagnostics: [...diagnostics, ...(children.props.diagnostics ?? [])],
                })
              )}
            </FileEditorPane>
          )}
        </div>
      )}
    </div>
  );
}

export function ManagedFiles({
  lookup,
  files,
  saved,
  disabled,
  onChange,
}: {
  lookup?: LookupResourceInfo[];
  files?: ConfigFile[] | null;
  saved?: ConfigFile[] | null;
  disabled: boolean;
  onChange: (files: ConfigFile[]) => void;
}) {
  return (
    <StackFiles
      managed
      lookup={lookup}
      saved={(saved ?? []).map((f) => ({ ...f, kind: 'Config', project: false }))}
      canWrite={!disabled}
      canReveal={false}
      git={false}
      files={(files ?? []).map((f) => ({ ...f, kind: 'Config', project: false }))}
      change={(items) =>
        onChange(
          items.map(({ path, target, revision, content, bindings }) => ({
            path,
            target: target ?? '',
            revision,
            content,
            bindings,
          })),
        )
      }
    />
  );
}
