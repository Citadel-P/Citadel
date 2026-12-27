import { useEffect, useId, useRef, useState } from 'react';
import { useAuthContext } from '@/features/auth/auth-context';
import { canShowCachedResource, requestErrorStatus, notifyRequestError } from '@/lib/request-error';
import { HostEditor } from './host-editor';
import { HostImages } from './host-images';
import { useNavigate } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import { FileText, FolderOpen, ShieldCheck } from 'lucide-react';
import {
  AdoptionIssueSeverity,
  StackImportKind,
  StackSource,
  HostBindChangeKind,
  HostEnvironment,
  HostReviewAction,
  type HostPolicyReviewView,
  type HostBindView,
  type HostProjectView,
  type HostDirectoryView,
  type HostSelection,
  type HostSelectionReviewView,
  type HostComparisonView,
  type HostDecisionsView,
  type HostDeploymentPreview,
  type HostAttemptView,
  type HostDocumentView,
  type StackView,
} from '@/api/generated/api.types';
import { FieldSelect } from '@/components/custom/form-builder';
import { AlertMessage } from '@/components/custom/alert-message';
import { StateBadge } from '@/components/custom/state-badge';
import { ProfileTimestamp } from '@/components/custom/timestamp';
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Input } from '@/components/ui/input';
import { Textarea } from '@/components/ui/textarea';
import { useMutate } from '@/lib/hooks';

export type LinkReview = {
  platformId: string;
  spec: HostSelection & { $type: 'Host' };
  hostReviewId: string;
  automaticHostMembership?: boolean;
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

const bindChangeLabels: Record<HostBindChangeKind, string> = {
  [HostBindChangeKind.Added]: 'Bind added',
  [HostBindChangeKind.Removed]: 'Bind removed',
  [HostBindChangeKind.SourceChanged]: 'Source path changed',
  [HostBindChangeKind.OptionsChanged]: 'Mount options changed',
  [HostBindChangeKind.Replaced]: 'Source or parent replaced',
};

function BindReview({ binds }: { binds?: HostBindView[] }) {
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

export function HostSelectionField({
  platformId,
  imageRoots,
  roots,
  directories,
  onReview,
  importProject,
  initialSelection,
  onImport,
  linked,
}: {
  platformId: string;
  roots: string[];
  directories?: HostDirectoryView[];
  imageRoots?: string[];
  importProject?: string;
  initialSelection?: HostSelection;
  onImport?: (selection: LinkReview['spec']) => void;
  linked?: { stackId: string; selection: HostSelection; revalidate: boolean };
  onReview: (value: LinkReview | null) => void;
}) {
  const request = useMutate('reviewHostStackProjects', { meta: { suppressErrorToast: true } });
  const checkImport = useMutate('validateComposeProjectImportDraft', { meta: { suppressErrorToast: true } });
  const [occupied, setOccupied] = useState<LinkReview['spec']>();
  const relink = useMutate('reviewHostStackSelection');
  const prior = linked?.selection ?? initialSelection;
  const [automatic, setAutomatic] = useState(false);
  const [images, setImages] = useState<HostSelection['images']>(prior?.images);
  const [changedFiles, setChangedFiles] = useState<string[]>([]);
  const [rootId, setRoot] = useState(prior?.rootId ?? roots[0] ?? '');
  const directoryOptions = roots.map((value) => ({
    value,
    label: directories?.find((directory) => directory.rootId === value)?.path ?? value,
  }));
  const [projects, setProjects] = useState<HostProjectView[]>([]);
  const [incomplete, setIncomplete] = useState(false);
  const [projectDirectory, setDirectory] = useState(prior?.projectDirectory ?? '');
  const [projectName, setName] = useState(importProject ?? prior?.projectName ?? '');
  const [paths, setPaths] = useState(prior?.composePaths.join('\n') ?? '');
  const [base, setBase] = useState(prior?.workingDirectory ?? '');
  const [profiles, setProfiles] = useState(prior?.profiles.join(', ') ?? '');
  const [mode, setMode] = useState(prior?.envMode ?? HostEnvironment.Default);
  const [env, setEnv] = useState(prior?.envFilePaths.join('\n') ?? '');
  const [invocation, setInvocation] = useState('');
  const [suggestion, setSuggestion] = useState<string>();
  const envPaths = mode === HostEnvironment.Explicit ? projectEnvPaths(invocation, env) : [];
  const [binds, setBinds] = useState<HostBindView[]>([]);
  const [ready, setReady] = useState(false);
  const fieldId = useId();
  const [busy, setBusy] = useState(false);
  const revision = useRef(0);

  useEffect(
    () => () => {
      onReview(null);
      revision.current++;
    },
    [onReview],
  );
  useEffect(() => {
    if (!ready) return;
    const timeout = window.setTimeout(
      () => {
        revision.current++;
        setReady(false);
        setBinds([]);
        onReview(null);
      },
      5 * 60 * 1000,
    );
    return () => window.clearTimeout(timeout);
  }, [ready, onReview]);
  function invalidate() {
    revision.current++;
    setBusy(false);
    setReady(false);
    setBinds([]);
    setSuggestion(undefined);
    setOccupied(undefined);
    onReview(null);
  }
  function choose(candidate?: HostProjectView) {
    invalidate();
    setImages(undefined);
    setAutomatic(false);
    setDirectory(candidate?.directory ?? '');
    setName(
      importProject ?? (candidate && /^[a-z0-9][a-z0-9_-]*$/.test(candidate.directory) ? candidate.directory : ''),
    );
    setPaths(candidate?.files.length === 1 ? candidate.files[0] : '');
    setBase('');
    setProfiles('');
    setMode(HostEnvironment.Default);
    setEnv('');
    setInvocation('');
  }
  async function submit(preview: boolean) {
    invalidate();
    const version = revision.current;
    if (preview && !envPaths) return;
    const selection: LinkReview['spec'] = {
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
    setBusy(true);
    try {
      if (importProject && preview) {
        onReview({
          platformId,
          spec: selection,
          hostReviewId: '',
          automaticHostMembership: automatic && !!imageRoots?.includes(rootId),
        });
        setReady(true);
        return;
      }
      if (linked) {
        const { data } = await relink.savePrivate({ stackId: linked.stackId, data: { selection } });
        if (version !== revision.current || !data.reviewId) return;
        onReview({ platformId, spec: selection, hostReviewId: data.reviewId });
        setChangedFiles(data.changedFiles);
        setBinds(data.binds);
        setReady(true);
        return;
      }
      const result = await request.savePrivate({
        platformId,
        data: { rootId, selection: preview ? selection : undefined },
      });
      if (version !== revision.current) return;
      if (preview && result.data.linkReviewId) {
        onReview({ platformId, spec: selection, hostReviewId: result.data.linkReviewId });
        setBinds(result.data.binds ?? []);
        setSuggestion(result.data.suggestedName ?? undefined);
        setReady(true);
      } else {
        setProjects(result.data.candidates);
        setIncomplete(result.data.incomplete);
      }
    } catch (error) {
      if (version !== revision.current || linked) return;
      if (preview && onImport && !importProject && requestErrorStatus(error) === 409) {
        // A conflict alone does not establish that the project is unmanaged.
        // Check the same live IDs, permissions and reservations as Import Stack.
        try {
          const { data } = await checkImport.savePrivate({
            platformId,
            projectName,
            data: {
              name: projectName,
              stackSource: StackSource.Host,
              spec: selection,
              importKind: StackImportKind.ComposeProject,
            },
          });
          if (version !== revision.current) return;
          if (
            data.previewFingerprint &&
            !data.issues.some((issue) => issue.severity === AdoptionIssueSeverity.Blocker)
          ) {
            setOccupied(selection);
            return;
          }
        } catch {
          // Keep the original refusal for a reserved or unverifiable project.
        }
      }
      if (version === revision.current) notifyRequestError(error);
    } finally {
      if (version === revision.current) setBusy(false);
    }
  }
  return (
    <div className="flex flex-col gap-4">
      {!linked && (
        <>
          <div className="flex flex-wrap items-end gap-2">
            <div className="min-w-40 flex-1 space-y-1">
              <span className="text-sm font-medium">Host directory</span>
              {directoryOptions.length === 1 ? (
                <p className="break-all font-mono text-sm">{directoryOptions[0].label}</p>
              ) : (
                <FieldSelect
                  value={rootId}
                  options={directoryOptions}
                  onChange={(value) => {
                    setRoot(value);
                    choose();
                    setProjects([]);
                    setIncomplete(false);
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
        </>
      )}
      <fieldset disabled={linked?.revalidate} className="grid gap-3 md:grid-cols-2" onChange={invalidate}>
        {!linked && (
          <>
            <label htmlFor={fieldId + '-0'} className="space-y-1 text-sm">
              Project directory
              <Input
                id={fieldId + '-0'}
                value={projectDirectory}
                onChange={(e) => setDirectory(e.target.value)}
                placeholder="photos"
              />
            </label>
            <label htmlFor={fieldId + '-1'} className="space-y-1 text-sm">
              Compose project name
              <Input
                id={fieldId + '-1'}
                value={projectName}
                readOnly={!!importProject}
                onChange={(e) => setName(e.target.value)}
                placeholder="family_photos"
              />
            </label>
          </>
        )}
        <label htmlFor={fieldId + '-2'} className="space-y-1 text-sm md:col-span-2">
          Compose files in order, one path per line
          <Textarea
            id={fieldId + '-2'}
            rows={2}
            value={paths}
            onChange={(e) => setPaths(e.target.value)}
            placeholder={'compose.yaml\noverrides/prod.yaml'}
          />
        </label>
        <div className="space-y-1 text-sm">
          <label htmlFor={fieldId + '-3'}>Working directory</label>
          <Input
            id={fieldId + '-3'}
            value={base}
            onChange={(e) => setBase(e.target.value)}
            placeholder="Parent of the first file"
            aria-describedby={fieldId + '-base-help'}
          />
          <span id={fieldId + '-base-help'} className="block text-xs text-muted-foreground">
            Enter <code>.</code> to use the project root for relative paths and the default .env file.
          </span>
        </div>
        <label htmlFor={fieldId + '-4'} className="space-y-1 text-sm">
          Profiles
          <Input
            id={fieldId + '-4'}
            value={profiles}
            onChange={(e) => setProfiles(e.target.value)}
            placeholder="Comma-separated names"
          />
        </label>
        <div className="space-y-1 md:col-span-2">
          <span className="text-sm">Project environment</span>
          <FieldSelect
            aria-label="Project environment"
            options={[
              { value: HostEnvironment.Default, label: 'Default .env' },
              { value: HostEnvironment.Explicit, label: 'Selected files' },
              { value: HostEnvironment.None, label: 'None' },
            ]}
            value={mode}
            onChange={(v: HostEnvironment) => {
              invalidate();
              setMode(v);
            }}
          />
        </div>
        {mode === HostEnvironment.Explicit && (
          <div className="space-y-2 md:col-span-2">
            <label htmlFor={fieldId + '-cwd'} className="block space-y-1 text-sm">
              Directory where you run Compose
              <Input
                id={fieldId + '-cwd'}
                placeholder="Project root"
                value={invocation}
                onChange={(e) => setInvocation(e.target.value)}
              />
            </label>
            <p className="text-sm text-muted-foreground">
              Relative to the project root. Only --env-file paths use this directory. Enter Compose files and the
              working directory relative to the project root.
            </p>
            <label htmlFor={fieldId + '-5'} className="block space-y-1 text-sm">
              Environment files in order, one path per line
              <Textarea id={fieldId + '-5'} rows={2} value={env} onChange={(e) => setEnv(e.target.value)} />
            </label>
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
        )}
        {importProject && imageRoots?.includes(rootId) && (
          <label htmlFor={fieldId + '-automatic'} className="flex items-start gap-2 text-sm md:col-span-2">
            <Checkbox
              id={fieldId + '-automatic'}
              checked={automatic}
              onCheckedChange={(value) => {
                invalidate();
                setAutomatic(value === true);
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
        {(imageRoots?.includes(rootId) || !!images) && (
          <HostImages
            stackId={linked?.stackId}
            value={images}
            onChange={(next) => {
              invalidate();
              setImages(next);
            }}
          />
        )}
      </fieldset>
      <p className="text-sm text-muted-foreground">
        {linked
          ? 'Revoke both approvals first. Confirming updates the files Citadel may monitor and preserves the comparison baseline. Replaced storage requires a fresh container review.'
          : importProject
            ? 'Keep the original Compose project name. Import Project will compare these files with all existing project containers before confirmation.'
            : 'Link files only. The project must have no Docker resources. Container access stays Strict and project deployments are off.'}
      </p>
      <Button
        className="self-start"
        type="button"
        variant="outline"
        disabled={
          busy ||
          !rootId ||
          !projectName ||
          !projectDirectory ||
          !paths ||
          !envPaths ||
          (mode === HostEnvironment.Explicit && !envPaths.length)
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
            <Button type="button" variant="outline" onClick={() => onImport(occupied)}>
              Import Stack
            </Button>
          }>
          Keep the selected files and review the containers in {occupied.projectName} before importing.
        </AlertMessage>
      )}
      <p className="text-sm text-muted-foreground">
        Citadel retains selected YAML and literal environment values encrypted. An older version may contain an earlier
        password.
      </p>
      <BindReview binds={binds} />
      {ready && linked && (
        <p className="break-all text-sm">
          {changedFiles.length
            ? 'Differences from the linked version · ' + changedFiles.join(', ')
            : 'No file differences from the linked version.'}
        </p>
      )}
      {ready && suggestion && suggestion !== projectName && !linked && !importProject && (
        <div className="flex flex-wrap items-center gap-2 text-sm">
          <span>Compose suggests {suggestion}. Your explicit project name takes precedence.</span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => {
              invalidate();
              setName(suggestion);
            }}>
            Use {suggestion}
          </Button>
        </div>
      )}
      {ready && !linked && !importProject && (
        <AlertMessage type="info" title="Ready to link">
          Save within five minutes to link {projectName}. No containers or files will change.
        </AlertMessage>
      )}
    </div>
  );
}

function LinkedSelection({
  stack,
  comparison,
  onClose,
}: {
  stack: StackView;
  comparison: HostComparisonView;
  onClose: (committed: boolean) => void;
}) {
  const change = useMutate('reviewHostStackSelection');
  const queryClient = useQueryClient();
  const [pending, setPending] = useState<LinkReview | null>(null);
  const [saving, setSaving] = useState(false);
  async function commit() {
    if (!pending) return;
    setSaving(true);
    try {
      await change.savePrivate({
        stackId: stack.id,
        data: { selection: pending.spec, reviewId: pending.hostReviewId },
      });
      onClose(true);
      void queryClient.invalidateQueries({ queryKey: ['getStack', { stackId: stack.id }] });
    } catch {
      setPending(null);
    } finally {
      setSaving(false);
    }
  }
  return (
    <fieldset disabled={saving} className="space-y-3 rounded-md border p-3">
      <legend className="px-1 text-sm font-medium">
        {comparison.requiresReview ? 'Revalidate restored link' : 'Change monitored inputs'}
      </legend>
      <p className="text-sm">
        Stack Read exposes approved services. Stack Logs and Terminal permissions allow those users to read logs or open
        a shell. Review inherited permissions and finish editing first. Confirming closes any open draft.
      </p>
      <HostSelectionField
        platformId={stack.platformId ?? ''}
        roots={[comparison.selection.rootId]}
        imageRoots={stack.capabilities?.canRevokeHostDecisions ? [comparison.selection.rootId] : []}
        onReview={setPending}
        linked={{ stackId: stack.id, selection: comparison.selection, revalidate: comparison.requiresReview }}
      />
      <div className="flex flex-wrap gap-2">
        <Button type="button" disabled={!pending || saving} onClick={() => void commit()}>
          Confirm selection
        </Button>
        <Button type="button" variant="outline" onClick={() => onClose(false)}>
          Cancel
        </Button>
      </div>
    </fieldset>
  );
}

const deploymentWarning =
  'Citadel can stop or replace a newer revision deployed by another tool during this operation. Coordinate CLI and CI changes first. Strict controls access to replacement containers. It cannot stop concurrent Compose writes.';

function MountWarning() {
  return (
    <AlertMessage type="warning" title="Check bind sources">
      If a source disappears after verification, Compose may create an empty directory in its place. Check backing disks
      and coordinate storage changes first.
    </AlertMessage>
  );
}

function MembershipReview({
  stack,
  comparison,
  releaseId,
}: {
  stack: StackView;
  comparison?: HostComparisonView;
  releaseId?: string;
}) {
  const ownership = useMutate('reviewHostOwnership');
  const deployment = useMutate('reviewHostDeploymentAuthorization');
  const client = useQueryClient();
  const [preview, setPreview] = useState<{ action: HostReviewAction; review: HostPolicyReviewView }>();
  const [busy, setBusy] = useState(false);
  const admin = stack.capabilities?.canRevokeHostDecisions;
  const limitsId = useId();
  const [maxReplicas, setMaxReplicas] = useState('');
  const [allowNetwork, setAllowNetwork] = useState(false);
  const [service, setService] = useState('');
  const [variable, setVariable] = useState('');
  const [literal, setLiteral] = useState('');
  const [failed, setFailed] = useState(false);
  const hasLiteral = !!(service || variable || literal);
  const invalid =
    !!(hasLiteral && (!service || !variable)) ||
    (!!maxReplicas && (!Number.isInteger(+maxReplicas) || +maxReplicas < 1 || +maxReplicas > 128));
  const pendingRequest = useRef<AbortController | null>(null);
  useEffect(() => () => pendingRequest.current?.abort(), []);
  async function submit(action: HostReviewAction, reviewId?: string) {
    setBusy(true);
    setPreview(undefined);
    setFailed(false);
    const request = new AbortController();
    pendingRequest.current?.abort();
    // A tab switch may cancel a preview. Once the operator confirms,
    // keep the mutation and its invalidation alive through navigation.
    pendingRequest.current = reviewId ? null : request;
    try {
      const method = action === HostReviewAction.Deployment ? deployment : ownership;
      const { data } = await method.savePrivate({
        stackId: stack.id,
        data: {
          action,
          reviewId,
          releaseId,
          acknowledge: !!reviewId,
          ...(action === HostReviewAction.Automatic
            ? {
                maxReplicasPerService: maxReplicas ? Number(maxReplicas) : undefined,
                allowDefaultNetworkReplacement: allowNetwork || undefined,
                allowedLiteral: hasLiteral ? { service, name: variable, value: literal } : undefined,
              }
            : {}),
        },
        params: { signal: request.signal },
      });
      if (request.signal.aborted) return;
      if (!reviewId && data.reviewId) setPreview({ action, review: data });
      if (reviewId) void client.invalidateQueries({ queryKey: ['getStack', { stackId: stack.id }] });
    } catch {
      if (!request.signal.aborted) setFailed(true);
    } finally {
      if (!request.signal.aborted) setBusy(false);
    }
  }
  return (
    <fieldset disabled={busy} className="space-y-3 rounded-md border p-3 text-sm">
      <legend className="px-1 font-medium">Container access and deployment</legend>
      {failed && (
        <p role="alert">
          {releaseId
            ? 'Could not verify the running images, settings and storage against this release. Review the current containers and permissions before granting access.'
            : 'Could not verify access. Check the files, pending containers, limits and current permissions, then review again.'}
        </p>
      )}
      {preview ? (
        <div className="space-y-2">
          {preview.action === HostReviewAction.Automatic && hasLiteral && (
            <p className="break-all">
              Additional non-secret value for {service} · {variable} = {JSON.stringify(literal)}
            </p>
          )}
          <p>Services · {preview.review.services.join(', ')}</p>
          {preview.review.expiresAt && (
            <p>
              Review expires <ProfileTimestamp value={preview.review.expiresAt} />
            </p>
          )}
          <ul className="max-h-48 space-y-1 overflow-y-auto break-all text-xs">
            {preview.review.effects?.map((effect, i) => (
              <li key={i}>{effect}</li>
            ))}
          </ul>
          <ul className="max-h-44 overflow-y-auto font-mono text-xs">
            {preview.review.members.map((id) => (
              <li key={id} className="break-all">
                {id}
              </li>
            ))}
          </ul>
          <AlertMessage type="warning" title="Review access and coordinate changes">
            {preview.action === HostReviewAction.Deployment
              ? deploymentWarning
              : preview.action === HostReviewAction.Decline
                ? 'New IDs will remain blocked until an explicit review.'
                : 'Stack Read exposes approved services. Stack Logs and Terminal permissions allow those users to read logs or open a shell. Review inherited permissions before confirming. Trusted Docker writers can introduce matching workloads. Citadel cannot identify who created a container.'}
          </AlertMessage>
          {preview.action === HostReviewAction.Deployment && comparison && comparison.binds.length > 0 && (
            <MountWarning />
          )}
          <div className="flex flex-wrap gap-2">
            <Button type="button" onClick={() => void submit(preview.action, preview.review.reviewId ?? undefined)}>
              Confirm {preview.action}
            </Button>
            <Button type="button" variant="outline" onClick={() => setPreview(undefined)}>
              Cancel
            </Button>
          </div>
        </div>
      ) : (
        <div className="flex flex-wrap gap-2">
          <Button type="button" variant="outline" onClick={() => void submit(HostReviewAction.Admit)}>
            {releaseId ? 'Review current IDs against this release' : 'Review current IDs'}
          </Button>
          {comparison && (
            <>
              <Button type="button" variant="outline" onClick={() => void submit(HostReviewAction.Decline)}>
                Review exclusions
              </Button>
              {admin && !comparison.automaticMembership && (
                <>
                  <details className="w-full">
                    <summary className="cursor-pointer">Optional Automatic membership limits</summary>
                    <div className="mt-2 grid gap-3">
                      <p className="text-muted-foreground text-xs">
                        By default, keep the declared replica count, literal values and existing networks. Enabling
                        these exceptions extends access to matching replacements.
                      </p>
                      <label htmlFor={`${limitsId}-replicas`} className="grid gap-1">
                        Maximum replicas per service
                        <Input
                          id={`${limitsId}-replicas`}
                          type="number"
                          min={1}
                          max={128}
                          placeholder="Use the Compose limits"
                          value={maxReplicas}
                          onChange={(event) => setMaxReplicas(event.target.value)}
                        />
                      </label>
                      <label htmlFor={`${limitsId}-network`} className="flex items-center gap-2">
                        <Checkbox
                          id={`${limitsId}-network`}
                          checked={allowNetwork}
                          onCheckedChange={(value) => setAllowNetwork(value === true)}
                        />
                        Allow a new private default network after an observed shutdown with unchanged named storage
                      </label>
                      <p>
                        Allow one additional non-secret environment value. Leave these fields empty to keep the current
                        values.
                      </p>
                      <div className="grid gap-2 md:grid-cols-3">
                        <label htmlFor={`${limitsId}-service`}>
                          Service
                          <Input
                            id={`${limitsId}-service`}
                            maxLength={128}
                            autoComplete="off"
                            value={service}
                            onChange={(event) => setService(event.target.value)}
                          />
                        </label>
                        <label htmlFor={`${limitsId}-variable`}>
                          Variable
                          <Input
                            id={`${limitsId}-variable`}
                            maxLength={128}
                            autoComplete="off"
                            value={variable}
                            onChange={(event) => setVariable(event.target.value)}
                          />
                        </label>
                        <label htmlFor={`${limitsId}-literal`}>
                          Additional value
                          <Input
                            id={`${limitsId}-literal`}
                            maxLength={256}
                            autoComplete="off"
                            value={literal}
                            onChange={(event) => setLiteral(event.target.value)}
                          />
                        </label>
                      </div>
                      {invalid && (
                        <p role="alert">
                          Use a whole number from 1 to 128 and specify both service and variable for an additional
                          value.
                        </p>
                      )}
                    </div>
                  </details>
                  <Button
                    type="button"
                    variant="outline"
                    disabled={invalid}
                    onClick={() => void submit(HostReviewAction.Automatic)}>
                    Review Automatic membership
                  </Button>
                </>
              )}
              {admin && !comparison.deploymentAuthorized && (
                <Button type="button" variant="outline" onClick={() => void submit(HostReviewAction.Deployment)}>
                  Review deployment approval
                </Button>
              )}
            </>
          )}
        </div>
      )}
    </fieldset>
  );
}

function HostApprovals({ stackId }: { stackId: string }) {
  const membership = useMutate('getHostStackOwnership');
  const deployment = useMutate('getHostStackDeploymentAuthorization');
  const revokeOwnership = useMutate('revokeHostStackOwnership');
  const revokeDeployment = useMutate('revokeHostStackDeploymentAuthorization');
  const queryClient = useQueryClient();
  const [decisions, setDecisions] = useState<HostDecisionsView>();
  const [busy, setBusy] = useState(false);
  async function inspect(decisionId?: string) {
    setBusy(true);
    setDecisions(undefined);
    try {
      if (decisionId) {
        const revoke = decisionId === decisions?.automatic ? revokeOwnership : revokeDeployment;
        await revoke.savePrivate({ stackId, data: { decisionId } });
        void queryClient.invalidateQueries({ queryKey: ['getStack', { stackId }] });
      } else {
        const [owners, approvals] = await Promise.all([
          membership.savePrivate({ stackId }),
          deployment.savePrivate({ stackId }),
        ]);
        setDecisions({ ...owners.data, deployment: approvals.data.deployment });
      }
    } catch {
      /* The private request reports failures. */
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="flex flex-wrap items-center gap-2 text-sm">
      <Button type="button" variant="outline" disabled={busy} onClick={() => void inspect()}>
        Check approvals
      </Button>
      {decisions && (
        <span>
          {decisions.automatic ? 'Automatic' : 'Strict'} · {decisions.pendingCount} pending
          {decisions.lastVerified && (
            <>
              {' '}
              · Last check <ProfileTimestamp value={decisions.lastVerified} />
            </>
          )}
          {decisions.reason && <span className="block text-muted-foreground">{decisions.reason}</span>}
        </span>
      )}
      {decisions && !decisions.automatic && !decisions.deployment && <span>No active approvals</span>}
      {decisions?.automatic && (
        <Button
          type="button"
          variant="outline"
          disabled={busy}
          onClick={() => void inspect(decisions.automatic ?? undefined)}>
          Revoke Automatic membership
        </Button>
      )}
      {decisions?.deployment && (
        <Button
          type="button"
          variant="outline"
          disabled={busy}
          onClick={() => void inspect(decisions.deployment ?? undefined)}>
          Revoke deployment approval
        </Button>
      )}
    </div>
  );
}

// Remount the private subtree synchronously when the credential changes.
// Never put bearer material into component keys, URLs or the query cache.
function usePrivateSession() {
  const { accessToken } = useAuthContext();
  const [session, setSession] = useState({ credential: accessToken, revision: 0 });
  if (session.credential !== accessToken) setSession({ credential: accessToken, revision: session.revision + 1 });
  return session.revision;
}

export function HostSourcePanel({ stack }: { stack: StackView }) {
  const session = usePrivateSession();
  return (
    <PrivateSource
      key={JSON.stringify([
        stack.id,
        stack.platformId,
        session,
        stack.capabilities?.canReadHostFiles,
        stack.capabilities?.canChangeHostSelection,
        stack.capabilities?.canReviewHostSource,
        stack.capabilities?.canReviewHostMembers,
        stack.capabilities?.canRevokeHostDecisions,
        stack.capabilities?.canUnmanage,
        stack.capabilities?.canViewReleases,
      ])}
      stack={stack}
    />
  );
}

function AttemptRecovery({
  stack,
  attempt,
  reload,
}: {
  stack: StackView;
  attempt: HostAttemptView;
  reload: () => void;
}) {
  const recovery = useMutate('resolveHostStackAttempt');
  const [handle, setHandle] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const client = useQueryClient();
  const controller = useRef<AbortController | null>(null);
  useEffect(() => () => controller.current?.abort(), []);
  async function recover() {
    if (busy) return;
    const request = new AbortController();
    controller.current = request;
    setBusy(true);
    setFailed(false);
    try {
      const { data } = await recovery.savePrivate({
        stackId: stack.id,
        attemptId: attempt.id,
        data: { reviewId: handle },
        params: { signal: request.signal },
      });
      if (request.signal.aborted) return;
      setHandle(data.reviewId ?? undefined);
      if (!data.reviewId) {
        void client.invalidateQueries({ queryKey: ['getStack', { stackId: stack.id }] });
        reload();
      }
    } catch {
      if (!request.signal.aborted) {
        setFailed(true);
        setHandle(undefined);
      }
    } finally {
      if (!request.signal.aborted) setBusy(false);
    }
  }
  return (
    <div className="space-y-2">
      {handle && (
        <AlertMessage type="warning" title="Close this interrupted attempt?">
          The release stays unchanged. If a command could have run, both approvals will be revoked and container access
          will require another review. Check live state independently.
        </AlertMessage>
      )}
      {failed && (
        <p role="alert">
          Cannot confirm that execution has stopped. Check current status and the original executor. An issued permit
          requires evidence of a host reboot.
        </p>
      )}
      <Button type="button" disabled={busy} variant="outline" onClick={() => void recover()}>
        {handle ? 'Confirm recovery' : 'Review interrupted command'}
      </Button>
      {handle && (
        <Button type="button" disabled={busy} variant="ghost" onClick={() => setHandle(undefined)}>
          Cancel
        </Button>
      )}
    </div>
  );
}

function HostAttempts({ stack }: { stack: StackView }) {
  const review = useMutate('reviewHostStackSource');
  const [attempts, setAttempts] = useState<HostAttemptView[]>();
  const [busy, setBusy] = useState(false);
  const controller = useRef<AbortController | null>(null);
  useEffect(() => () => controller.current?.abort(), []);
  async function load() {
    const request = new AbortController();
    controller.current?.abort();
    controller.current = request;
    setBusy(true);
    setAttempts(undefined);
    try {
      const { data } = await review.savePrivate({
        stackId: stack.id,
        data: { history: true },
        params: { signal: request.signal },
      });
      if (!request.signal.aborted && data && 'attempts' in data) setAttempts(data.attempts);
    } catch {
      // A failed authorization must leave no previously fetched history.
    } finally {
      if (!request.signal.aborted) setBusy(false);
    }
  }
  return (
    <section aria-label="Deployment attempts" className="space-y-2 text-sm">
      <Button type="button" disabled={busy} variant="outline" onClick={() => void load()}>
        Check deployment history
      </Button>
      {attempts && (
        <>
          <p className="text-muted-foreground">
            Last 100 attempts. Container creators are unknown. Access requires a separate membership check.
          </p>
          <ol className="max-h-96 space-y-3 overflow-y-auto">
            {attempts.map((item) => (
              <li className="space-y-1 rounded-md border p-3" key={item.id}>
                <strong>
                  {item.action} · {item.decision ?? (item.blocked ? 'In progress' : (item.command ?? 'Completed'))}
                  {item.current ? ' · Last confirmed' : ''}
                </strong>
                <div>{new Date(item.claimedAt * 1000).toLocaleString()}</div>
                {item.observedIds && (
                  <details>
                    <summary className="cursor-pointer">Observed containers ({item.observedIds.length})</summary>
                    <ul className="break-all font-mono text-xs">
                      {item.observedIds.map((id) => (
                        <li key={id}>{id}</li>
                      ))}
                    </ul>
                  </details>
                )}
                <p>
                  Command · {item.command ?? 'No completion'} · Verification · {item.verification ?? 'Unavailable'}
                </p>
                <p className="break-all text-muted-foreground">
                  Requested by {item.requestedBy} · Executor {item.executor ?? 'unassigned'}
                </p>
                {item.blocked && <p>New operations are blocked until this attempt is settled.</p>}
                {item.blocked && stack.capabilities?.canRevokeHostDecisions && (
                  <AttemptRecovery stack={stack} attempt={item} reload={() => void load()} />
                )}
                {item.current && item.releaseId && stack.capabilities?.canReviewHostMembers && (
                  <MembershipReview stack={stack} releaseId={item.releaseId} />
                )}
              </li>
            ))}
          </ol>
        </>
      )}
    </section>
  );
}

function HostMemberActions({ stack }: { stack: StackView }) {
  const commands = {
    Start: useMutate('startStacks'),
    Pause: useMutate('pauseStacks'),
    Resume: useMutate('resumeStacks'),
    Restart: useMutate('restartStacks'),
    Stop: useMutate('stopStacks'),
  };
  type Command = keyof typeof commands;
  const [confirm, setConfirm] = useState<Command>();
  const [pending, setPending] = useState(false);
  const [status, setStatus] = useState('');
  const cache = useQueryClient();
  async function run(action: Command) {
    if (pending || !stack.capabilities?.canExecute) return;
    setPending(true);
    setStatus('');
    try {
      const response = await commands[action].savePrivate({ data: [stack.id] });
      setStatus(
        response.data?.policyFindings?.length
          ? action + ' completed with policy findings. Review the Platform security report.'
          : action + ' completed.',
      );
    } catch {
      setStatus('Could not confirm all changes. Check the current container states before trying again.');
    } finally {
      setPending(false);
      setConfirm(undefined);
      void cache.invalidateQueries({ queryKey: ['getStack', { stackId: stack.id }] });
    }
  }
  return (
    <section aria-label="Approved containers" className="space-y-2 border-t pt-3">
      <h4 className="text-sm font-medium">Approved containers</h4>
      <div className="flex flex-wrap gap-2">
        {(Object.keys(commands) as Command[]).map((action) => (
          <Button
            type="button"
            key={action}
            size="sm"
            variant="outline"
            disabled={pending}
            onClick={() => setConfirm(action)}>
            {action}
          </Button>
        ))}
      </div>
      <p role="status" className="text-sm text-muted-foreground">
        {status}
      </p>
      <Dialog
        open={!!confirm}
        onOpenChange={(open) => {
          if (!open && !pending) setConfirm(undefined);
        }}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>
              {confirm} approved containers in {stack.name}?
            </DialogTitle>
            <DialogDescription>
              Citadel checks the approved IDs and their installed mounts before each action. Pending source changes stay
              on disk. A failure may leave some containers changed.
            </DialogDescription>
          </DialogHeader>
          <Button
            type="button"
            disabled={pending}
            onClick={() => {
              if (confirm) void run(confirm);
            }}>
            {confirm} containers
          </Button>
        </DialogContent>
      </Dialog>
    </section>
  );
}

function PrivateSource({ stack }: { stack: StackView }) {
  const observation = stack.stackUpdateState?.$type === 'Host' ? stack.stackUpdateState : undefined;
  const queryClient = useQueryClient();
  const review = useMutate('reviewHostStackSource');
  const unmanage = useMutate('unmanageHostStack');
  const [comparison, setComparison] = useState<HostComparisonView>();
  const [documents, setDocuments] = useState<HostDocumentView[]>();
  const [pendingSave, setPendingSave] = useState<string>();
  function discardPrivateView() {
    setDocuments(undefined);
    setComparison(undefined);
    setPendingSave(undefined);
    setMapping(undefined);
    setEditing(false);
  }
  const [reviewFailed, setReviewFailed] = useState(false);
  const [mapping, setMapping] = useState<HostSelectionReviewView>();
  const revalidate = useMutate('reviewHostStackSelection');
  const controller = useRef<AbortController | null>(null);
  useEffect(() => () => controller.current?.abort(), []);
  async function checkMapping() {
    controller.current?.abort();
    const request = new AbortController();
    controller.current = request;
    setBusy(true);
    try {
      const { data } = await revalidate.savePrivate({
        stackId: stack.id,
        data: { revalidate: true, reviewId: mapping?.reviewId },
        params: { signal: request.signal },
      });
      if (request.signal.aborted) return;
      if (data.reviewId) setMapping(data);
      else {
        setMapping(undefined);
        setDocuments(undefined);
        setComparison(undefined);
        setReviewFailed(false);
        void queryClient.invalidateQueries({ queryKey: ['getStack', { stackId: stack.id }] });
      }
    } catch (error) {
      if (!request.signal.aborted) {
        setMapping(undefined);
        if (!canShowCachedResource(error)) discardPrivateView();
      }
    } finally {
      if (!request.signal.aborted) setBusy(false);
    }
  }
  async function repair() {
    const request = new AbortController();
    controller.current?.abort();
    controller.current = request;
    setBusy(true);
    try {
      const { data } = await review.savePrivate({
        stackId: stack.id,
        data: { documents: true },
        params: { signal: request.signal },
      });
      if (!request.signal.aborted && data && 'documents' in data) {
        setDocuments(data.documents);
        setPendingSave(data.pendingSave ?? undefined);
      }
    } catch (error) {
      if (!request.signal.aborted && !canShowCachedResource(error)) discardPrivateView();
    } finally {
      if (!request.signal.aborted) setBusy(false);
    }
  }
  const fieldId = useId();
  const [busy, setBusy] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [editing, setEditing] = useState(false);
  const [project, setProject] = useState('');
  const navigate = useNavigate();
  async function check() {
    setBusy(true);
    const request = new AbortController();
    controller.current?.abort();
    controller.current = request;
    setEditing(false);
    setReviewFailed(false);
    setMapping(undefined);
    try {
      const { data } = await review.savePrivate({ stackId: stack.id, data: {}, params: { signal: request.signal } });
      if (request.signal.aborted) return;
      if (data && 'selection' in data) {
        setComparison(data);
        setDocuments(
          data.requiresReview
            ? undefined
            : data.fileIds?.map((fileId, index) => ({ fileId, path: data.selection.composePaths[index] })),
        );
      }
      // A successful review advances the check time even when the status
      // stays the same and there is no realtime invalidation.
      void queryClient.invalidateQueries({ queryKey: ['getStack', { stackId: stack.id }] });
    } catch (error) {
      if (!request.signal.aborted) {
        if (!canShowCachedResource(error)) discardPrivateView();
        setReviewFailed(true);
        setComparison(undefined);
      }
    } finally {
      if (!request.signal.aborted) setBusy(false);
    }
  }
  async function detach() {
    setBusy(true);
    try {
      await unmanage.savePrivate({ stackId: stack.id, data: { rowVersion: stack.rowVersion, projectName: project } });
      void queryClient.invalidateQueries({ queryKey: ['listStacks'] });
      navigate('/stacks', { replace: true });
    } catch {
      setConfirm(false);
      setProject('');
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="space-y-4">
      <section className="space-y-4 rounded-lg border bg-card p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h3 className="text-sm font-medium">Host source files</h3>
            <p className="text-sm text-muted-foreground">
              {stack.status === 'Created'
                ? (observation?.hasVerifiedMembers ? 'Imported' : 'Linked') + ' · No Citadel deployment yet'
                : 'Confirmed release v' + stack.version}
            </p>
          </div>
          {stack.capabilities?.canReviewHostSource && (
            <Button type="button" variant="outline" disabled={busy} onClick={() => void check()}>
              <FileText />
              Review changes
            </Button>
          )}
        </div>
        {stack.capabilities?.canExecute && <HostMemberActions stack={stack} />}
        {observation && (
          <div className="flex flex-wrap items-center gap-2 text-sm">
            <StateBadge kind="hostSource" value={observation.sourceState} />
            {observation.lastSuccessfulCheck && (
              <span className="text-muted-foreground">
                Last successful check <ProfileTimestamp value={observation.lastSuccessfulCheck} />
              </span>
            )}
          </div>
        )}
        <div className="grid gap-3 border-t pt-3 text-sm sm:grid-cols-2">
          <div>
            Container ownership{' '}
            <strong>
              {(observation?.automaticMembership ?? comparison?.automaticMembership) ? 'Automatic' : 'Strict'}
            </strong>
          </div>
          <div>
            Project deployments{' '}
            <strong>
              {(observation?.deploymentAuthorized ?? comparison?.deploymentAuthorized) ? 'Approved' : 'Off'}
            </strong>
          </div>
        </div>
        {!!observation?.pendingCount && <p className="text-sm">{observation.pendingCount} pending container reviews</p>}
        {stack.capabilities?.canApply && <HostDeployment stackId={stack.id} />}
        {stack.capabilities?.canViewReleases && stack.capabilities.canReviewHostSource && (
          <HostAttempts stack={stack} />
        )}
        {stack.capabilities?.canReadHostFiles && (
          <>
            {(pendingSave || (documents && !comparison?.requiresReview)) && (
              <HostEditor
                key={JSON.stringify(comparison?.requiresReview ? [] : documents?.map((file) => file.fileId))}
                stackId={stack.id}
                documents={comparison?.requiresReview ? [] : (documents ?? [])}
                pendingSave={pendingSave}
                onPendingChange={setPendingSave}
                onMissingSave={() => void repair()}
              />
            )}
            {!pendingSave && (!comparison?.requiresReview || stack.capabilities.canRevokeHostDecisions) && (
              <Button type="button" variant="outline" disabled={busy} onClick={() => void repair()}>
                {documents || comparison?.requiresReview
                  ? 'Check for interrupted saves'
                  : 'Open selected Compose documents'}
              </Button>
            )}
          </>
        )}
        {stack.capabilities?.canRevokeHostDecisions && <HostApprovals stackId={stack.id} />}
        {reviewFailed && stack.capabilities?.canRevokeHostDecisions && stack.capabilities.canReviewHostMembers && (
          <section aria-label="Revalidate host mapping" className="space-y-2 text-sm">
            <AlertMessage type="warning" title="Could not verify the linked inputs">
              If the installed mapping changed, revoke both approvals and review the existing project on the same
              daemon. Confirming a changed mapping suspends container access until a fresh review.
            </AlertMessage>
            {mapping && (
              <>
                <p>Changed inputs · {mapping.changedFiles.join(', ') || 'None'}</p>
                <BindReview binds={mapping.binds} />
              </>
            )}
            <Button type="button" disabled={busy} variant="outline" onClick={() => void checkMapping()}>
              {mapping?.reviewId ? 'Confirm installed mapping' : 'Review installed mapping'}
            </Button>
          </section>
        )}
        {stack.capabilities?.canReviewHostSource && comparison && (
          <div className="space-y-2 border-t pt-3 text-sm">
            <h4 className="font-medium">Last manual review</h4>
            <p className="break-all text-muted-foreground">
              {comparison.selection.rootId} / {comparison.selection.projectDirectory} ·{' '}
              {comparison.selection.projectName}
            </p>
            {comparison.requiresReview && (
              <AlertMessage type="warning" title="Monitoring paused after restore">
                Review and confirm the existing selection to resume monitoring. Previous approvals remain revoked.
              </AlertMessage>
            )}
            {comparison.selectionChanged && <p>The monitored selection differs from the comparison baseline.</p>}
            {!!comparison.summary?.length && (
              <ul aria-label="Configuration changes" className="list-disc space-y-1 pl-5">
                {comparison.summary.map((change) => (
                  <li key={change} className="break-words">
                    {change}
                  </li>
                ))}
              </ul>
            )}
            {comparison.cli && (
              <details>
                <summary>Verify with Compose {comparison.composeVersion}</summary>
                <pre className="whitespace-pre-wrap break-all p-2 text-xs">{comparison.cli}</pre>
              </details>
            )}
            <p>Compose files · {comparison.selection.composePaths.join(' → ')}</p>
            <p>
              Project environment · {comparison.selection.envMode} {comparison.selection.envFilePaths.join(' → ')}
            </p>
            <p>
              Working directory ·{' '}
              {comparison.selection.workingDirectory === '.'
                ? 'Project root (.)'
                : comparison.selection.workingDirectory || "First Compose file's directory"}
            </p>
            <BindReview binds={comparison.binds} />
            {stack.capabilities?.canReviewHostMembers && !comparison.requiresReview && (
              <MembershipReview
                stack={stack}
                comparison={{
                  ...comparison,
                  automaticMembership: observation?.automaticMembership ?? comparison.automaticMembership,
                  deploymentAuthorized: observation?.deploymentAuthorized ?? comparison.deploymentAuthorized,
                }}
              />
            )}
            {comparison.bindChanges.length > 0 && (
              <section className="space-y-1" aria-label="Mount changes since linking">
                <h4 className="font-medium">Mount changes since linking</h4>
                <ul>
                  {comparison.bindChanges.map(({ service, target, kind }) => (
                    <li className="break-all" key={JSON.stringify([service, target, kind])}>
                      {service} · {target} · {bindChangeLabels[kind]}
                    </li>
                  ))}
                </ul>
              </section>
            )}
            {comparison.bindSourcesChanged && (
              <AlertMessage type="warning" title="A bind source or parent was replaced">
                Verify storage on the host. A restored file or a replacement container cannot clear an existing hold.
                Retire affected containers outside Citadel, revoke both approvals and confirm the selection again as an
                administrator. Review the new container IDs separately.
              </AlertMessage>
            )}
            <p>Profiles · {comparison.selection.profiles.join(', ') || 'None'}</p>
            {comparison.changedFiles.length ? (
              <>
                <p className="font-medium">Files that differed from the comparison baseline</p>
                <ul>
                  {comparison.changedFiles.map((file) => (
                    <li className="break-all" key={file}>
                      {file}
                    </li>
                  ))}
                </ul>
              </>
            ) : (
              <p>The selected files matched the comparison baseline.</p>
            )}
            {stack.capabilities?.canChangeHostSelection &&
              (editing ? (
                <LinkedSelection
                  stack={stack}
                  comparison={comparison}
                  onClose={(committed) => {
                    setEditing(false);
                    if (committed) {
                      // Ignore document or comparison replies from the previous selection.
                      controller.current?.abort();
                      setBusy(false);
                      setComparison(undefined);
                      setDocuments(undefined);
                    }
                  }}
                />
              ) : (
                <Button type="button" variant="outline" onClick={() => setEditing(true)}>
                  {comparison.requiresReview ? 'Revalidate selection' : 'Change selection'}
                </Button>
              ))}
          </div>
        )}
      </section>
      {stack.capabilities?.canUnmanage && (
        <section className="space-y-3 rounded-lg border bg-card p-4 text-sm">
          <h3 className="font-medium">Stop managing</h3>
          <p className="text-muted-foreground">
            Remove the link for {stack.name} on {stack.platformName}, including local bindings, settings and release
            history. Docker and host files stay unchanged. Keep your CLI settings for future deployments.
          </p>
          {confirm ? (
            <div className="flex flex-wrap items-end gap-2">
              <label htmlFor={fieldId + '-6'} className="space-y-1">
                Type the exact Compose project name
                <Input id={fieldId + '-6'} value={project} onChange={(e) => setProject(e.target.value)} />
              </label>
              <Button type="button" disabled={!project || busy} variant="destructive" onClick={() => void detach()}>
                Remove link
              </Button>
              <Button
                type="button"
                variant="outline"
                onClick={() => {
                  setConfirm(false);
                  setProject('');
                }}>
                Cancel
              </Button>
            </div>
          ) : (
            <Button type="button" variant="outline" onClick={() => setConfirm(true)}>
              Stop managing
            </Button>
          )}
        </section>
      )}
    </div>
  );
}

type DeploymentProps = { stackId: string; releaseId?: string };

export function HostDeployment(props: DeploymentProps) {
  const session = usePrivateSession();
  return <PrivateDeployment key={JSON.stringify([props.stackId, props.releaseId, session])} {...props} />;
}

function PrivateDeployment({ stackId, releaseId }: DeploymentProps) {
  const review = useMutate('reviewHostStackSource');
  const apply = useMutate('applyStack');
  const rollback = useMutate('rollbackStack');
  const [preview, setPreview] = useState<HostDeploymentPreview>();
  const [outcome, setOutcome] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [uncertain, setUncertain] = useState(false);
  const client = useQueryClient();
  const controller = useRef<AbortController | null>(null);
  useEffect(() => () => controller.current?.abort(), []);
  const [acknowledged, setAcknowledged] = useState(false);
  async function submit(confirm = false) {
    const request = new AbortController();
    controller.current?.abort();
    controller.current = request;
    const params = { signal: request.signal };
    setBusy(true);
    setOutcome(undefined);
    try {
      if (confirm && preview?.reviewId) {
        let decision: string | null | undefined;
        if (uncertain) {
          // If the original request never reached Core, replaying it here
          // could perform a deployment from a status button.
          const { data } = await review.savePrivate({
            stackId,
            data: { operationId: preview.operationId, statusReviewId: preview.reviewId, rollbackReleaseId: releaseId },
            params,
          });
          if (data && 'operationId' in data && data.operationId === preview.operationId) decision = data.outcome;
        } else {
          const host = { operationId: preview.operationId, reviewId: preview.reviewId, acknowledge: acknowledged };
          const response = releaseId
            ? await rollback.savePrivate({ data: { stackId, releaseId, host }, params })
            : await apply.savePrivate({ data: { id: stackId, host }, params });
          decision = response.data.at(-1)?.hostDecision;
        }
        if (request.signal.aborted) return;
        if (!decision) throw new Error('Missing deployment decision');
        setOutcome(decision);
        setUncertain(decision === 'In progress');
        if (decision !== 'In progress') setPreview(undefined);
        void client.invalidateQueries({ queryKey: ['getStack', { stackId }] });
        void client.invalidateQueries({ queryKey: ['listStackReleases', { stackId }] });
      } else {
        const { data } = await review.savePrivate({
          stackId,
          data: { operationId: crypto.randomUUID(), rollbackReleaseId: releaseId },
          params,
        });
        if (request.signal.aborted) return;
        if (data && 'operationId' in data) {
          setPreview(data);
          setAcknowledged(false);
        }
      }
    } catch (error) {
      if (request.signal.aborted) return;
      const code = requestErrorStatus(error);
      if (confirm && (!code || code === 408 || code >= 500 || (uncertain && code === 404))) {
        setUncertain(true);
        setOutcome('No receipt. Check this operation before deploying again.');
      } else {
        setUncertain(false);
        setPreview(undefined);
        setOutcome('Review permissions, approval and the latest project state before continuing.');
      }
    } finally {
      if (!request.signal.aborted) setBusy(false);
    }
  }
  const effects = preview?.reviewId && (
    <div className="min-w-0 space-y-2 rounded-md border p-3 whitespace-normal [overflow-wrap:anywhere]">
      {!releaseId && <strong>Deploy all active services</strong>}
      {preview.expiresAt && (
        <p className="text-muted-foreground">
          Review expires <ProfileTimestamp value={preview.expiresAt} />
        </p>
      )}
      <ul className="min-w-0 [overflow-wrap:anywhere]">
        {preview.changes.map((change) => (
          <li key={change}>{change}</li>
        ))}
      </ul>
      <AlertMessage type="warning" title="Coordinate changes">
        {deploymentWarning}
      </AlertMessage>
      {preview.changes.some((change) => change.includes('directory creation')) && <MountWarning />}
      <p>
        New IDs have separate access checks. A successful deployment retains literal YAML and environment files
        encrypted.
      </p>
      {releaseId && (
        <p>
          Rollback leaves newer host files and application data in place. Old literal passwords may return. Live
          bindings and external resources can change.
        </p>
      )}
      <label className="flex items-start gap-2">
        <input
          type="checkbox"
          checked={acknowledged}
          disabled={busy || uncertain}
          onChange={(event) => setAcknowledged(event.target.checked)}
        />
        I reviewed these effects and coordinated other changes.
      </label>
      <div className="flex flex-wrap gap-2">
        <Button type="button" disabled={busy || !acknowledged} onClick={() => void submit(true)}>
          {uncertain ? 'Check operation' : releaseId ? 'Confirm rollback' : 'Confirm deployment'}
        </Button>
        <Button
          type="button"
          variant="outline"
          disabled={busy}
          onClick={() => {
            setPreview(undefined);
            setUncertain(false);
          }}>
          {uncertain ? 'Close without retrying' : 'Cancel'}
        </Button>
      </div>
    </div>
  );
  return (
    <section className="min-w-0 space-y-2 text-sm" aria-label={releaseId ? 'Host rollback' : 'Host deployment'}>
      {releaseId && effects ? (
        <Dialog
          open
          onOpenChange={(open) => {
            if (!open && !busy && !uncertain) setPreview(undefined);
          }}>
          <DialogContent showCloseButton={!busy && !uncertain}>
            <DialogHeader>
              <DialogTitle>Restore the selected release</DialogTitle>
              <DialogDescription>
                Review the effects of deploying this saved version on the current host.
              </DialogDescription>
            </DialogHeader>
            {effects}
            {outcome && <p role="status">{outcome}</p>}
          </DialogContent>
        </Dialog>
      ) : (
        effects || (
          <Button type="button" variant="outline" disabled={busy} onClick={() => void submit()}>
            {releaseId ? 'Review rollback' : 'Review deployment'}
          </Button>
        )
      )}
      {outcome && !(releaseId && effects) && <p role="status">{outcome}</p>}
    </section>
  );
}
