import { useEffectEvent, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { parse } from 'yaml';
import { Link } from 'react-router';
import { CircleAlert, Files, FileText, Package } from 'lucide-react';
import { useAtomValue } from 'jotai';
import {
  HostEnvMode,
  type HostSelection,
  type HostFilesView,
  type LookupResourceInfo,
  type StackSpec,
} from '@/api/generated/api.types';
import {
  defineField,
  FieldInput,
  formEditorClass,
  ItemSelector,
  type FieldChange,
} from '@/components/custom/form-builder';
import { Button } from '@/components/ui/button';
import { ConfirmDialog } from '@/components/custom/confirm-delete-dialog';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { AlertMessage } from '@/components/custom/alert-message';
import { StackFiles } from '@/components/custom/workload-files';
import { hostFromPath } from '@/lib/compose-files';
import type { HostDraft, useFileDraft } from './file-draft';
import { useMutate } from '@/lib/hooks';
import { MonacoEditor, MonacoToArrayEditor } from '@/lib/monaco';
import { requestErrorMessage } from '@/lib/request-error';
import { dirtyHostStack } from './host-state';
import type { StackInput } from './form';
import { HostEditor, useHostEditor } from './host-editor';
import type { useSopsReview } from './hooks/useSopsReview';
import { SopsPanel } from './sops';
import starter from './standalone-starter.yaml?raw';

function absolute(host: HostSelection) {
  return (host.directory === '/' ? '/' : host.directory ? host.directory + '/' : '') + (host.composePaths[0] ?? '');
}

function projectName(directory: string, compose?: string) {
  if (compose) {
    try {
      const name = parse(compose, { merge: true, maxAliasCount: 50 })?.name;
      if (typeof name === 'string' && !name.includes('$') && name.trim()) return name.trim();
    } catch {
      // The Compose document may be incomplete while typing.
    }
  }
  return directory
    .split('/')
    .pop()!
    .toLowerCase()
    .replace(/[^a-z0-9_-]/g, '')
    .replace(/^[-_]+/, '');
}

export type HostReview = Pick<HostSelection, 'directory' | 'composePaths'> & { platformId: string; project: string };

type Props = {
  admin: boolean;
  stackId?: string;
  rowVersion: number;
  canView: boolean;
  platformId?: string;
  saved?: HostSelection;
  protectedFiles?: HostSelection['sopsFiles'];
  pendingProtection?: boolean;
  host: HostSelection;
  review?: HostReview;
  project?: string | null;
  importing: boolean;
  suggestName: (name: string) => void;
  writable: boolean;
  selectable: boolean;
  updatedAt: number;
  access: string;
  draft?: HostDraft;
  editHost: ReturnType<typeof useFileDraft>['editHost'];
  restoring: boolean;
  lookup?: LookupResourceInfo[];
};

export function useHostSelection({
  admin,
  stackId,
  rowVersion,
  canView,
  platformId,
  saved,
  protectedFiles,
  pendingProtection,
  host,
  review,
  project,
  importing,
  suggestName,
  writable,
  selectable,
  updatedAt,
  access,
  draft: recovered,
  editHost,
  restoring,
  lookup,
}: Props) {
  const scope = JSON.stringify([access, stackId, platformId, host, project, importing]);
  const [view, setReview] = useState<HostFilesView>();
  const [linkedView, setLinkedView] = useState<HostFilesView>();
  const [selection, setSelection] = useState(scope);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [projects, setProjects] = useState<string[]>();
  const [canBrowse, setCanBrowse] = useState<boolean>();
  const [hintError, setHintError] = useState('');
  const [hintAttempt, setHintAttempt] = useState(0);
  const discovery = JSON.stringify([platformId, access, importing, selectable, importing && project]);
  const [suggestions, setSuggestions] = useState(discovery);
  if (selection !== scope) {
    setSelection(scope);
    setReview(undefined);
    setLinkedView(undefined);
    setError('');
    setBusy(false);
  }
  if (suggestions !== discovery) {
    setSuggestions(discovery);
    setProjects(undefined);
    setCanBrowse(undefined);
    setHintError('');
  }
  const operation = useRef<AbortController>(undefined);
  const picked = useRef<string | undefined>(undefined);
  const pickKey = (value: Pick<HostSelection, 'directory' | 'composePaths'>) =>
    JSON.stringify([discovery, stackId, value.directory, value.composePaths]);
  const { savePrivate } = useMutate('hostStackFiles', { meta: { suppressErrorToast: true } });
  const editor = useHostEditor();
  const dirty = useAtomValue(dirtyHostStack);
  const path = absolute(host);
  const isComposePath = /\.ya?ml$/.test(path);
  const directory = path.replace(/\/+$/, '');
  const target = JSON.stringify([stackId, platformId, directory, saved?.target]);
  const [inspected, setInspected] = useState<string>();
  const [changeDirectory, setChangeDirectory] = useState(false);
  if (inspected && inspected !== target) setInspected(undefined);
  const local = recovered?.target === target ? recovered : undefined;
  const draft = local && 'compose' in local ? local : inspected ? { target, compose: starter, files: [] } : undefined;
  const edits = useMemo(() => new Map(local && 'edits' in local ? local.edits : []), [local]);
  const draftDirty = !!local && 'compose' in local;
  if (changeDirectory && !draftDirty) setChangeDirectory(false);
  function changeDraft(set: FieldChange<StackInput>, value?: HostDraft) {
    if (value && 'compose' in value && value.compose === starter && !value.files.length) {
      setInspected(target);
      value = undefined;
    }
    set({ hostDraftId: editHost(value) });
  }
  const name = useMemo(() => project || projectName(directory, draft?.compose), [directory, draft?.compose, project]);
  const bindings = useMemo(() => lookup?.map((item) => item.name), [lookup]);
  const locked = restoring || !selectable || (!!stackId && dirty === stackId) || (!admin && !canBrowse);
  const linked = !!stackId && JSON.stringify(saved) === JSON.stringify(host);
  const existing = view?.existingStackId && view.existingStackId !== stackId ? view.existingStackId : undefined;
  const ready =
    linked || (!locked && (draft ? !!draft.compose.trim() && !!name : !!view?.revision && !view.problem && !existing));
  const needsImport = ready && !stackId && !importing && !!view?.containers.length;

  async function load(action: 'Discover' | 'Preview', set?: FieldChange<StackInput>) {
    if (!platformId || locked) return;
    const inspect = action === 'Preview' && !isComposePath;
    if (inspect && (stackId || !set)) {
      setError('Enter the full path to a .yaml or .yml file, including the filename.');
      return;
    }
    const controller = new AbortController();
    operation.current?.abort();
    operation.current = controller;
    const { signal } = controller;
    setBusy(true);
    setError('');
    if (action === 'Preview') {
      setReview(undefined);
      if (!projects?.length) setProjects(undefined);
    }
    try {
      if (inspect && set) {
        const { data } = await savePrivate({
          platformId,
          data: { action: 'Inspect', path: directory || '/' },
          params: { signal },
        });
        if (signal.aborted) return;
        if (data.composePath) {
          const next = { ...hostFromPath(data.composePath), profiles: host.profiles };
          picked.current = pickKey(next);
          change(set, next);
        } else if (data.newProject && !importing) {
          setProjects(undefined);
          setInspected(target);
          suggestName(name);
        } else {
          setError('Choose a directory with an existing Compose file.');
        }
        return;
      }
      const { data } = await savePrivate({
        platformId,
        data: {
          action,
          project: action === 'Discover' ? undefined : project || undefined,
          ...(action === 'Preview' && { host, stackId }),
        },
        params: { signal },
      });
      if (signal.aborted) return;
      if (action !== 'Preview') {
        setProjects(data.projects);
        setError(data.problem ?? '');
        return;
      }
      setReview(data);
      if (!stackId && data.project) suggestName(data.project);
    } catch (e) {
      if (!signal.aborted) setError(requestErrorMessage(e));
    } finally {
      if (!signal.aborted) setBusy(false);
    }
  }
  // Review files is a deliberate pick, like selecting a discovery result.
  // Delegated access may still be waiting for the configured-directory check.
  const reviewed = useRef(false);
  const previewPick = useEffectEvent(() => {
    const next = picked.current;
    picked.current = undefined;
    if (locked || linked) return;
    const initial = !reviewed.current && hintAttempt === 0 && review && review.platformId === platformId;
    reviewed.current = true;
    if (next === pickKey(host) || (initial && pickKey(review) === pickKey(host))) void load('Preview');
  });
  useLayoutEffect(() => {
    previewPick();
    return () => operation.current?.abort();
  }, [scope, locked]);
  const hints = useEffectEvent((signal: AbortSignal) => {
    if (!platformId || !selectable) return;
    const hintProject = importing && !absolute(host) ? project : undefined;
    return savePrivate({ platformId, data: { action: 'Hint', project: hintProject }, params: { signal } })
      .then(({ data }) => {
        if (signal.aborted) return;
        setCanBrowse(!!data.discoveryConfigured);
        if (data.projects.length) setProjects(data.projects);
      })
      .catch((e) => {
        if (!signal.aborted) setHintError(requestErrorMessage(e));
      });
  });
  useLayoutEffect(() => {
    const controller = new AbortController();
    void hints(controller.signal);
    return () => controller.abort();
  }, [discovery, hintAttempt]);

  function change(set: FieldChange<StackInput>, patch: Partial<HostSelection>) {
    const retarget = patch.directory != null && patch.directory !== host.directory;
    set((prev) => ({
      spec: {
        ...prev.spec,
        $type: 'Host',
        ...(retarget && (stackId || prev.spec?.sops) && { sops: null }),
        host: { ...host, ...patch, sopsFiles: undefined },
      } as StackSpec,
    }));
  }
  const canLoad = !!platformId && path.startsWith('/') && !busy && !locked;
  const files = (sops: ReturnType<typeof useSopsReview>) => ({
    id: 'host-files',
    label: 'Files',
    title: 'Files',
    navigation: { icon: Files },
    items: [
      defineField<StackInput>({
        key: 'spec.host',
        label: stackId ? 'Compose file on host' : 'Project directory',
        description: stackId
          ? 'Use the full path on the Linux Docker host. Original files may contain credentials.'
          : 'Enter a directory or paste a Compose file path on the Docker host. Files may contain credentials.',
        ignoreFormDisabled: !!stackId,
        render: (_, set) => (
          <div className="flex min-w-0 flex-col gap-3">
            <div className="flex flex-wrap items-center gap-2">
              <FieldInput
                value={path}
                disabled={locked || draftDirty}
                placeholder={stackId ? '/srv/citadel/stacks/photos/compose.yaml' : '/srv/citadel/stacks/photos'}
                className="min-w-0 flex-[1_1_18rem] font-mono"
                onChange={(v: string) => change(set, hostFromPath(v, host))}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    if (canLoad && !draft) void load('Preview', set);
                  }
                }}
              />
              {!linked && !draft && (
                <Button type="button" disabled={!canLoad} onClick={() => load('Preview', set)}>
                  <FileText />
                  Load
                </Button>
              )}
              {draftDirty && (
                <>
                  <Button type="button" variant="outline" onClick={() => setChangeDirectory(true)}>
                    Change directory
                  </Button>
                  <ConfirmDialog
                    open={changeDirectory}
                    onOpenChange={setChangeDirectory}
                    title="Change project directory?"
                    description="Choosing another directory discards unsaved files. Your Stack settings will be kept."
                    confirmLabel="Discard files"
                    onConfirm={() => {
                      setInspected(undefined);
                      changeDraft(set);
                    }}
                  />
                </>
              )}
              {selectable && canBrowse && !draft && (
                <Button
                  type="button"
                  variant="outline"
                  disabled={!platformId || busy || locked}
                  onClick={() => load('Discover')}>
                  Browse projects
                </Button>
              )}
            </div>
            {selectable && platformId && !stackId && !view && !draft && (hintError || canBrowse === false) && (
              <div className="flex flex-wrap items-center gap-2 text-sm">
                {hintError ? (
                  <p role="alert" className="text-destructive">
                    {hintError}
                  </p>
                ) : (
                  <p role="status" className="text-muted-foreground">
                    {admin
                      ? 'Enter an existing project path. Configure CITADEL_STACK_HOST_ROOTS to browse projects or create files.'
                      : 'No host directories are available. Ask an administrator to configure CITADEL_STACK_HOST_ROOTS on this platform.'}
                  </p>
                )}
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  onClick={() => {
                    setHintError('');
                    setCanBrowse(undefined);
                    setHintAttempt((attempt) => attempt + 1);
                  }}>
                  Check again
                </Button>
              </div>
            )}
            {error && (
              <p role="alert" className="flex items-start gap-1.5 text-xs text-destructive">
                <CircleAlert aria-hidden="true" className="size-4 shrink-0" />
                {error}
              </p>
            )}
            {projects && (projects.length > 0 || (!busy && !error)) && (
              <div className="flex flex-wrap items-center gap-1 text-xs">
                {!projects.length ? (
                  <span role="status" className="text-muted-foreground">
                    No projects found. Enter a Compose file path instead.
                  </span>
                ) : (
                  'Suggested files'
                )}
                {projects.map((p) => {
                  const extra =
                    isComposePath && host.directory && p.startsWith(host.directory + '/')
                      ? p.slice(host.directory.length + 1)
                      : undefined;
                  const append = extra && host.composePaths[0] && (importing || extra.includes('.override.'));
                  return (
                    <Button
                      key={p}
                      type="button"
                      variant="outline"
                      size="sm"
                      disabled={locked || busy || p === path || (!!extra && host.composePaths.includes(extra))}
                      onClick={() => {
                        const next = append
                          ? { ...host, composePaths: [...host.composePaths, extra!] }
                          : hostFromPath(p);
                        picked.current = pickKey(next);
                        change(set, next);
                      }}>
                      {append ? 'Add ' + extra : p}
                    </Button>
                  );
                })}
              </div>
            )}
            {busy && <p role="status">Checking the Docker host…</p>}
            {draft && !locked && (
              <>
                <div role="status">
                  <AlertMessage type="info" title="Unsaved host files" defaultExpanded className="my-0">
                    Choose <strong>Create Stack</strong> to write these files to the Docker host.
                  </AlertMessage>
                </div>
                {!name && (
                  <p role="alert" className="text-sm text-destructive">
                    Enter a project name under Compose Settings.
                  </p>
                )}
                <StackFiles
                  key={target}
                  host
                  git={false}
                  compose={draft.compose}
                  files={draft.files}
                  canWrite
                  canWriteEnv
                  canReveal
                  lookup={lookup}
                  bindings={bindings}
                  change={(files) => changeDraft(set, { ...draft, files })}>
                  <MonacoEditor
                    language="yaml"
                    filename="compose.yaml"
                    value={draft.compose}
                    onValueChange={(compose) => changeDraft(set, { ...draft, compose })}
                  />
                </StackFiles>
              </>
            )}
            {view && (
              <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm wrap-anywhere">
                <Package className="size-4 text-muted-foreground" />
                <strong className="font-medium">{view.project}</strong>
                <span aria-hidden className="text-muted-foreground">
                  ·
                </span>
                <Tooltip>
                  <TooltipTrigger type="button" className="cursor-help text-muted-foreground hover:text-foreground">
                    {view.services.length} {view.services.length === 1 ? 'service' : 'services'}
                    {' · '}
                    {view.containers.length || 'No'} {view.containers.length === 1 ? 'container' : 'containers'}
                  </TooltipTrigger>
                  <TooltipContent className="wrap-anywhere">
                    <div>Services · {view.services.join(', ') || 'None'}</div>
                    {!!view.containers.length && <div>Containers · {view.containers.join(', ')}</div>}
                  </TooltipContent>
                </Tooltip>
                {existing && (
                  <Link className="underline" to={'/stacks/edit/' + existing + '/'}>
                    Open existing Stack
                  </Link>
                )}
              </div>
            )}
            {needsImport && (
              <div role="status">
                <AlertMessage type="info" title="Existing Compose project detected" defaultExpanded className="my-0">
                  Choose <strong>Import Stack</strong> to manage this project without restarting its containers.
                </AlertMessage>
              </div>
            )}
            {platformId && !draft && !existing && !linked && !view && <SopsPanel model={sops.panel} set={set} />}
            {platformId && (linked || view) && !existing && (
              <HostEditor
                controller={editor}
                drafts={linked ? edits : new Map()}
                onDraftsChange={(next) => changeDraft(set, next.size ? { target, edits: [...next] } : undefined)}
                key={scope + (view?.revision ?? '')}
                platformId={platformId}
                request={linked ? { stackId } : { host, project: project || undefined }}
                firstPath={host.composePaths[0]}
                preview={view}
                protectedFiles={protectedFiles}
                pendingProtection={pendingProtection}
                sopsPanel={<SopsPanel model={sops.panel} set={set} />}
                sopsNames={sops.names}
                onReview={
                  linked
                    ? (snapshot) =>
                        setLinkedView(
                          snapshot && {
                            ...snapshot,
                            files: snapshot.files.map(({ content: _content, original: _original, ...file }) => file),
                          },
                        )
                    : undefined
                }
                onInvalidPreview={
                  linked
                    ? undefined
                    : (message) => {
                        setReview(undefined);
                        setError(message);
                      }
                }
                rowVersion={rowVersion}
                canView={canView}
                writable={linked && writable && !restoring}
                updatedAt={linked ? updatedAt : undefined}
                lookup={lookup}
              />
            )}
          </div>
        ),
      }),
    ],
  });
  const paths = (key: 'composePaths' | 'envFilePaths' | 'profiles', label: string, helperText: string) =>
    defineField<StackInput>({
      key: `spec.host.${key}`,
      label,
      disabled: locked,
      description: 'One per line, in order.',
      render: (_, set) => (
        <MonacoToArrayEditor
          className={formEditorClass}
          language="string_list"
          value={host[key]}
          helperText={helperText}
          onChange={(v: string[] | undefined) => change(set, { [key]: v ?? [] })}
        />
      ),
    });
  const sourceSettings = [
    defineField<StackInput>({
      key: 'spec.host.directory',
      label: stackId ? 'Project directory' : 'Project root',
      description: 'All file paths below are relative to this directory.',
      disabled: locked,
      render: (_, set) => (
        <FieldInput
          value={host.directory}
          placeholder="/srv/citadel/stacks/photos"
          onChange={(directory) => change(set, { directory })}
        />
      ),
    }),
    paths('composePaths', 'Compose files', '# compose.yaml\n# compose.override.yaml'),
    defineField<StackInput>({
      key: 'spec.host.workingDirectory',
      label: 'Working directory',
      disabled: locked,
      render: (_, set) => (
        <FieldInput
          value={host.workingDirectory ?? ''}
          placeholder="Parent of the first Compose file"
          onChange={(v) => change(set, { workingDirectory: v || null })}
        />
      ),
    }),
    defineField<StackInput>({
      key: 'spec.host.envMode',
      label: 'Project environment',
      disabled: locked,
      render: (_, set) => (
        <ItemSelector
          collection={{
            Default: { label: 'Default .env' },
            None: { label: 'No environment files' },
            Explicit: { label: 'Selected files' },
          }}
          value={host.envMode ?? HostEnvMode.Default}
          onChange={(envMode: HostEnvMode) => change(set, { envMode, envFilePaths: [] })}
        />
      ),
    }),
    ...(host.envMode === HostEnvMode.Explicit
      ? [paths('envFilePaths', 'Environment files', '# .env\n# production.env')]
      : []),
  ];
  const settings = [
    ...(!draft && (stackId || isComposePath) ? sourceSettings : []),
    paths('profiles', 'Profiles', '# production'),
  ];
  const env = draft?.files.filter((f) => f.project).map((f) => f.path) ?? [];
  const explicit = env.length > 1 || (env.length === 1 && env[0] !== '.env');
  const newSelection: HostSelection | undefined = draft && {
    directory,
    composePaths: ['compose.yaml'],
    profiles: host.profiles,
    envMode: explicit
      ? HostEnvMode.Explicit
      : draft.files.some((f) => f.path === '.env' && !f.project)
        ? HostEnvMode.None
        : HostEnvMode.Default,
    envFilePaths: explicit ? env : [],
  };
  return {
    editor,
    files,
    settings,
    ready: ready && (!recovered || !!local),
    needsImport,
    snapshot: linked ? linkedView : view,
    reselect: () => {
      picked.current = pickKey(host);
    },
    revision: view?.revision,
    project: draft ? name : view?.project,
    dirty: draftDirty,
    resetDraft: () => setInspected(undefined),
    newSelection,
    newHostFiles: draft && [
      { path: 'compose.yaml', content: draft.compose },
      ...draft.files.map((file) => ({ path: file.path, content: file.content ?? '' })),
    ],
  };
}
