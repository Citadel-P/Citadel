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
  Download,
  ChevronDown,
  FileCode2,
  FileText,
  LockKeyhole,
  Maximize2,
  Minimize2,
  MoreHorizontal,
  Pencil,
  Plus,
  Trash2,
  Upload,
  CircleAlert,
} from 'lucide-react';
import { FileBindingReview } from './file-binding-review';
import { bindingReview, fileReferences as scanReferences } from '@/lib/file-bindings';
import type { ConfigFile, LookupResourceInfo, StackFileView } from '@/api/generated/api.types';
import { useApiClientContext } from '@/api/api-client-context';
import { invokeResource } from '@/api/dispatch';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Checkbox } from '@/components/ui/checkbox';
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
} from '@/components/ui/dropdown-menu';
import { cn } from '@/lib/utils';
import { fileLocationError, WorkloadFileDialog } from './workload-file-dialog';
import { composeSources, fileReferences } from '@/lib/compose-files';
import { MonacoDiff, MonacoEditor, type SupportedLanguage } from '@/lib/monaco';
import { notifyRequestError } from '@/lib/request-error';

type Draft = StackFileView & { target?: string };
type Props = {
  managed?: boolean;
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

type FileChange = {
  path: string;
  status: string;
  detail?: string;
  private?: boolean;
  diff?: { original: string; modified: string };
};

function ReviewChanges({ changes }: { changes: FileChange[] }) {
  const [selected, setSelected] = useState<string>();
  if (!changes.length) return null;
  return (
    <details
      className="group/review border-t pt-3 text-sm"
      onToggle={(e) => {
        if (!e.currentTarget.open) setSelected(undefined);
      }}>
      <summary className="flex cursor-pointer list-none items-center gap-2 font-medium">
        <ChevronDown className="size-4 -rotate-90 text-muted-foreground group-open/review:rotate-0" />
        Review changes ({changes.length})
      </summary>
      <ul className="mt-2 divide-y rounded-md border">
        {changes.map(({ path, status, private: hidden, detail, diff }) => {
          const key = status + ':' + path;
          return (
            <li key={key} className="px-3 py-2">
              <div className="flex flex-wrap items-center gap-2">
                {hidden ? (
                  <LockKeyhole className="size-4 text-muted-foreground" />
                ) : (
                  <FileText className="size-4 text-muted-foreground" />
                )}
                <span className="min-w-0 break-all font-mono text-xs">{path}</span>
                <Badge variant="outline">{status}</Badge>
                {detail && <span className="break-all text-xs text-muted-foreground">{detail}</span>}
                {hidden ? (
                  <span className="ml-auto text-xs text-muted-foreground">Private</span>
                ) : (
                  diff && (
                    <Button
                      type="button"
                      className="ml-auto"
                      variant="link"
                      size="xs"
                      aria-expanded={selected === key}
                      onClick={() => setSelected(selected === key ? undefined : key)}>
                      {selected === key ? 'Hide diff' : 'View diff'}
                    </Button>
                  )
                )}
              </div>
              {!hidden && selected === key && diff && (
                <MonacoDiff {...diff} format="text" language={languageFor(path)} />
              )}
            </li>
          );
        })}
      </ul>
      <p className="mt-2 text-xs text-muted-foreground">
        Save your changes, then redeploy to update running workloads.
      </p>
    </details>
  );
}

export function StackFiles({
  managed = false,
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
  const active = selection < files.length ? selection : children ? -1 : 0;
  const [opened, setOpened] = useState<Record<string, StackFileView>>({});
  const editor = useRef<{
    revealLineInCenter: (line: number) => void;
    focus: () => void;
    setPosition: (pos: { lineNumber: number; column: number }) => void;
  } | null>(null);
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
  useEffect(() => () => request.current?.abort(), []);
  const references = useMemo(() => fileReferences(compose ?? '', saved), [compose, saved]);
  const sources = useMemo(
    () =>
      composeSources(
        compose ?? '',
        files.map((item) => ({
          ...item,
          content: item.content ?? opened[item.revision ?? '']?.content,
        })),
        bindings,
      ),
    [compose, files, bindings, opened],
  );
  const missing = references.filter((r) => !r.optional && !files.some((f) => r.path === f.path && r.kind === f.kind));
  const file = files[active];
  const canWrite = writable && (!git || canWriteEnv);
  const environment = file?.kind === 'Environment';
  const editable = canWrite && (!environment || canWriteEnv);
  const fileIds = files.map((item, index) => item.revision ?? ids[index] ?? String(index));
  const originalFiles = fileIds.map((id) => saved.find((f) => f.revision === id));
  const retained = saved.filter((item) => originalFiles.includes(item));
  const order = originalFiles.filter((item) => item !== undefined);
  const changes: FileChange[] = [];
  if (savedCompose !== undefined && compose !== undefined && compose !== savedCompose)
    changes.push({ path: 'compose.yml', status: 'Modified', diff: { original: savedCompose, modified: compose } });
  const changed = files.map((item, index) => {
    const previous = originalFiles[index];
    const before = previous?.content ?? opened[previous?.revision ?? '']?.content;
    const beforeLinks = previous?.bindings ?? opened[previous?.revision ?? '']?.bindings;
    const sourcesChanged = item.bindings != null && JSON.stringify(item.bindings) !== JSON.stringify(beforeLinks ?? []);
    const modified = item.content != null && item.content !== before;
    const moved = previous && order.indexOf(previous) !== retained.indexOf(previous);
    const status = !previous
      ? 'Added'
      : previous.path !== item.path
        ? 'Renamed'
        : modified || sourcesChanged || previous.target !== item.target || previous.project !== item.project
          ? 'Modified'
          : moved
            ? 'Reordered'
            : undefined;
    if (!status) return;
    const details = [];
    if (sourcesChanged) details.push('Binding sources changed');
    if (previous && previous.path !== item.path) details.push('From ' + previous.path);
    if (item.target && item.target !== previous?.target) details.push('→ ' + item.target);
    if (previous && previous.project !== item.project)
      details.push(item.project ? 'Supplies Compose variables' : 'Removed from Compose variables');
    changes.push({
      path: item.path,
      status,
      detail: details.join(' · '),
      private: item.kind === 'Environment',
      diff:
        item.kind === 'Config' &&
        item.content != null &&
        item.content !== (before ?? '') &&
        (!previous || before != null)
          ? { original: before ?? '', modified: item.content }
          : undefined,
    });
    return status;
  });
  for (const previous of saved) {
    if (!originalFiles.includes(previous))
      changes.push({ path: previous.path, status: 'Removed', private: previous.kind === 'Environment' });
  }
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
    minHeight: 340,
    fillHeight: expanded,
    className: 'm-0',
    modelPath: 'file:///citadel-' + encodeURIComponent(scope) + '/' + modelId,
    onModel: (model: { dispose: () => void }) => {
      models.set(modelId, model);
    },
  };
  const revealed = opened[file?.revision ?? ''];
  const content = file?.content ?? revealed?.content ?? undefined;
  const links = useMemo(() => file?.bindings ?? revealed?.bindings ?? [], [file?.bindings, revealed?.bindings]);
  const review = useMemo(
    () => bindingReview(scanReferences(content ?? '', environment), lookup, links, environment && !file?.project),
    [content, environment, lookup, links, file?.project],
  );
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
    select(files.length);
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
  async function readFile(revision: string, download = false) {
    if (!stackId) return;
    request.current?.abort();
    const controller = new AbortController();
    request.current = controller;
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
      <div className="flex flex-wrap items-center justify-between gap-2">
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
                        kind: git || usedAsEnv || /(^|\.)env($|\.)/i.test(path) ? 'Environment' : 'Config',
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
            className="relative flex overflow-x-auto border-b bg-muted/20">
            {[...(children ? [-1] : []), ...files.map((_, i) => i)].map((i) => {
              const item = files[i];
              const name = item?.path || (item ? 'Untitled' : 'compose.yml');
              const dirty = item ? changed[i] : savedCompose !== undefined && compose !== savedCompose;
              const Icon = !item ? FileCode2 : item.kind === 'Environment' ? LockKeyhole : FileText;
              const selected = item ? active === i : !file;
              return (
                <Button
                  key={i}
                  type="button"
                  size="sm"
                  variant="ghost"
                  aria-pressed={selected}
                  aria-label={name}
                  title={name}
                  onClick={() => select(i)}
                  className={cn(
                    'h-10 max-w-64 rounded-none border-b-2 border-transparent text-muted-foreground hover:text-foreground focus-visible:ring-inset',
                    selected && 'border-primary bg-background text-primary hover:text-primary',
                  )}>
                  <Icon className="size-3.5" />
                  <span className="truncate">{name}</span>
                  {issues[i] ? (
                    <CircleAlert aria-label="Invalid path" className="size-3.5 text-destructive" />
                  ) : (
                    dirty && <span className="size-1.5 shrink-0 rounded-full bg-primary" title="Unsaved changes" />
                  )}
                </Button>
              );
            })}
          </div>
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-1.5 text-xs">
            {file ? (
              <>
                <div className="flex min-w-0 items-center gap-1">
                  <span className="truncate font-mono" title={file.path}>
                    {file.path}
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
                <Badge variant="outline">
                  {environment ? (
                    <>
                      <LockKeyhole />
                      Private
                    </>
                  ) : (
                    'Configuration'
                  )}
                </Badge>
                {file.target && <span className="break-all font-mono text-muted-foreground">→ {file.target}</span>}
                {services.length > 0 && (
                  <span className="break-all text-muted-foreground">Used by {services.join(', ')}</span>
                )}
                {environment && (
                  <label htmlFor={scope + '-project'} className="flex items-center gap-2">
                    <Checkbox
                      id={scope + '-project'}
                      checked={file.project}
                      disabled={!editable}
                      onCheckedChange={(v) => patch({ project: v === true })}
                    />
                    Use for Compose variables
                  </label>
                )}
              </>
            ) : (
              <span className="font-medium">
                Compose file <span className="text-destructive">*</span>
              </span>
            )}
            <div className="ml-auto flex items-center gap-0.5">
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
          {issues[active] && (
            <p role="alert" className="px-3 pb-2 text-sm text-destructive">
              {issues[active]}
            </p>
          )}
          {file && content == null ? (
            <div className="flex flex-wrap items-center justify-center gap-3 border-t bg-muted/20 p-6 text-sm">
              {environment && (
                <p className="flex items-center gap-2 text-muted-foreground">
                  <LockKeyhole className="size-4" />
                  Private contents hidden
                </p>
              )}
              {file.revision && stackId && (!environment || canReveal) && (
                <Button type="button" size="sm" variant="outline" onClick={() => readFile(file.revision!)}>
                  {environment ? 'Reveal private file' : 'Open'}
                </Button>
              )}
              {editable && (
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
          ) : (
            <div className={cn('border-t', expanded && 'h-[75dvh] min-h-[340px]')}>
              {file ? (
                <MonacoEditor
                  key={modelId}
                  {...editorProps}
                  readOnly={!editable}
                  language={language}
                  value={content}
                  completionMode="variable"
                  completionItems={review.items}
                  variableDetail={review.detail}
                  onEditor={(instance) => {
                    editor.current = instance;
                  }}
                  onValueChange={(text) => {
                    const activeNames = new Set(
                      scanReferences(text, environment)
                        .rows.filter((row) => !row.local)
                        .map((row) => row.name),
                    );
                    patch({ content: text, bindings: links.filter((link) => activeNames.has(link.name)) });
                  }}
                />
              ) : (
                children && cloneElement(children, editorProps)
              )}
            </div>
          )}
          {file && content != null && (
            <FileBindingReview
              key={modelId}
              review={review}
              links={links}
              editable={editable}
              change={(bindings) => patch({ bindings })}
              goTo={(line) => {
                editor.current?.setPosition({ lineNumber: line, column: 1 });
                editor.current?.revealLineInCenter(line);
                editor.current?.focus();
              }}
            />
          )}
          <div className="flex flex-wrap items-center gap-2 border-t px-3 py-2 text-xs text-muted-foreground">
            {file &&
              (git ? (
                <span className="break-all">
                  Staged at {directory || '.'}/{file.path}
                </span>
              ) : environment ? (
                file.project ? (
                  'Compose variables allow variable links only. Clear this option to link secrets for services.'
                ) : (
                  'Private · Link variables and secrets for services that use this file.'
                )
              ) : managed ? (
                'Visible to workload readers. Link variables only. Keep credentials out of this file.'
              ) : (
                'Visible to Stack readers. Use a private environment file for credentials.'
              ))}
            {!file && sources.length > 0 && (
              <details className="text-xs text-muted-foreground">
                <summary className="cursor-pointer">Compose variables · {sources.length}</summary>
                <dl className="mt-2 grid grid-cols-2 gap-x-4 gap-y-1 break-all">
                  {sources.map(({ key, source }) => (
                    <div key={key} className="contents">
                      <dt className="font-mono">{key}</dt>
                      <dd>{source}</dd>
                    </div>
                  ))}
                </dl>
              </details>
            )}
            {editorVisible && (
              <span className="ml-auto">
                {language === 'plaintext'
                  ? 'Plain text'
                  : language === 'key_value'
                    ? 'Environment'
                    : language.toUpperCase()}{' '}
                · UTF-8
              </span>
            )}
          </div>
        </div>
      )}
      <ReviewChanges changes={changes} />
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
