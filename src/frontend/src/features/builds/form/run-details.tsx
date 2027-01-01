import { useContext, type ReactNode } from 'react';
import {
  CalendarClock,
  Clock,
  FileCode2,
  Fingerprint,
  Folder,
  GitBranch,
  GitCommitHorizontal,
  Package,
  Server,
  Settings,
  SquareTerminal,
  Target,
  User,
  Zap,
} from 'lucide-react';
import { ActorType, type BuildRunView } from '@/api/generated/api.types';
import { AlertMessage } from '@/components/custom/alert-message';
import { OperationField, OperationHeader, OperationMetadata } from '@/components/custom/operation-header';
import { SheetLinkActions } from '@/components/custom/sheet-link-actions';
import { isFailedRunStatus } from '@/components/custom/state-badge';
import { imageMetric } from '@/components/custom/workload-summary';
import { Elapsed } from '@/components/custom/timestamp';
import { useRead } from '@/lib/hooks';
import { OperationScope } from '@/lib/operations';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { BuildOutput } from '../build-output';
import { isActiveBuildRun, isTerminalBuildRunStatus } from '../build-run-state';
import { BuildRunRecovery } from './run-recovery';

export function BuildSource({ run }: { run: BuildRunView }) {
  return (
    <>
      {run.branch && (
        <span className="inline-flex min-w-0 items-center gap-1">
          <GitBranch aria-hidden className="size-3.5 shrink-0 text-muted-foreground" />
          <span className="max-w-48 truncate" title={run.branch}>
            {run.branch}
          </span>
        </span>
      )}
      {run.resolvedCommitSha && (
        <span
          className="inline-flex items-center gap-1 font-mono text-xs text-muted-foreground"
          title={run.resolvedCommitSha}>
          <GitCommitHorizontal aria-hidden className="size-3.5" />
          {run.resolvedCommitSha.slice(0, 12)}
        </span>
      )}
    </>
  );
}

export function BuildImages({ images }: { images: string[] }) {
  return (
    <span className="flex min-w-0 items-center gap-1.5">
      <span className="min-w-0">{imageMetric(images[0]).value}</span>
      {images.length > 1 && (
        <span className="shrink-0 text-xs text-muted-foreground" title={images.slice(1).join(', ')}>
          +{images.length - 1}
        </span>
      )}
    </span>
  );
}

export function BuildDuration({ run }: { run: BuildRunView }) {
  if (!run.startedAt || (!run.completedAt && !isActiveBuildRun(run))) return <>—</>;
  return <Elapsed start={run.startedAt} end={run.completedAt} />;
}

function BuildActor({ id }: { id: string }) {
  const profile = useRead('getCurrentProfile', undefined, { enabled: !!id });
  const canRead = !!id && profile.data?.data.authorization.isAdministrator === true;
  const query = useRead('getActor', { id: id ?? '' }, { enabled: canRead });
  const actor = canRead && !query.error ? query.data?.data : undefined;
  return (
    <OperationField icon={actor?.type === ActorType.System ? Settings : User} label="User">
      {actor ? actor.name + ' (' + actor.type + ')' : query.isLoading ? 'Loading…' : id ? id.slice(0, 8) + '...' : '—'}
    </OperationField>
  );
}

export function BuildRunDetails({
  run,
  actorName,
  actions,
}: {
  run: BuildRunView;
  actorName?: string | null;
  actions?: ReactNode;
}) {
  const scope = useContext(OperationScope);
  const format = useProfileDateTimeFormatter();
  const running = isActiveBuildRun(run);
  const failed = isFailedRunStatus(run.status);
  const message =
    run.errorMessage || run.errorCode || (run.exitCode ? 'Build exited with code ' + run.exitCode + '.' : null);
  const images = run.imageReferences?.length ? run.imageReferences : [run.imageRepository].filter(Boolean);
  return (
    <>
      <OperationHeader
        kind="build"
        name={run.projectNameSnapshot}
        status={run.status}
        linkActions={
          scope ? undefined : (
            <SheetLinkActions label="run" path={'/builds/edit/' + run.buildProjectId + '?runId=' + run.id + '#runs'} />
          )
        }
        action={
          <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
            {run.gitRepositoryNameSnapshot && <span>{run.gitRepositoryNameSnapshot}</span>}
            <BuildSource run={run} />
          </span>
        }
      />
      <div className="min-w-0 space-y-4 px-4 pb-4">
        <OperationMetadata actions={actions}>
          {actorName ? (
            <OperationField icon={User} label="User">
              {actorName}
            </OperationField>
          ) : (
            <BuildActor id={run.triggeredByActorId} />
          )}
          <OperationField icon={Server} label="Platform">
            {run.platformSnapshot?.name ?? 'Not available'}
          </OperationField>
          <OperationField icon={Zap} label="Trigger">
            {run.trigger}
          </OperationField>
          <OperationField icon={CalendarClock} label={run.startedAt ? 'Started' : 'Queued'}>
            {format(run.startedAt ?? run.queuedAt, 'exact')}
          </OperationField>
          {run.startedAt && (
            <OperationField icon={Clock} label="Duration">
              <BuildDuration run={run} />
            </OperationField>
          )}
        </OperationMetadata>
        {!running && message && (
          <AlertMessage
            className="wrap-anywhere"
            type={run.status === 'Cancelled' ? 'warning' : 'error'}
            defaultExpanded>
            {message}
          </AlertMessage>
        )}
        {isTerminalBuildRunStatus(run.status) && <BuildRunRecovery run={run} />}
        <details className="rounded-md border text-sm">
          <summary className="cursor-pointer rounded-md px-3 py-2 hover:bg-muted/50">
            <span className="inline-flex max-w-[90%] items-center gap-3 align-middle">
              <span className="shrink-0 font-medium">Build details</span>
              {images.length > 0 && (
                <span className="min-w-0 font-mono text-xs text-muted-foreground">
                  <BuildImages images={images} />
                </span>
              )}
            </span>
          </summary>
          <div className="space-y-3 border-t p-3">
            <OperationMetadata>
              <OperationField icon={FileCode2} label="Dockerfile">
                {run.dockerfilePath}
              </OperationField>
              <OperationField icon={Folder} label="Context">
                {run.contextPath}
              </OperationField>
              {run.target && (
                <OperationField icon={Target} label="Target">
                  {run.target}
                </OperationField>
              )}
              {run.exitCode != null && (
                <OperationField icon={SquareTerminal} label="Exit code">
                  {run.exitCode}
                </OperationField>
              )}
              {run.resolvedCommitSha && (
                <OperationField icon={GitCommitHorizontal} label="Commit">
                  <code className="text-xs">{run.resolvedCommitSha}</code>
                </OperationField>
              )}
            </OperationMetadata>
            <dl className="space-y-3">
              {images.length > 0 && (
                <OperationField
                  icon={Package}
                  label={run.imageReferences?.length ? 'Image references' : 'Image repository'}>
                  {images.map((image) => (
                    <code className="block text-xs" key={image}>
                      {image}
                    </code>
                  ))}
                </OperationField>
              )}
              {run.imageDigest && (
                <OperationField icon={Fingerprint} label="Image digest">
                  <code className="text-xs">{run.imageDigest}</code>
                </OperationField>
              )}
            </dl>
          </div>
        </details>
        <BuildOutput id={run.id} running={running} failed={failed} progress={scope?.inspecting ? undefined : run} />
      </div>
    </>
  );
}
