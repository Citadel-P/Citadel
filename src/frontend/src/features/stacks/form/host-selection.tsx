import { useEffectEvent, useLayoutEffect, useRef, useState } from 'react';
import { Link } from 'react-router';
import { CircleAlert, Files, FileText } from 'lucide-react';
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
  defineGroupField,
  FieldInput,
  formEditorClass,
  ItemSelector,
  type FieldChange,
} from '@/components/custom/form-builder';
import { Button } from '@/components/ui/button';
import { AlertMessage } from '@/components/custom/alert-message';
import { useMutate } from '@/lib/hooks';
import { MonacoToArrayEditor } from '@/lib/monaco';
import { requestErrorMessage } from '@/lib/request-error';
import { dirtyHostStack } from './host-state';
import type { StackInput } from './form';
import { HostEditor } from './host-editor';

export function hostFromPath(path: string, prior?: HostSelection): HostSelection {
  const slash = path.lastIndexOf('/');
  const within = prior?.directory && prior.composePaths[0]?.includes('/') && path.startsWith(prior.directory + '/');
  const directory = within ? prior.directory : slash < 0 ? '' : path.slice(0, slash) || '/';
  return {
    directory,
    composePaths: [path.slice(within ? directory.length + 1 : slash + 1), ...(prior?.composePaths.slice(1) ?? [])],
    envMode: prior?.envMode ?? HostEnvMode.Default,
    envFilePaths: prior?.envFilePaths ?? [],
    profiles: prior?.profiles ?? [],
    workingDirectory: prior?.workingDirectory,
  };
}

function absolute(host: HostSelection) {
  return (host.directory === '/' ? '/' : host.directory ? host.directory + '/' : '') + (host.composePaths[0] ?? '');
}

type Props = {
  stackId?: string;
  rowVersion: number;
  canView: boolean;
  platformId?: string;
  saved?: HostSelection;
  host: HostSelection;
  project?: string | null;
  importing: boolean;
  suggestName: (name: string) => void;
  writable: boolean;
  selectable: boolean;
  updatedAt: number;
  access: string;
  lookup?: LookupResourceInfo[];
};

export function useHostSelection({
  stackId,
  rowVersion,
  canView,
  platformId,
  saved,
  host,
  project,
  importing,
  suggestName,
  writable,
  selectable,
  updatedAt,
  access,
  lookup,
}: Props) {
  const scope = JSON.stringify([access, stackId, platformId, host, project, importing]);
  const [view, setReview] = useState<HostFilesView>();
  const [selection, setSelection] = useState(scope);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [projects, setProjects] = useState<string[]>();
  const [canBrowse, setCanBrowse] = useState(false);
  const discovery = JSON.stringify([platformId, access, importing, selectable, importing && project]);
  const [suggestions, setSuggestions] = useState(discovery);
  if (selection !== scope) {
    setSelection(scope);
    setReview(undefined);
    setError('');
    setBusy(false);
  }
  if (suggestions !== discovery) {
    setSuggestions(discovery);
    setProjects(undefined);
    setCanBrowse(false);
  }
  const operation = useRef<AbortController>(undefined);
  const picked = useRef<string | undefined>(undefined);
  const pickKey = (value: HostSelection) => JSON.stringify([discovery, stackId, value.directory, value.composePaths]);
  const { savePrivate } = useMutate('hostStackFiles', { meta: { suppressErrorToast: true } });
  const dirty = useAtomValue(dirtyHostStack);
  const locked = !selectable || (!!stackId && dirty === stackId);
  const path = absolute(host);
  const linked = !!stackId && JSON.stringify(saved) === JSON.stringify(host);
  const existing = view?.existingStackId && view.existingStackId !== stackId ? view.existingStackId : undefined;
  const ready = linked || (!!view?.revision && !view.problem && !existing);
  const needsImport = ready && !stackId && !importing && !!view?.containers.length;

  async function load(action: 'Discover' | 'Preview') {
    if (!platformId || !selectable) return;
    if (action === 'Preview' && !/\.ya?ml$/.test(path)) {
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
  // Preview only a deliberate pick, after FormBuilder commits the selection.
  // Typing and restoring a local draft must never read a file automatically.
  const previewPick = useEffectEvent(() => {
    const next = picked.current;
    picked.current = undefined;
    if (next && next === pickKey(host) && !locked && !linked) void load('Preview');
  });
  useLayoutEffect(() => {
    previewPick();
    return () => operation.current?.abort();
  }, [scope]);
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
        if (hintProject && !signal.aborted) setError(requestErrorMessage(e));
      });
  });
  useLayoutEffect(() => {
    const controller = new AbortController();
    void hints(controller.signal);
    return () => controller.abort();
  }, [discovery]);

  function change(set: FieldChange<StackInput>, patch: Partial<HostSelection>) {
    set((prev) => ({ spec: { ...prev.spec, $type: 'Host', host: { ...host, ...patch } } as StackSpec }));
  }
  const canLoad = !!platformId && path.startsWith('/') && !busy && !locked;
  const files = defineGroupField<StackInput>({
    id: 'host-files',
    label: 'Files',
    title: 'Files',
    navigation: { icon: Files },
    items: [
      defineField<StackInput>({
        key: 'spec.host',
        label: 'Compose file on host',
        description: 'Use the full path on the Linux Docker host. Original files may contain credentials.',
        ignoreFormDisabled: true,
        render: (_, set) => (
          <div className="flex min-w-0 flex-col gap-3">
            <div className="flex flex-wrap items-center gap-2">
              <FieldInput
                value={path}
                disabled={locked}
                placeholder="/opt/stacks/photos/compose.yaml"
                className="min-w-0 flex-[1_1_18rem] font-mono"
                onChange={(v: string) => change(set, hostFromPath(v, host))}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    if (canLoad) void load('Preview');
                  }
                }}
              />
              {!linked && (
                <Button type="button" disabled={!canLoad} onClick={() => load('Preview')}>
                  <FileText />
                  Load Compose file
                </Button>
              )}
              {selectable && canBrowse && (
                <Button
                  type="button"
                  variant="outline"
                  disabled={!platformId || busy || locked}
                  onClick={() => load('Discover')}>
                  Browse projects
                </Button>
              )}
            </div>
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
                    path && host.directory && p.startsWith(host.directory + '/')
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
            {view && (
              <div className="flex flex-wrap items-baseline gap-x-4 gap-y-1 text-sm wrap-anywhere">
                <strong>{view.project}</strong>
                <span>
                  <span className="text-muted-foreground">Services</span> {view.services.join(', ')}
                </span>
                {view.containers.length ? (
                  <span>
                    <span className="text-muted-foreground">Containers</span> {view.containers.join(', ')}
                  </span>
                ) : (
                  <span className="text-muted-foreground">No existing containers</span>
                )}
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
            {platformId && (linked || view) && !existing && (
              <HostEditor
                key={scope + (view?.revision ?? '')}
                platformId={platformId}
                request={linked ? { stackId } : { host, project: project || undefined }}
                firstPath={host.composePaths[0]}
                preview={view}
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
                writable={linked && writable}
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
  const settings = [
    defineField<StackInput>({
      key: 'spec.host.directory',
      label: 'Project directory',
      description: 'All file paths below are relative to this directory.',
      disabled: locked,
      render: (_, set) => (
        <FieldInput
          value={host.directory}
          placeholder="/opt/stacks/photos"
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
    paths('profiles', 'Profiles', '# production'),
  ];
  return { files, settings, ready, needsImport, revision: view?.revision, project: view?.project };
}
