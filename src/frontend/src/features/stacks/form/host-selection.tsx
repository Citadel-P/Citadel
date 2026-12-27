import { useCallback, useEffect, useEffectEvent, useId, useLayoutEffect, useRef, useState } from 'react';
import { Files, FileText, FolderOpen, ShieldCheck } from 'lucide-react';
import {
  AdoptionIssueSeverity,
  StackImportKind,
  StackSource,
  HostEnvironment,
  type HostBindView,
  type HostProjectFileView,
  type HostProjectView,
  type HostFilePreviewView,
  type HostSelection,
} from '@/api/generated/api.types';
import {
  defineGroupField,
  defineField,
  defineSection,
  type FieldChange,
  FieldInput,
  FieldSelect,
  FieldTextArea,
  FormShell,
} from '@/components/custom/form-builder';
import { AlertMessage } from '@/components/custom/alert-message';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { useAuthContext } from '@/features/auth/auth-context';
import { useMutate } from '@/lib/hooks';
import {
  canShowCachedResource,
  requestErrorStatus,
  requestErrorMessage,
  notifyRequestError,
} from '@/lib/request-error';
import { deploymentFields } from './deployment-fields';
import { HostFilePreview, HostProjectFiles } from './host-file-preview';
import {
  composeSettings,
  imageAndUpdateFields,
  type ImageFields,
  projectNameField,
  workingDirectoryField,
} from './compose-fields';
import { publishedBindings, validateStackBuildImageBindings } from './build-image-bindings';
import type { StackInput } from './form';

export type LinkReview = {
  platformId: string;
  spec: HostSelection & { $type: 'Host' };
  hostReviewId: string;
  automaticHostMembership?: boolean;
  fromFile?: boolean;
};
const lines = (value: string) => value.split(/\r?\n/).filter(Boolean);
// Only the --env-file arguments use the CLI invocation directory.
// Store project-relative selectors so later opens cannot resolve them twice.
function projectEnvPaths(directory: string, value: string) {
  function resolve(start: string[], path: string) {
    if (!path || path.startsWith('/') || path.includes('\\') || path.endsWith('/')) return;
    const result = [...start];
    for (const component of path.split('/')) {
      if (!component) return;
      if (component === '.') continue;
      if (component === '..') {
        if (!result.length) return;
        result.pop();
      } else result.push(component);
    }
    return result;
  }
  const base = resolve([], directory || '.');
  if (!base) return;
  const paths = [];
  for (const file of lines(value)) {
    if (/^(?:.*\/)?\.{1,2}$/.test(file)) return;
    const selected = resolve(base, file);
    if (!selected?.length) return;
    paths.push(selected.join('/'));
  }
  return paths;
}

function isMount(file: HostProjectFileView) {
  return ['configs', 'secrets', 'bind'].includes(file.role);
}

// Both captures list inputs in CLI order. Mounts are reviewed separately.
function matchesPreview(loaded: HostProjectFileView[], reviewed: HostProjectFileView[]) {
  const currentInputs = reviewed.filter((file) => !isMount(file));
  const inputs = loaded.filter((file) => !isMount(file));
  return (
    inputs.length === currentInputs.length &&
    inputs.every((file, index) => {
      const current = currentInputs[index];
      return (
        file.path === current.path &&
        file.role === current.role &&
        file.present === current.present &&
        file.optional === current.optional &&
        file.content === current.content
      );
    })
  );
}

export function BindReview({ binds = [], files = [] }: { binds?: HostBindView[]; files?: HostProjectFileView[] }) {
  // Keep the access being approved visible even for overridden declarations.
  const declarations = files.filter(
    (file) =>
      isMount(file) &&
      file.present &&
      !binds.some((bind) => bind.source === file.path && bind.readOnly === file.readOnly),
  );
  if (!binds.length && !declarations.length) return null;
  return (
    <section className="space-y-2 text-sm" aria-label="Data mounts">
      <h4 className="font-medium">Data mounts</h4>
      <ul className="divide-y rounded-md border">
        {declarations.map((file) => (
          <li
            className="flex flex-wrap justify-between gap-2 px-3 py-2"
            key={JSON.stringify([file.path, file.role, file.readOnly])}>
            <code className="break-all">{file.path}</code>
            <span className="text-muted-foreground">
              {file.role === 'configs' ? 'Configuration · ' : file.role === 'secrets' ? 'Secret · ' : ''}
              {file.readOnly ? 'Read-only' : 'Read/write'}
            </span>
          </li>
        ))}
        {binds.map((bind) => (
          <li
            className="flex flex-wrap justify-between gap-2 px-3 py-2"
            key={JSON.stringify([bind.service, bind.target])}>
            <span className="break-all">
              {bind.source && (
                <>
                  <code>{bind.source}</code> →{' '}
                </>
              )}
              {bind.service} · {bind.target}
            </span>
            <span className="text-muted-foreground">
              {bind.directory ? 'Directory' : 'File'} · {bind.readOnly ? 'Read-only' : 'Read/write'} ·{' '}
              {bind.createHostPath == null
                ? 'Creation enabled by Compose default'
                : bind.createHostPath
                  ? 'Creation enabled'
                  : 'Creation disabled'}
            </span>
          </li>
        ))}
      </ul>
      {binds.some((bind) => bind.createHostPath !== false) && (
        <AlertMessage type="warning" title="Keep bind sources and their parents stable">
          Docker can create a directory if a source disappears during deployment, even for a read-only mount. To prevent
          automatic creation, use long syntax with <code>create_host_path: false</code>.
        </AlertMessage>
      )}
    </section>
  );
}

type HostSelectionOptions = {
  platformId: string;
  roots: string[];
  imageRoots?: string[];
  importProject?: string;
  initialSelection?: HostSelection;
  canLoadFile?: boolean;
  hostPath?: string;
  initialPath?: string;
  onImport?: (selection: LinkReview['spec'], path?: string) => void;
  linked?: { stackId: string; selection: HostSelection; revalidate: boolean };
  onReview: (value: LinkReview | null) => void;
};

function selectionState(
  scope: string,
  { initialPath, initialSelection, linked, roots, importProject }: HostSelectionOptions,
) {
  const prior = linked?.selection ?? initialSelection;
  return {
    scope,
    initialPath,
    browse: !!initialSelection && !initialPath,
    loaded: undefined as HostFilePreviewView | undefined,
    reviewedProject: undefined as { files: HostProjectFileView[]; selection: HostSelection } | undefined,
    loadError: '',
    fileAccessDenied: false,
    occupied: undefined as LinkReview['spec'] | undefined,
    automatic: false,
    images: prior?.images,
    changedFiles: [] as string[],
    rootId: prior?.rootId ?? roots[0] ?? '',
    projects: [] as HostProjectView[],
    incomplete: false,
    projectDirectory: prior?.projectDirectory ?? '',
    projectName: importProject ?? prior?.projectName ?? '',
    paths: prior?.composePaths.slice(initialPath ? 1 : 0).join('\n') ?? '',
    base: prior?.workingDirectory ?? '',
    profiles: prior?.profiles.join(', ') ?? '',
    mode: prior?.envMode ?? HostEnvironment.Default,
    env: prior?.envFilePaths.join('\n') ?? '',
    invocation: '',
    suggestion: undefined as string | undefined,
    binds: [] as HostBindView[],
    ready: false,
    busy: false,
  };
}

type SelectionState = ReturnType<typeof selectionState>;

// Discard private Host state when the credential bound to the review changes.
// Never put bearer material into component keys, URLs or the query cache.
export function usePrivateSession() {
  const { accessToken } = useAuthContext();
  const [session, setSession] = useState({ credential: accessToken, revision: 0 });
  if (session.credential !== accessToken) setSession({ credential: accessToken, revision: session.revision + 1 });
  return session.revision;
}

// Ignore late responses even when the next selection uses the same file name.
function useReviewLifetime(
  { platformId, onReview, linked }: HostSelectionOptions,
  state: SelectionState,
  patch: (changes: Partial<SelectionState>) => void,
) {
  const { scope, ready } = state;
  const changingLink = !!linked;
  const revision = useRef(0);

  useLayoutEffect(
    () => () => {
      if (platformId) onReview(null);
      revision.current++;
    },
    [scope, platformId, onReview],
  );
  useEffect(() => {
    // Only changes to an already linked Stack use a timed review.
    if (!changingLink || !ready) return;
    const timeout = window.setTimeout(
      () => {
        revision.current++;
        patch({ ready: false, binds: [] });
        onReview(null);
      },
      5 * 60 * 1000,
    );
    return () => window.clearTimeout(timeout);
  }, [changingLink, ready, onReview, scope, patch]);
  function invalidate() {
    revision.current++;
    patch({
      busy: false,
      ready: false,
      binds: [],
      reviewedProject: undefined,
      suggestion: undefined,
      occupied: undefined,
    });
    onReview(null);
    const version = revision.current;
    return () => version === revision.current;
  }
  return invalidate;
}

// Only the typed Compose path belongs to the Stack draft. The preview,
// project overrides, approvals, image evidence and review stay in memory.
export function useHostSelection(options: HostSelectionOptions) {
  const { platformId, imageRoots, roots, canLoadFile = false, onReview, importProject, onImport, linked } = options;
  const session = usePrivateSession();
  const scope = JSON.stringify([
    session,
    platformId,
    importProject,
    canLoadFile,
    roots,
    imageRoots,
    linked?.stackId,
    linked?.revalidate,
  ]);
  const [state, setState] = useState(() => selectionState(scope, options));
  if (scope !== state.scope) setState(selectionState(scope, options));
  const {
    browse,
    loaded,
    reviewedProject,
    loadError,
    occupied,
    automatic,
    images,
    changedFiles,
    rootId,
    projects,
    incomplete,
    projectDirectory,
    projectName,
    paths,
    base,
    profiles,
    mode,
    env,
    invocation,
    suggestion,
    binds,
    ready,
    busy,
  } = state;
  const fieldId = useId();
  const patch = useCallback(
    (changes: Partial<typeof state>) => {
      setState((current) => (current.scope === scope ? { ...current, ...changes } : current));
    },
    [scope],
  );
  const loader = useMutate('previewHostStackFile', { meta: { suppressErrorToast: true } });
  const filePath = options.hostPath ?? state.initialPath ?? '';
  const direct = canLoadFile && !linked && !browse;
  const needsApproval = loaded?.files.some(isMount);
  const request = useMutate('reviewHostStackProjects', { meta: { suppressErrorToast: true } });
  const checkImport = useMutate('validateComposeProjectImportDraft', { meta: { suppressErrorToast: true } });
  const relink = useMutate('reviewHostStackSelection');
  const directoryOptions = roots.map((value) => ({
    value,
    label: value,
  }));
  const envPaths = mode === HostEnvironment.Explicit ? projectEnvPaths(invocation, env) : [];
  const invalidate = useReviewLifetime(options, state, patch);
  function setProjectOptions(candidate?: HostProjectView) {
    patch({
      projectDirectory: candidate?.directory ?? '',
      projectName:
        importProject ?? (candidate && /^[a-z0-9][a-z0-9_-]*$/.test(candidate.directory) ? candidate.directory : ''),
      paths: candidate?.files.length === 1 ? candidate.files[0] : '',
      base: '',
      profiles: '',
      mode: HostEnvironment.Default,
      env: '',
      invocation: '',
    });
  }
  function resetFile(reason?: unknown) {
    invalidate();
    const status = requestErrorStatus(reason);
    const fileAccessDenied = direct && (status === 401 || status === 403);
    patch({
      loaded: undefined,
      loadError: direct && status === 409 ? 'Load the Compose file again to review the current inputs.' : '',
      automatic: false,
      ...(status !== 409 && { images: undefined }),
      fileAccessDenied,
      ...(fileAccessDenied && { initialPath: undefined }),
    });
  }
  // FormBuilder can replace a path during draft restoration without firing
  // the input's change handler. Invalidate before displaying the next path.
  const previous = useRef({ scope, filePath });
  const pathChanged = useEffectEvent((before: string) => {
    if (!direct) return;
    if (before && before.slice(0, before.lastIndexOf('/') + 1) !== filePath.slice(0, filePath.lastIndexOf('/') + 1))
      setProjectOptions();
    // Typing the rest of a path has nothing left to revoke. Avoid rebuilding
    // the whole form a second time for each keystroke.
    if (busy || loaded || ready || loadError || images || state.fileAccessDenied || state.initialPath) resetFile();
  });
  useLayoutEffect(() => {
    if (previous.current.scope === scope && previous.current.filePath !== filePath)
      pathChanged(previous.current.filePath);
    previous.current = { scope, filePath };
  }, [scope, filePath]);
  async function loadFile() {
    if (!direct || busy || !envPaths) return;
    const isCurrent = invalidate();
    patch({ automatic: false, loaded: undefined, loadError: '', busy: true });
    try {
      const { data } = await loader.savePrivate({
        platformId,
        data: {
          path: filePath,
          includeCompose: true,
          projectName: projectName || undefined,
          additionalComposePaths: lines(paths),
          workingDirectory: base || undefined,
          profiles: profiles
            .split(',')
            .map((p) => p.trim())
            .filter(Boolean),
          envMode: mode,
          envFilePaths: envPaths,
        },
      });
      if (!isCurrent()) return;
      patch({ images: data.canRender ? images : undefined, loaded: data, rootId: data.selection.rootId });
    } catch (reason) {
      if (!isCurrent()) return;
      const status = requestErrorStatus(reason);
      if (status === 401 || status === 403) {
        resetFile(reason);
        notifyRequestError(reason);
      } else patch({ loadError: requestErrorMessage(reason) });
    } finally {
      if (isCurrent()) patch({ busy: false });
    }
  }
  const canLoad = !!filePath && !!envPaths && (mode !== HostEnvironment.Explicit || envPaths.length > 0);
  const complete = loaded && !loaded.needsName && loaded.files.every((file) => file.optional || file.present);
  const canReviewFile = complete && (!importProject || loaded.canRender);
  const canUseImages = direct ? loaded?.canRender : imageRoots?.includes(rootId);
  const imageError = validateStackBuildImageBindings(publishedBindings(images), true);
  if (!platformId) return null;

  function choose(candidate?: HostProjectView) {
    invalidate();
    patch({ images: undefined, automatic: false });
    setProjectOptions(candidate);
  }
  async function submit(preview: boolean) {
    const isCurrent = invalidate();
    if (preview && (!envPaths || imageError)) return;
    if (direct && !canReviewFile) return;
    const selection: LinkReview['spec'] =
      direct && loaded
        ? { ...loaded.selection, $type: 'Host', images }
        : {
            $type: 'Host',
            rootId,
            projectDirectory,
            projectName,
            composePaths: lines(paths),
            images,
            workingDirectory: base || undefined,
            envMode: mode,
            envFilePaths: envPaths ?? [],
            profiles: profiles
              .split(',')
              .map((p) => p.trim())
              .filter(Boolean),
            destroyBeforeDeploy: false,
          };
    patch({ busy: true });
    try {
      if (importProject && preview) {
        onReview({
          platformId,
          spec: selection,
          hostReviewId: '',
          fromFile: direct,
          automaticHostMembership: automatic && !!canUseImages,
        });
        patch({ ready: true });
        return;
      }
      if (linked) {
        const { data } = await relink.savePrivate({ stackId: linked.stackId, data: { selection } });
        if (!isCurrent() || !data.reviewId) return;
        onReview({ platformId, spec: selection, hostReviewId: data.reviewId });
        patch({ changedFiles: data.changedFiles, binds: data.binds, ready: true });
        return;
      }
      const result = await request.savePrivate({
        platformId,
        data: {
          rootId,
          selection: preview ? selection : undefined,
          ...(preview && canLoadFile && { includeCompose: true }),
        },
      });
      if (!isCurrent()) return;
      if (preview && result.data.linkReviewId) {
        const files = result.data.files ?? [];
        if (direct && loaded && !matchesPreview(loaded.files, files)) {
          patch({
            loaded: undefined,
            loadError: 'The project files changed. Load the Compose file again to review the current inputs.',
          });
          return;
        }
        onReview({
          platformId,
          spec: selection,
          hostReviewId: result.data.linkReviewId,
          ...(direct ? { fromFile: true } : {}),
        });
        patch({
          binds: result.data.binds ?? [],
          reviewedProject: direct || !files.length ? undefined : { files, selection },
          suggestion: result.data.suggestedName ?? undefined,
          ready: true,
        });
      } else {
        patch({ projects: result.data.candidates, incomplete: result.data.incomplete });
      }
    } catch (error) {
      if (!isCurrent() || linked) return;
      if (!canShowCachedResource(error)) {
        resetFile(error);
        return notifyRequestError(error);
      }
      if (preview && onImport && !importProject && requestErrorStatus(error) === 409) {
        // A conflict alone does not establish that the project is unmanaged.
        // Check the same live IDs, permissions and reservations as Import Stack.
        try {
          const { data } = await checkImport.savePrivate({
            platformId,
            projectName: selection.projectName,
            data: {
              name: selection.projectName,
              stackSource: StackSource.Host,
              spec: selection,
              importKind: StackImportKind.ComposeProject,
            },
          });
          if (!isCurrent()) return;
          if (
            data.previewFingerprint &&
            !data.issues.some((issue) => issue.severity === AdoptionIssueSeverity.Blocker)
          ) {
            patch({ occupied: selection });
            return;
          }
        } catch (reason) {
          if (isCurrent() && !canShowCachedResource(reason)) {
            resetFile(reason);
            return notifyRequestError(reason);
          }
        }
      }
      if (isCurrent()) notifyRequestError(error);
    } finally {
      if (isCurrent()) patch({ busy: false });
    }
  }

  function changeOption(changes: Partial<typeof state>) {
    if (direct) resetFile();
    else invalidate();
    patch(changes);
  }
  const switchSource = (set: FieldChange<StackInput>) =>
    canLoadFile &&
    roots.length > 0 &&
    !linked && (
      <Button
        type="button"
        className="self-start"
        size="sm"
        variant="outline"
        onClick={() => {
          choose();
          set({ hostPath: undefined });
          patch({
            projects: [],
            incomplete: false,
            loaded: undefined,
            loadError: '',
            browse: !browse,
            rootId: roots[0] ?? '',
            initialPath: undefined,
          });
        }}>
        <FolderOpen /> {browse ? 'Enter a file path' : 'Browse shared directories'}
      </Button>
    );

  const file = defineField<StackInput>({
    key: 'hostPath',
    label: 'Compose file on host',
    description:
      'Enter the full path on the Docker host. The preview shows the original YAML, including any inline credentials.',
    render: (_, set) => (
      <div className="flex min-w-0 flex-col gap-3">
        <div className="flex flex-wrap gap-2">
          <FieldInput
            autoComplete="off"
            spellCheck={false}
            className="min-w-0 flex-[1_1_18rem] font-mono"
            placeholder="/opt/stacks/photos/compose.yaml"
            value={filePath}
            onChange={(next: string) => set({ hostPath: next })}
            onKeyDown={(event) => {
              if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
                event.preventDefault();
                if (canLoad) void loadFile();
              }
            }}
          />
          <Button type="button" disabled={busy || !canLoad} onClick={() => void loadFile()}>
            <FileText /> {busy && !loaded ? 'Loading…' : 'Load Compose file'}
          </Button>
        </div>
        {switchSource(set)}
        {loadError && (
          <p role="alert" className="text-sm text-status-danger-foreground">
            {loadError}
          </p>
        )}
        {loaded && <HostFilePreview preview={loaded} platformId={platformId} onDenied={resetFile} />}
        {loaded && <BindReview files={loaded.files} binds={binds} />}
        {complete && renderReview(set)}
      </div>
    ),
  });
  const directory = defineField<StackInput>({
    key: 'spec.rootId',
    label: 'Host directory',
    render: (_, set) => (
      <div className="flex min-w-0 flex-col gap-3">
        <div className="flex flex-wrap items-end gap-2">
          <div className="min-w-40 flex-1 space-y-1">
            {directoryOptions.length === 1 ? (
              <p className="break-all font-mono text-sm">{directoryOptions[0].label}</p>
            ) : (
              <FieldSelect
                value={rootId}
                options={directoryOptions}
                onChange={(value) => {
                  patch({ rootId: value });
                  choose();
                  patch({ projects: [], incomplete: false });
                }}
                placeholder="Select directory"
              />
            )}
          </div>
          <Button type="button" variant="outline" disabled={!rootId || busy} onClick={() => void submit(false)}>
            <FolderOpen />
            Find projects
          </Button>
        </div>
        {!!projects.length && (
          <div className="max-h-48 divide-y overflow-auto rounded-md border">
            {projects.map((project) => (
              <button
                type="button"
                key={project.directory}
                className="flex w-full flex-wrap justify-between gap-2 px-3 py-2 text-sm hover:bg-muted"
                onClick={() => choose(project)}>
                <span className="break-all font-medium">{project.directory}</span>
                <span className="text-muted-foreground">{project.files.join(', ')}</span>
              </button>
            ))}
          </div>
        )}
        {incomplete && (
          <p className="text-sm text-muted-foreground">
            Only some projects are shown. Enter the directory to select another project.
          </p>
        )}

        {switchSource(set)}
      </div>
    ),
  });
  const composeFiles = defineField<StackInput>({
    key: 'spec.composePaths',
    label: direct ? 'Additional Compose files, one path per line' : 'Compose files in order, one path per line',
    disabled: linked?.revalidate,
    render: () => (
      <FieldTextArea
        value={paths}
        onChange={(paths) => changeOption({ paths })}
        placeholder={direct ? 'compose.override.yaml' : 'compose.yaml\noverrides/prod.yaml'}
      />
    ),
  });
  const files = defineGroupField<StackInput>({
    id: 'host-files',
    navigation: { icon: Files },
    label: 'Host files',
    items: direct
      ? [file]
      : [
          ...(!linked
            ? [
                directory,
                defineField<StackInput>({
                  key: 'spec.projectDirectory',
                  label: 'Project directory',
                  render: () => (
                    <FieldInput
                      value={projectDirectory}
                      onChange={(projectDirectory) => {
                        choose();
                        patch({ projectDirectory });
                      }}
                      placeholder="photos"
                    />
                  ),
                }),
              ]
            : []),
          composeFiles,
        ],
  });
  const settings = [
    ...(!linked
      ? [
          projectNameField(!!importProject, {
            value: projectName,
            onChange: (projectName) => changeOption({ projectName }),
          }),
        ]
      : []),
    ...(direct ? [composeFiles] : []),
    workingDirectoryField({ value: base, onChange: (base) => changeOption({ base }) }),
    defineField<StackInput>({
      key: 'spec.profiles',
      label: 'Profiles',
      render: () => (
        <FieldInput
          value={profiles}
          placeholder="Comma-separated names"
          onChange={(profiles) => changeOption({ profiles })}
        />
      ),
    }),
    defineField<StackInput>({
      key: 'spec.envMode',
      label: 'Project environment',
      render: () => (
        <FieldSelect
          aria-label="Project environment"
          options={[
            { value: HostEnvironment.Default, label: 'Default .env' },
            { value: HostEnvironment.Explicit, label: 'Selected files' },
            { value: HostEnvironment.None, label: 'None' },
          ]}
          value={mode}
          onChange={(mode: HostEnvironment) => changeOption({ mode })}
        />
      ),
    }),
    ...(mode === HostEnvironment.Explicit
      ? [
          defineField<StackInput>({
            key: 'hostInvocation',
            label: 'Directory where you run Compose',
            description: 'Only --env-file paths use this directory. Enter it relative to the project root.',
            render: () => (
              <FieldInput
                value={invocation}
                placeholder="Project root"
                onChange={(invocation) => changeOption({ invocation })}
              />
            ),
          }),
          defineField<StackInput>({
            key: 'spec.envFilePaths',
            label: 'Environment files in order, one path per line',
            render: () => (
              <div className="space-y-2 text-sm">
                <FieldTextArea value={env} onChange={(env) => changeOption({ env })} />
                {!envPaths ? (
                  <p role="alert" className="text-sm text-destructive">
                    Choose paths inside the project directory.
                  </p>
                ) : (
                  envPaths.length > 0 && (
                    <div className="break-all text-sm text-muted-foreground">
                      Environment files from the project root
                      <ol className="list-inside list-decimal">
                        {envPaths.map((path, index) => (
                          <li key={index}>{path}</li>
                        ))}
                      </ol>
                    </div>
                  )
                )}
              </div>
            ),
          }),
        ]
      : []),
  ];
  const imageOptions: ImageFields = {
    host: true,
    stackId: linked?.stackId,
    value: images,
    disabled: linked?.revalidate,
    unavailable:
      canUseImages || images
        ? undefined
        : direct && !loaded
          ? 'Load a Compose file to select a registry.'
          : 'A supported Compose plugin and deployment access are required.',
    onChange: (images) => {
      invalidate();
      patch({ images });
    },
  };
  function renderReview(set: FieldChange<StackInput>) {
    const action = needsApproval
      ? importProject
        ? 'Allow mounts and use selection'
        : 'Allow mounts and review'
      : importProject
        ? 'Use selection'
        : 'Review selection';
    return (
      <div className="flex min-w-0 flex-col gap-3">
        {importProject && canUseImages && (
          <label htmlFor={fieldId + '-automatic'} className="flex items-start gap-2 text-sm md:col-span-2">
            <Checkbox
              id={fieldId + '-automatic'}
              checked={automatic}
              onCheckedChange={(value) => {
                invalidate();
                patch({ automatic: value === true });
              }}
            />
            <span>
              Enable Automatic membership on import
              <span className="block text-muted-foreground">
                Matching replacements will inherit Stack access, including granted logs and terminal access. Trust all
                project and Docker writers. Deployments stay off.
              </span>
            </span>
          </label>
        )}

        {imageError && (
          <p role="alert" className="text-sm text-status-danger-foreground">
            {imageError}
          </p>
        )}
        {reviewedProject && (
          <HostProjectFiles
            files={reviewedProject.files}
            source={{ platformId, selection: reviewedProject.selection, onDenied: resetFile }}
          />
        )}
        {!direct && <BindReview binds={binds} />}
        <p id={fieldId + '-review'} className="text-sm text-muted-foreground">
          {needsApproval && 'Allow the access shown above for this stack only. '}
          {linked
            ? 'Revoke both approvals first. Confirming updates the files Citadel may monitor and preserves the comparison baseline. Replaced storage requires a fresh container review.'
            : importProject
              ? 'Keep the original Compose project name. Import Project will compare these files with all existing project containers before confirmation.'
              : 'Linking leaves containers unchanged. Deployment stays off.'}
        </p>
        <Button
          className="h-auto max-w-full self-start whitespace-normal"
          type="button"
          aria-describedby={fieldId + '-review'}
          variant="outline"
          disabled={
            busy ||
            !!imageError ||
            (direct
              ? !canReviewFile
              : !rootId ||
                !projectName ||
                !projectDirectory ||
                !paths ||
                !envPaths ||
                (mode === HostEnvironment.Explicit && !envPaths.length))
          }
          onClick={() => void submit(true)}>
          <ShieldCheck />
          {action}
        </Button>
        {occupied && onImport && (
          <AlertMessage
            type="warning"
            title="This Compose project already has containers"
            defaultExpanded
            action={
              <Button
                type="button"
                variant="outline"
                onClick={() => {
                  if (!direct) return onImport(occupied);
                  set({ hostPath: undefined });
                  onImport(occupied, filePath);
                }}>
                Import Stack
              </Button>
            }>
            Keep the selected files and review the containers in {occupied.projectName} before importing.
          </AlertMessage>
        )}
        {ready && linked && (
          <p className="break-all text-sm">
            {changedFiles.length
              ? 'Differences from the linked version · ' + changedFiles.join(', ')
              : 'No file differences from the linked version.'}
          </p>
        )}
        {ready && !direct && suggestion && suggestion !== projectName && !linked && !importProject && (
          <div className="flex flex-wrap items-center gap-2 text-sm">
            <span>Compose suggests {suggestion}. Your explicit project name takes precedence.</span>
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => {
                invalidate();
                patch({ projectName: suggestion });
              }}>
              Use {suggestion}
            </Button>
          </div>
        )}
        {ready && !linked && !importProject && (
          <p role="status" className="text-sm font-medium text-status-success-foreground">
            Ready to link
          </p>
        )}
      </div>
    );
  }
  const review = defineField<StackInput>({
    key: 'hostReviewId',
    ignoreFormDisabled: linked?.revalidate,
    label: linked ? 'Review changes' : importProject ? 'Import review' : 'Link review',
    navigation: { icon: ShieldCheck },
    render: (_, set) => renderReview(set),
  });
  return {
    files,
    settings,
    imageOptions,
    review: direct ? [] : [review],
    resetFile,
    fileAccessDenied: state.fileAccessDenied,
  };
}

export function HostSelectionField(options: HostSelectionOptions) {
  const [update, setUpdate] = useState<Partial<StackInput>>({});
  const fields = useHostSelection({ ...options, hostPath: update.hostPath ?? options.hostPath });
  if (!fields) return null;
  return (
    <FormShell<StackInput>
      disabled={options.linked?.revalidate}
      mode="edit"
      original={{}}
      update={update}
      setUpdate={setUpdate}
      onSave={null}
      schema={{
        general: defineSection<StackInput>({
          items: [fields.files, ...imageAndUpdateFields(fields.imageOptions), ...fields.review],
        }),
        Advanced: defineSection<StackInput>({
          title: 'Advanced',
          items: [
            composeSettings(fields.settings),
            ...deploymentFields({
              host: true,
              isComposeImport: !!options.importProject,
              duplicating: false,
              operationalGuardrailsEnabled: false,
            }),
          ],
        }),
      }}
    />
  );
}
