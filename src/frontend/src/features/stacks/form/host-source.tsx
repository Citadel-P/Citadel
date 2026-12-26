import { useEffect, useId, useRef, useState } from 'react';
import { useNavigate } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import { FileText, FolderOpen, ShieldCheck } from 'lucide-react';
import {
  HostBindChangeKind,
  HostEnvironment,
  type HostBindView,
  type HostProjectView,
  type HostSelection,
  type HostComparisonView,
  type StackView,
} from '@/api/generated/api.types';
import { FieldSelect, ItemSelector } from '@/components/custom/form-builder';
import { AlertMessage } from '@/components/custom/alert-message';
import { StateBadge } from '@/components/custom/state-badge';
import { ProfileTimestamp } from '@/components/custom/timestamp';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Textarea } from '@/components/ui/textarea';
import { useMutate } from '@/lib/hooks';

export type LinkReview = { platformId: string; spec: HostSelection & { $type: 'Host' }; hostReviewId: string };
const lines = (value: string) => value.split(/\r?\n/).filter(Boolean);
const options = (values: string[]) => values.map((value) => ({ value, label: value }));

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
                ? 'Compose default'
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
  roots,
  onReview,
}: {
  platformId: string;
  roots: string[];
  onReview: (value: LinkReview | null) => void;
}) {
  const request = useMutate('reviewHostStackProjects');
  const [rootId, setRoot] = useState(roots[0] ?? '');
  const [projects, setProjects] = useState<HostProjectView[]>([]);
  const [incomplete, setIncomplete] = useState(false);
  const [projectDirectory, setDirectory] = useState('');
  const [projectName, setName] = useState('');
  const [paths, setPaths] = useState('');
  const [base, setBase] = useState('');
  const [profiles, setProfiles] = useState('');
  const [mode, setMode] = useState(HostEnvironment.Default);
  const [env, setEnv] = useState('');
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
    onReview(null);
  }
  function choose(candidate?: HostProjectView) {
    invalidate();
    setDirectory(candidate?.directory ?? '');
    setName(candidate && /^[a-z0-9][a-z0-9_-]*$/.test(candidate.directory) ? candidate.directory : '');
    setPaths(candidate?.files.length === 1 ? candidate.files[0] : '');
    setBase('');
    setProfiles('');
    setMode(HostEnvironment.Default);
    setEnv('');
  }
  async function submit(preview: boolean) {
    invalidate();
    const version = revision.current;
    const selection: LinkReview['spec'] = {
      $type: 'Host',
      rootId,
      projectDirectory,
      projectName,
      composePaths: lines(paths),
      workingDirectory: base || undefined,
      envMode: mode,
      envFilePaths: mode === HostEnvironment.Explicit ? lines(env) : [],
      profiles: profiles
        .split(',')
        .map((p) => p.trim())
        .filter(Boolean),
      destroyBeforeDeploy: false,
    };
    setBusy(true);
    try {
      const result = await request.savePrivate({
        platformId,
        data: { rootId, selection: preview ? selection : undefined },
      });
      if (version !== revision.current) return;
      if (preview && result.data.linkReviewId) {
        onReview({ platformId, spec: selection, hostReviewId: result.data.linkReviewId });
        setBinds(result.data.binds ?? []);
        setReady(true);
      } else {
        setProjects(result.data.candidates);
        setIncomplete(result.data.incomplete);
      }
    } catch {
      /* savePrivate reports the request error. */
    } finally {
      if (version === revision.current) setBusy(false);
    }
  }
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-end gap-2">
        <div className="min-w-40 flex-1 space-y-1">
          <span className="text-sm font-medium">Source root</span>
          <FieldSelect
            value={rootId}
            options={options(roots)}
            onChange={(value) => {
              setRoot(value);
              choose();
              setProjects([]);
              setIncomplete(false);
            }}
            placeholder="Select root"
          />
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
      <div className="grid gap-3 md:grid-cols-2" onChange={invalidate}>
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
            onChange={(e) => setName(e.target.value)}
            placeholder="family_photos"
          />
        </label>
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
          <ItemSelector
            collection={{ Default: 'Default .env', Explicit: 'Selected files', None: 'None' }}
            value={mode}
            onChange={(v: HostEnvironment) => {
              invalidate();
              setMode(v);
            }}
          />
        </div>
        {mode === HostEnvironment.Explicit && (
          <label htmlFor={fieldId + '-5'} className="space-y-1 text-sm md:col-span-2">
            Environment files in order, one path per line
            <Textarea id={fieldId + '-5'} rows={2} value={env} onChange={(e) => setEnv(e.target.value)} />
          </label>
        )}
      </div>
      <p className="text-sm text-muted-foreground">
        Link files only. The project must have no Docker resources. Container access stays Strict and project
        deployments are off.
      </p>
      <Button
        className="self-start"
        type="button"
        variant="outline"
        disabled={busy || !rootId || !projectName || !projectDirectory || !paths}
        onClick={() => void submit(true)}>
        <ShieldCheck />
        Review selection
      </Button>
      <BindReview binds={binds} />
      {ready && (
        <AlertMessage type="info" title="Ready to link">
          Save within five minutes to link {projectName}. No containers or files will change.
        </AlertMessage>
      )}
    </div>
  );
}

export function HostSourcePanel({ stack }: { stack: StackView }) {
  const observation = stack.stackUpdateState?.$type === 'Host' ? stack.stackUpdateState : undefined;
  const queryClient = useQueryClient();
  const review = useMutate('reviewHostStackSource');
  const unmanage = useMutate('unmanageHostStack');
  const [comparison, setComparison] = useState<HostComparisonView>();
  const fieldId = useId();
  const [busy, setBusy] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [project, setProject] = useState('');
  const navigate = useNavigate();
  async function check() {
    setBusy(true);
    setComparison(undefined);
    try {
      setComparison((await review.savePrivate({ stackId: stack.id })).data);
      // A successful review advances the check time even when the status
      // stays the same and there is no realtime invalidation.
      void queryClient.invalidateQueries({ queryKey: ['getStack', { stackId: stack.id }] });
    } catch {
      /* Request feedback is provided by the shared client. */
    } finally {
      setBusy(false);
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
            <p className="text-sm text-muted-foreground">Linked · No Citadel deployment yet</p>
          </div>
          {stack.capabilities?.canReviewHostSource && (
            <Button type="button" variant="outline" disabled={busy} onClick={() => void check()}>
              <FileText />
              Review changes
            </Button>
          )}
        </div>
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
            Container ownership <strong>Strict</strong>
          </div>
          <div>
            Project deployments <strong>Off</strong>
          </div>
        </div>
        {stack.capabilities?.canReviewHostSource && comparison && (
          <div className="space-y-2 border-t pt-3 text-sm">
            <h4 className="font-medium">Last manual review</h4>
            <p className="break-all text-muted-foreground">
              {comparison.selection.rootId} / {comparison.selection.projectDirectory} ·{' '}
              {comparison.selection.projectName}
            </p>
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
                Verify the backing files and directories on the host before running Compose. File comparisons only cover
                the selected project inputs.
              </AlertMessage>
            )}
            <p>Profiles · {comparison.selection.profiles.join(', ') || 'None'}</p>
            {comparison.changedFiles.length ? (
              <>
                <p className="font-medium">Files that differed from the linked version</p>
                <ul>
                  {comparison.changedFiles.map((file) => (
                    <li className="break-all" key={file}>
                      {file}
                    </li>
                  ))}
                </ul>
              </>
            ) : (
              <p>The selected files matched the linked version.</p>
            )}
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
