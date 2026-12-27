import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { FileText, FolderOpen, ShieldCheck } from 'lucide-react';
import {
  AdoptionIssueSeverity,
  StackImportKind,
  StackSource,
  HostEnvironment,
  type HostBindView,
  type HostProjectView,
  type HostFilePreviewView,
  type HostSelection,
} from '@/api/generated/api.types';
import {
  defineGroupField,
  defineField,
  defineSection,
  FieldInput,
  FieldSelect,
  FieldTextArea,
  FormShell,
} from '@/components/custom/form-builder';
import { AlertMessage } from '@/components/custom/alert-message';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { useMutate } from '@/lib/hooks';
import { requestErrorStatus, requestErrorMessage, notifyRequestError } from '@/lib/request-error';
import { deploymentFields } from './deployment-fields';
import { HostFilePreview } from './host-file-preview';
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

export function BindReview({ binds }: { binds?: HostBindView[] }) {
  if (!binds?.length) return null;
  return (
    <section className="space-y-2 text-sm" aria-label="Data mounts">
      <h4 className="font-medium">Data mounts</h4>
      <ul className="divide-y rounded-md border">
        {binds.map((bind) => (
          <li
            className="flex flex-wrap justify-between gap-2 px-3 py-2"
            key={JSON.stringify([bind.service, bind.target])}>
            <span className="break-all">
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
    filePath: initialPath ?? '',
    browse: !!initialSelection && !initialPath,
    loaded: undefined as HostFilePreviewView | undefined,
    loadError: '',
    approved: false,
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

// A changed form, an expired preview and a late response must all invalidate
// the same review, even when the new selection uses the same file name.
function useReviewLifetime(
  { platformId, onReview }: HostSelectionOptions,
  state: SelectionState,
  patch: (changes: Partial<SelectionState>) => void,
) {
  const { scope, loaded, ready } = state;
  const revision = useRef(0);

  useEffect(
    () => () => {
      if (platformId) onReview(null);
      revision.current++;
    },
    [scope, platformId, onReview],
  );
  useEffect(() => {
    if (!ready) return;
    const timeout = window.setTimeout(
      () => {
        revision.current++;
        patch({ ready: false, binds: [] });
        onReview(null);
      },
      5 * 60 * 1000,
    );
    return () => window.clearTimeout(timeout);
  }, [ready, onReview, scope, patch]);
  function invalidate() {
    revision.current++;
    patch({ busy: false, ready: false, binds: [], suggestion: undefined, occupied: undefined });
    onReview(null);
    const version = revision.current;
    return () => version === revision.current;
  }
  useEffect(() => {
    if (!loaded) return;
    const timer = window.setTimeout(
      () => {
        revision.current++;
        patch({
          loaded: undefined,
          busy: false,
          ready: false,
          binds: [],
          occupied: undefined,
          loadError: 'Load the Compose file again to refresh this selection.',
        });
        onReview(null);
      },
      5 * 60 * 1000,
    );
    return () => window.clearTimeout(timer);
  }, [loaded, onReview, scope, patch]);
  return invalidate;
}

// A private selection spans several FormBuilder fields. Never merge its paths,
// mount approvals, image evidence or review IDs into a browser draft.
export function useHostSelection(options: HostSelectionOptions) {
  const { platformId, imageRoots, roots, canLoadFile = false, onReview, importProject, onImport, linked } = options;
  const scope = JSON.stringify([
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
    filePath,
    browse,
    loaded,
    loadError,
    approved,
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
  const direct = canLoadFile && !linked && !browse;
  const needsApproval = loaded?.files.some((file) => ['configs', 'secrets', 'bind'].includes(file.role));
  const request = useMutate('reviewHostStackProjects', { meta: { suppressErrorToast: true } });
  const checkImport = useMutate('validateComposeProjectImportDraft', { meta: { suppressErrorToast: true } });
  const relink = useMutate('reviewHostStackSelection');
  const directoryOptions = roots.map((value) => ({
    value,
    label: value,
  }));
  const envPaths = mode === HostEnvironment.Explicit ? projectEnvPaths(invocation, env) : [];
  const invalidate = useReviewLifetime(options, state, patch);
  function resetFile() {
    invalidate();
    patch({ loaded: undefined, approved: false, loadError: '', automatic: false, images: undefined });
  }
  async function loadFile() {
    if (!direct || busy || !envPaths) return;
    const isCurrent = invalidate();
    patch({ approved: false, automatic: false, loaded: undefined, loadError: '' });
    patch({ busy: true });
    try {
      const { data } = await loader.savePrivate({
        platformId,
        data: {
          path: filePath,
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
      if (isCurrent()) patch({ loadError: requestErrorMessage(reason) });
    } finally {
      if (isCurrent()) patch({ busy: false });
    }
  }
  const canLoad = !!filePath && !!envPaths && (mode !== HostEnvironment.Explicit || envPaths.length > 0);
  const complete = loaded && !loaded.needsName && loaded.files.every((file) => file.optional || file.present);
  const canReviewFile = complete && (!importProject || loaded.canRender) && (!needsApproval || approved);
  const canUseImages = direct ? loaded?.canRender : imageRoots?.includes(rootId);
  const imageError = validateStackBuildImageBindings(publishedBindings(images), true);
  if (!platformId) return null;

  function choose(candidate?: HostProjectView) {
    invalidate();
    patch({ images: undefined, automatic: false });
    setProjectOptions(candidate);
  }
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
        data: { rootId, selection: preview ? selection : undefined },
      });
      if (!isCurrent()) return;
      if (preview && result.data.linkReviewId) {
        onReview({
          platformId,
          spec: selection,
          hostReviewId: result.data.linkReviewId,
          ...(direct ? { fromFile: true } : {}),
        });
        patch({ binds: result.data.binds ?? [], suggestion: result.data.suggestedName ?? undefined, ready: true });
      } else {
        patch({ projects: result.data.candidates, incomplete: result.data.incomplete });
      }
    } catch (error) {
      if (!isCurrent() || linked) return;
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
        } catch {
          // Keep the original refusal for a reserved or unverifiable project.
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
  const switchSource = canLoadFile && roots.length > 0 && !linked && (
    <Button
      type="button"
      className="self-start"
      size="sm"
      variant="outline"
      onClick={() => {
        choose();
        patch({
          projects: [],
          incomplete: false,
          loaded: undefined,
          loadError: '',
          approved: false,
          browse: !browse,
          rootId: roots[0] ?? '',
          filePath: '',
        });
      }}>
      <FolderOpen /> {browse ? 'Enter a file path' : 'Browse shared directories'}
    </Button>
  );

  const file = defineField<StackInput>({
    key: 'hostPath',
    label: 'Compose file on host',
    description: 'Use the full path on the Docker host. Loading a file does not share its parent directory.',
    render: () => (
      <div className="flex min-w-0 flex-col gap-3">
        <div className="flex flex-wrap gap-2">
          <FieldInput
            autoComplete="off"
            spellCheck={false}
            className="min-w-0 flex-[1_1_18rem] font-mono"
            placeholder="/opt/stacks/photos/compose.yaml"
            value={filePath}
            onChange={(next: string) => {
              if (
                filePath &&
                filePath.slice(0, filePath.lastIndexOf('/') + 1) !== next.slice(0, next.lastIndexOf('/') + 1)
              )
                setProjectOptions();
              resetFile();
              patch({ filePath: next });
            }}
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
        {switchSource}
        {loadError && (
          <p role="alert" className="text-sm text-status-danger-foreground">
            {loadError}
          </p>
        )}
        {loaded && <HostFilePreview preview={loaded} />}
        {complete && needsApproval && (
          <label htmlFor={fieldId + '-mounts'} className="flex items-start gap-2 text-sm">
            <Checkbox
              id={fieldId + '-mounts'}
              checked={approved}
              onCheckedChange={(value) => {
                invalidate();
                patch({ approved: value === true });
              }}
            />
            Allow the listed mounts for this stack with the access shown.
          </label>
        )}
      </div>
    ),
  });
  const directory = defineField<StackInput>({
    key: 'spec.rootId',
    label: 'Host directory',
    render: () => (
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

        {switchSource}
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
    navigation: { icon: FileText },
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
  const review = defineField<StackInput>({
    key: 'hostReviewId',
    ignoreFormDisabled: linked?.revalidate,
    label: linked ? 'Review changes' : importProject ? 'Import review' : 'Link review',
    navigation: { icon: ShieldCheck },
    render: () => (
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
        <p className="text-sm text-muted-foreground">
          {linked
            ? 'Revoke both approvals first. Confirming updates the files Citadel may monitor and preserves the comparison baseline. Replaced storage requires a fresh container review.'
            : importProject
              ? 'Keep the original Compose project name. Import Project will compare these files with all existing project containers before confirmation.'
              : 'Linking leaves Docker unchanged. Existing projects require import. Deployment stays off.'}
        </p>
        <Button
          className="self-start"
          type="button"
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
          {importProject ? 'Use selection' : 'Review selection'}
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
                onClick={() => (direct ? onImport(occupied, filePath) : onImport(occupied))}>
                Import Stack
              </Button>
            }>
            Keep the selected files and review the containers in {occupied.projectName} before importing.
          </AlertMessage>
        )}
        <p className="text-sm text-muted-foreground">
          Citadel encrypts saved YAML and environment values. Older versions can contain old passwords.
        </p>
        <BindReview binds={binds} />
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
          <AlertMessage type="info" title="Ready to link">
            Link {loaded?.selection.projectName ?? projectName} within five minutes of{' '}
            {direct ? 'loading the file' : 'review'}. No containers or files will change.
          </AlertMessage>
        )}
      </div>
    ),
  });
  return { files, settings, imageOptions, review: !direct || complete ? [review] : [] };
}

export function HostSelectionField(options: HostSelectionOptions) {
  const fields = useHostSelection(options);
  const [update, setUpdate] = useState<Partial<StackInput>>({});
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
