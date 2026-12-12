import {
  cloneElement,
  useId,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactElement,
  type ComponentProps,
} from 'react';
import {
  ArrowDown,
  ArrowUp,
  Boxes,
  Info,
  Download,
  ChevronDown,
  FileCode2,
  FileText,
  Loader2,
  LockKeyhole,
  Maximize2,
  Minimize2,
  MoreHorizontal,
  Pencil,
  Plus,
  Trash2,
  Upload,
  CircleAlert,
  TriangleAlert,
} from 'lucide-react';
import { VariableReferences } from './file-binding-review';
import { bindingLabel, bindingReview, fileReferences as scanReferences } from '@/lib/file-bindings';
import type { ConfigFile, LookupResourceInfo, StackFileView } from '@/api/generated/api.types';
import { useApiClientContext } from '@/api/api-client-context';
import { invokeResource } from '@/api/dispatch';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { ActiveIndicator } from '@/components/ui/active-indicator';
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
import { composeVariables, fileReferences } from '@/lib/compose-files';
import { MonacoEditor, type SupportedLanguage } from '@/lib/monaco';
import { notifyRequestError } from '@/lib/request-error';

const interpolationHelp =
  'Use values from this file to resolve ${VARIABLE} in compose.yml. To pass values to a container, add the file to the service’s env_file. Turn off interpolation to use Citadel secrets.';
const privateFileHint = 'Opening this file requires the Reveal private env files permission.';

type Draft = StackFileView & { target?: string };
type Props = {
  managed?: boolean;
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
  files: Draft[];
  change: (files: Draft[]) => void;
  children?: ReactElement<ComponentProps<typeof MonacoEditor>>;
};

function downloadText(path: string, content: string) {
  const link = document.createElement('a');
  link.href = URL.createObjectURL(new Blob([content], { type: 'text/plain' }));
  link.download = path.split('/').pop() || 'file';
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}

const languages: Record<string, SupportedLanguage> = {
  yml: 'yaml',
  yaml: 'yaml',
  json: 'json',
  ini: 'ini',
  sh: 'shell',
  xml: 'xml',
  js: 'javascript',
  ts: 'typescript',
  md: 'markdown',
  dockerfile: 'dockerfile',
  ps1: 'powershell',
  cs: 'csharp',
};

function languageFor(path: string): SupportedLanguage {
  const extension = path.toLowerCase().split(/[/.]/).pop()!;
  return Object.hasOwn(languages, extension) ? languages[extension] : 'plaintext';
}

export function StackFiles({
  managed = false,
  fileDraftStatus,
  compose,
  savedCompose,
  bindings = [],
  lookup = [],
  saved = [],
  stackId,
  git,
  canWrite: writable,
  canWriteEnv = false,
  canReveal,
  directory,
  files,
  change,
  children,
}: Props) {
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
  const [selection, select] = useState(children ? -1 : 0);
  const [opened, setOpened] = useState<Record<string, StackFileView>>({});
  const [read, setRead] = useState<{ revision: string; loading: boolean }>();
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
  // A default selection (including a Git Stack's first tab) must never reveal private text.
  const selectedIndex = selection < files.length ? selection : children ? -1 : 0;
  const unread = unreadRevision(files[selectedIndex]);
  const active = isLocked(files[selectedIndex]) || (unread && unread !== read?.revision) ? -1 : selectedIndex;
  const [editor, setEditor] = useState<Monaco.IStandaloneCodeEditor>();
  const [dialog, setDialog] = useState<'Config' | 'Environment' | 'rename'>();
  const [expanded, setExpanded] = useState(false);
  const tabList = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const list = tabList.current;
    const tab = list?.querySelector<HTMLElement>('[aria-pressed=true]');
    if (!list || !tab) return;
    const left = tab.offsetLeft;
    if (left < list.scrollLeft) list.scrollLeft = left;
    else if (left + tab.offsetWidth > list.scrollLeft + list.clientWidth)
      list.scrollLeft = left + tab.offsetWidth - list.clientWidth;
  }, [active, files.length]);
  const [error, setError] = useState('');
  const nextId = useRef(0);
  const expected = useRef<(typeof references)[number] | null>(null);
  const upload = useRef<HTMLInputElement>(null);
  const request = useRef<AbortController | null>(null);
  const downloadRequest = useRef<AbortController | null>(null);
  useEffect(
    () => () => {
      request.current?.abort();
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
        })),
        bindings,
        lookup,
      ),
    [compose, files, bindings, opened, lookup],
  );
  const missing = references.filter((r) => !r.optional && !files.some((f) => r.path === f.path && r.kind === f.kind));
  const file = files[active];
  const canWrite = writable && (!git || canWriteEnv);
  const missingBody = file && !file.revision && file.content == null;
  const savedVersion = missingBody && saved.find((item) => item.path === file.path && item.kind === file.kind);
  const displayPath = file && git ? `${directory || '.'}/${file.path}` : file?.path;
  const environment = file?.kind === 'Environment';
  const editable = canWrite && (!environment || canWriteEnv);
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
    ),
  );
  const services = [
    ...new Set(references.filter((r) => r.path === file?.path && r.kind === file.kind).map((r) => r.service)),
  ];
  const language = !file ? 'yaml' : environment ? 'key_value' : languageFor(file.path);
  const modelId = file ? fileIds[active] : 'compose.yaml';
  const editorProps = {
    onEditor: setEditor,
    minHeight: file ? 176 : 340,
    fillHeight: expanded,
    className:
      'm-0 [&_.file-variable]:bg-status-success/15 [&_.file-secret]:bg-status-warning/15 [&_.file-env]:bg-foreground/10',
    modelPath: 'file:///citadel-' + encodeURIComponent(scope) + '/' + modelId,
    onModel: (model: { dispose: () => void }) => {
      models.set(modelId, model);
    },
  };
  const revealed = opened[file?.revision ?? ''];
  const content = file?.content ?? revealed?.content ?? (file && !file.revision ? '' : undefined);
  const links = useMemo(() => file?.bindings ?? revealed?.bindings ?? [], [file?.bindings, revealed?.bindings]);
  const review = useMemo(
    () => bindingReview(scanReferences(content ?? '', environment), lookup, links, environment && !file?.project),
    [content, environment, lookup, links, file?.project],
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
    if (!references.length) return;
    const highlights = editor.createDecorationsCollection(
      references.map(({ lineNumber, startColumn, endColumn, binding }) => ({
        range: { startLineNumber: lineNumber, endLineNumber: lineNumber, startColumn, endColumn },
        options: {
          inlineClassName: !binding ? 'file-env' : binding.kind === 'Secret' ? 'file-secret' : 'file-variable',
          hoverMessage: file
            ? undefined
            : { value: (binding ? bindingLabel(binding) : 'Environment file') + ' · Automatically resolved' },
        },
      })),
    );
    return () => highlights.clear();
  }, [editor, file, review, composeHighlights]);
  const patch = (changes: Partial<Draft>) =>
    change(files.map((item, i) => (i === active ? { ...item, ...changes } : item)));
  const add = (items: Draft[]) => {
    if (!items.length) return;
    if (!managed && !canWriteEnv && items.some((item) => item.kind === 'Environment')) {
      setError('Editing private environment files requires permission to write Stack bindings.');
      return;
    }
    const all = [...files];
    if (files.length + items.length > 64) {
      setError('Attach at most 64 files.');
      return;
    }
    for (const item of items) {
      if (managed) {
        item.kind = 'Config';
        item.target ??= '/etc/' + item.path;
      }
      if (item.kind === 'Environment' && item.path === '.env' && !all.some((f) => f.project)) item.project = true;
      const issue = fileLocationError(item, all);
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
    const revision = unreadRevision(item);
    if (read?.loading && revision === read.revision) return;
    if (!revision) request.current?.abort();
    setRead(revision ? { revision, loading: true } : undefined);
    if (revision) void readFile(revision);
  }
  async function readFile(revision: string, download = false) {
    if (!stackId) return;
    const pending = download ? downloadRequest : request;
    pending.current?.abort();
    const controller = new AbortController();
    pending.current = controller;
    try {
      const response = await invokeResource(
        apiClient,
        'getStackFiles',
        { stackId, query: { revision, download } },
        { signal: controller.signal },
      );
      const result = response.data[0];
      if (controller.signal.aborted || result?.revision !== revision || result.content == null) return;
      if (!download) setOpened((old) => ({ ...old, [revision]: result }));
      return result.content;
    } catch (e) {
      if (!controller.signal.aborted) notifyRequestError(e);
    } finally {
      if (!download && !controller.signal.aborted) setRead({ revision, loading: false });
    }
  }

  const editorVisible = file ? content != null : !!children;
  const pickFiles = () => {
    expected.current = null;
    if (upload.current) {
      upload.current.multiple = true;
      upload.current.click();
    }
  };
  const downloadFile = async () => {
    if (file && content != null) {
      // Reauthorize saved private content and audit the download.
      // Keep unsaved edits in the downloaded copy.
      if (file.kind === 'Environment' && file.revision && (await readFile(file.revision, true)) == null) return;
      downloadText(file.path, content);
    } else if (!file && compose != null) {
      downloadText('compose.yml', compose);
    }
  };
  return (
    <div className="min-w-0 space-y-3">
      <div
        className={cn(
          'flex flex-wrap items-center justify-between gap-2',
          (children || files.length > 0) && 'border-b pb-3',
        )}>
        <span className="text-sm text-muted-foreground">
          {managed
            ? 'Mount read-only configuration files in the container.'
            : git
              ? 'Private environment files'
              : 'Manage Compose, environment and configuration files.'}
        </span>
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
                      Environment file<p className="text-xs text-muted-foreground">Private variables and credentials</p>
                    </div>
                  </DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => setDialog('Config')}>
                    <FileText />
                    <div>
                      Configuration file<p className="text-xs text-muted-foreground">Text visible to Stack readers</p>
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
                const picked = Array.from(event.currentTarget.files ?? []);
                const reference = expected.current;
                expected.current = null;
                event.currentTarget.value = '';
                if (
                  picked.length + files.length > 64 ||
                  picked.some((f) => f.size > 500 * 1024) ||
                  picked.reduce((sum, f) => sum + f.size, 0) > 4 * 1024 * 1024
                ) {
                  setError('Select up to 64 text files, 500 KiB each and 4 MiB total.');
                  return;
                }
                try {
                  const items = await Promise.all(
                    picked.map(async (f) => {
                      const content = new TextDecoder('utf-8', { fatal: true }).decode(await f.arrayBuffer());
                      if (content.includes('\0')) throw new Error();
                      const path = reference?.path ?? f.name;
                      const usedAsEnv = references.some((entry) => entry.kind === 'Environment' && entry.path === path);
                      return {
                        path,
                        kind:
                          reference?.kind ??
                          (git || usedAsEnv || /(^|\.)env($|\.)/i.test(path) ? 'Environment' : 'Config'),
                        project: false,
                        content,
                      };
                    }),
                  );
                  add(items);
                } catch {
                  setError('Choose UTF-8 text files only.');
                }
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
          <div
            ref={tabList}
            role="group"
            aria-label="Project files"
            className="relative flex overflow-x-auto border-b bg-muted/20 px-1">
            <ActiveIndicator variant="underline" activeSelector='[data-active="true"]' />
            {[...(children ? [-1] : []), ...files.map((_, i) => i)].map((i) => {
              const item = files[i];
              const name = item?.path || (item ? 'Untitled' : 'compose.yml');
              const dirty = item ? changed[i] : savedCompose !== undefined && compose !== savedCompose;
              const Icon = !item ? FileCode2 : item.kind === 'Environment' ? LockKeyhole : FileText;
              const selected = item ? active === i : !file;
              const locked = isLocked(item);
              return (
                <Button
                  key={i}
                  type="button"
                  size="sm"
                  variant="ghost"
                  data-active={selected}
                  aria-pressed={selected}
                  aria-label={name}
                  disabled={locked}
                  aria-description={locked ? privateFileHint : undefined}
                  title={locked ? `${name} — ${privateFileHint}` : name}
                  onClick={() => selectFile(i)}
                  className={cn(
                    'h-10 max-w-64 rounded-none font-normal text-muted-foreground transition-colors hover:bg-muted/30 hover:text-foreground focus-visible:ring-inset',
                    'disabled:pointer-events-auto disabled:cursor-not-allowed disabled:hover:bg-transparent disabled:hover:text-muted-foreground',
                    selected && 'font-medium text-foreground hover:bg-transparent',
                  )}>
                  <Icon className="size-3.5" />
                  <span className="truncate">{name}</span>
                  {item && !item.revision && item.content == null ? (
                    <TriangleAlert aria-label="File contents needed" className="size-3.5 text-status-warning" />
                  ) : issues[i] ? (
                    <CircleAlert aria-label="Invalid path" className="size-3.5 text-destructive" />
                  ) : (
                    dirty && <span className="size-1.5 shrink-0 rounded-full bg-primary" title="Unsaved changes" />
                  )}
                </Button>
              );
            })}
          </div>
          <div className="flex min-h-12 flex-wrap items-center gap-x-2 gap-y-1 px-3 py-2 text-xs">
            {file ? (
              <>
                <div className="flex min-w-0 items-center gap-1">
                  <span className="truncate font-mono" title={displayPath}>
                    {displayPath}
                  </span>
                  {editable && (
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
                    environment
                      ? undefined
                      : `Visible to ${managed ? 'workload' : 'Stack'} readers. Keep credentials out of this file.`
                  }>
                  {environment ? (
                    <>
                      <LockKeyhole /> Private
                    </>
                  ) : (
                    <>
                      <FileText /> Configuration
                    </>
                  )}
                </Badge>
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
            ) : (
              <span className="text-muted-foreground">
                {isLocked(files[selectedIndex]) ? privateFileHint : 'Select a file to view its contents.'}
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
                  <TooltipContent>{interpolationHelp}</TooltipContent>
                </Tooltip>
                <span className="sr-only" id={scope + '-project-help'}>
                  {interpolationHelp}
                </span>
              </div>
            )}
            <div
              className={cn(
                'flex items-center gap-0.5 text-muted-foreground empty:hidden',
                environment ? 'border-l pl-2' : 'ml-auto',
              )}>
              {editorVisible && (
                <>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    aria-label="Download file"
                    title="Download file"
                    onClick={downloadFile}>
                    <Download />
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    aria-label={expanded ? 'Collapse editor' : 'Expand editor'}
                    title={expanded ? 'Collapse editor' : 'Expand editor'}
                    onClick={() => setExpanded(!expanded)}>
                    {expanded ? <Minimize2 /> : <Maximize2 />}
                  </Button>
                </>
              )}
              {file && editable && (
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <Button type="button" variant="ghost" size="icon-sm" aria-label="File actions" title="File actions">
                      <MoreHorizontal />
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end">
                    <DropdownMenuItem onSelect={() => setDialog('rename')}>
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
                        request.current?.abort();
                        setRead(undefined);
                        setIds(fileIds.filter((_, i) => i !== active));
                        change(files.filter((_, i) => i !== active));
                        select(children ? -1 : Math.max(0, active - 1));
                      }}>
                      <Trash2 />
                      Remove file
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              )}
            </div>
          </div>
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
          {issues[active] && (
            <p role="alert" className="px-3 pb-2 text-sm text-destructive">
              {issues[active]}
            </p>
          )}
          {file && content == null && (
            <div className="flex flex-wrap items-center justify-center gap-3 border-t bg-muted/20 p-6 text-sm">
              {unread ? (
                read?.loading ? (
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
              {editable && !unread && (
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
            <div className={cn('border-t', expanded && 'h-[75dvh] min-h-[340px]')}>
              {file ? (
                <MonacoEditor
                  key={modelId}
                  {...editorProps}
                  readOnly={!editable}
                  language={language}
                  value={content}
                  diagnostics={review.diagnostics}
                  completionMode="variable"
                  completionItems={review.items}
                  variableDetail={review.detail}
                  onValueChange={(text) => {
                    if (editable) patch({ content: text, bindings: links });
                  }}
                />
              ) : (
                children &&
                cloneElement(children, {
                  ...editorProps,
                  diagnostics: [...diagnostics, ...(children.props.diagnostics ?? [])],
                })
              )}
            </div>
          )}
          {editorVisible && (
            <VariableReferences
              key={modelId}
              rows={file ? review.rows : sources}
              links={links}
              editable={editable}
              change={(bindings) => patch({ bindings })}
              goTo={(line) => {
                editor?.setPosition({ lineNumber: line, column: 1 });
                editor?.revealLineInCenter(line);
                editor?.focus();
              }}
            />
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
