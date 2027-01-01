import { Elapsed } from '@/components/custom/timestamp';
import { lazy, Suspense, useState } from 'react';
import { Link } from 'react-router';
import {
  ArrowUpRight,
  Info,
  Download,
  Ellipsis,
  FileCode,
  Maximize2,
  Minimize2,
  SquareTerminal,
  RotateCw,
  Workflow,
} from 'lucide-react';
import type { WorkflowRunView } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { Sheet, SheetContent } from '@/components/ui/sheet';
import { ProfileTimestamp } from '@/components/custom/timestamp';
import { nodeTitle } from './nodes';
import { WorkflowRunSubscription } from './hooks/useWorkflowRunsGroup';
import { SheetLinkActions } from '@/components/custom/sheet-link-actions';
import { OperationHeader } from '@/components/custom/operation-header';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import Loader from '@/components/ui/loader';
import { cn } from '@/lib/utils';

import { useDefinition } from './definitions';
import { WorkflowAlertResult } from './alerts';
import { CancelRun, useRunLabels } from './runs';
import { WorkflowExecution, useStepSelection } from './steps';
import { RunAgain } from './run-again';
import { useRunDownload } from './run-download';

const RunCanvas = lazy(() => import('./canvas').then((m) => ({ default: m.RunCanvas })));

const RunYaml = lazy(() => import('./run-yaml'));

export default function RunSheet({
  run,
  close,
  minimize,
  linkedStep = -1,
  line,
}: {
  run: WorkflowRunView;
  close: () => void;
  linkedStep?: number;
  line?: number;
  minimize?: () => void;
}) {
  const [tab, setTab] = useState('execution');
  const [expanded, setExpanded] = useState(false);
  const [technical, setTechnical] = useState(false);
  const [review, setReview] = useState(false);
  const selection = useStepSelection(run, linkedStep);
  const labels = useRunLabels(run);
  const { failed, nodes, states } = selection;
  const deployed = nodes.some((node, i) => node.kind === 'Deploy' && states[i] === 'Succeeded');
  const running = run.status === 'Running';
  const status = run.cancelRequested && running ? 'Cancelling' : run.status;
  const definition = useDefinition(!running ? run.definition?.id : undefined);
  const saved =
    definition.isSuccess && definition.data.data.id === run.definition?.id ? definition.data.data : undefined;
  const { download, pending } = useRunDownload(run);
  const path = '/workflows?run=' + encodeURIComponent(run.id);
  const name = run.definition?.name ?? 'Back up and deploy';
  const completed = selection.states.filter((s) => s === 'Succeeded').length;
  function reveal(index: number) {
    selection.pick(index);
    setTab('execution');
  }
  return (
    <WorkflowRunSubscription.Provider value>
      <Sheet
        open
        onOpenChange={(open) => {
          if (!open) close();
        }}>
        <SheetContent
          side="top"
          onMinimize={minimize}
          onOpenAutoFocus={(e) => {
            e.preventDefault();
            if (e.currentTarget instanceof HTMLElement) e.currentTarget.focus({ preventScroll: true });
          }}
          onEscapeKeyDown={(event) => {
            if (event.target instanceof Element && event.target.closest('[data-slot="log-search"]'))
              event.preventDefault();
          }}
          className={cn(
            'mx-auto max-w-full gap-0 outline-none',
            expanded ? 'h-dvh w-full' : 'max-h-[90dvh] w-300 rounded-b-md',
          )}>
          <OperationHeader
            kind="workflow"
            name={name}
            status={status}
            linkActions={<SheetLinkActions label="run" path={path} />}
            action={
              <>
                {run.trigger === 'Event' ? 'Script event' : run.trigger || 'Manual'} ·{' '}
                <ProfileTimestamp value={run.startedAt} className="text-xs text-muted-foreground" />
                {' · '}
                {running || run.finishedAt ? <Elapsed start={run.startedAt} end={run.finishedAt} /> : '—'}
                {' · '}
                <span className="whitespace-nowrap">
                  {completed}/{nodes.length} {nodes.length === 1 ? 'step' : 'steps'}
                  {completed < nodes.length && ' succeeded'}
                </span>
                {failed >= 0 && (
                  <>
                    {' · '}
                    {states[failed] === 'Failed' ? 'Failed step' : 'Unconfirmed step'}{' '}
                    <button type="button" className="text-primary hover:underline" onClick={() => reveal(failed)}>
                      {failed + 1}. {nodeTitle(nodes[failed])}
                    </button>
                    {nodes[failed].kind === 'Health' && deployed && ' · Stack deployed'}
                  </>
                )}
              </>
            }
            actions={
              <div className="flex flex-wrap items-center gap-1 max-md:w-full">
                {running ? (
                  <CancelRun run={run} />
                ) : (
                  saved && (
                    <Button size="sm" variant="outline" onClick={() => setReview(true)}>
                      <RotateCw />
                      Run again
                    </Button>
                  )
                )}
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <Button variant="ghost" size="icon-sm" aria-label="Run actions">
                      <Ellipsis />
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end">
                    {run.definition && !definition.isError && (
                      <DropdownMenuItem asChild>
                        <Link
                          to={'/workflows/edit/' + run.definition.id + '/#runs'}
                          target="_blank"
                          rel="noopener noreferrer">
                          <ArrowUpRight />
                          Open workflow in new tab
                        </Link>
                      </DropdownMenuItem>
                    )}
                    {!running && (
                      <DropdownMenuItem disabled={pending} onSelect={download}>
                        <Download />
                        {pending ? 'Downloading…' : 'Download all logs'}
                      </DropdownMenuItem>
                    )}
                    <DropdownMenuItem onSelect={() => setTechnical(!technical)}>
                      <Info />
                      {technical ? 'Hide technical details' : 'Technical details'}
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
                <Button
                  size="icon-sm"
                  variant="ghost"
                  aria-label={expanded ? 'Restore sheet size' : 'Maximize run'}
                  onClick={() => setExpanded(!expanded)}>
                  {expanded ? <Minimize2 /> : <Maximize2 />}
                </Button>
              </div>
            }
          />
          {review && saved && !running && (
            <RunAgain workflow={saved} run={run} close={() => setReview(false)} onStarted={close} />
          )}
          {failed < 0 && (status === 'Failed' || status === 'Unconfirmed') && run.reason && (
            <p role="alert" className="mx-4 mt-3 text-sm wrap-anywhere">
              {run.reason}
            </p>
          )}
          {technical && <TechnicalDetails run={run} />}

          <Tabs value={tab} onValueChange={setTab} className="grow gap-0">
            <TabsList aria-label="Run views" className="shrink-0 px-1">
              <TabsTrigger value="execution">
                <SquareTerminal />
                Execution
              </TabsTrigger>
              <TabsTrigger value="graph">
                <Workflow />
                Graph
              </TabsTrigger>
              <TabsTrigger value="yaml">
                <FileCode />
                YAML
              </TabsTrigger>
            </TabsList>
            <TabsContent value="execution" className="m-0">
              <WorkflowExecution
                run={run}
                labels={labels}
                selection={selection}
                path={path}
                line={selection.selected === linkedStep ? line : undefined}
              />
            </TabsContent>
            <TabsContent value="graph" className="m-0">
              <Suspense fallback={<Loader />}>
                <RunCanvas
                  run={run}
                  labels={labels}
                  selected={selection.selected}
                  onSelect={reveal}
                  expanded={expanded}
                />
              </Suspense>
            </TabsContent>
            <TabsContent value="yaml" className="m-0">
              {run.definition && !definition.isError ? (
                <Suspense fallback={<Loader />}>
                  <RunYaml definition={run.definition} expanded={expanded} />
                </Suspense>
              ) : (
                <p className="p-4 text-sm text-muted-foreground">No workflow definition was saved for this run.</p>
              )}
            </TabsContent>
          </Tabs>
        </SheetContent>
      </Sheet>
    </WorkflowRunSubscription.Provider>
  );
}

function TechnicalDetails({ run }: { run: WorkflowRunView }) {
  const format = useProfileDateTimeFormatter();
  return (
    <div className="mx-4 mt-3 rounded-md border p-3 text-xs">
      <dl className="grid gap-3 wrap-anywhere sm:grid-cols-2 lg:grid-cols-3 [&_dt]:mb-1 [&_dt]:text-muted-foreground">
        <div>
          <dt>Run ID</dt>
          <dd>{run.id}</dd>
        </div>
        <div>
          <dt>Started</dt>
          <dd>{format(run.startedAt, 'exact')}</dd>
        </div>
        {run.finishedAt && (
          <div>
            <dt>Finished</dt>
            <dd>{format(run.finishedAt, 'exact')}</dd>
          </div>
        )}
        {run.alertStatus && (
          <div>
            <dt>Alert</dt>
            <dd>
              <WorkflowAlertResult run={run} />
            </dd>
          </div>
        )}
        {((run.snapshotCount ?? run.snapshotIds.length) > 0 || (run.backupRunId && run.backupPolicyId)) && (
          <div>
            <dt>Backup snapshots</dt>
            {run.backupRunId && run.backupPolicyId && (
              <dd>
                <Link
                  to={'/backup-policies/edit/' + run.backupPolicyId + '/?runId=' + run.backupRunId + '#runs'}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="inline-flex items-center gap-1 text-primary hover:underline">
                  View backup <ArrowUpRight aria-hidden className="size-3" />
                </Link>
              </dd>
            )}
            {run.snapshotCount != null && run.snapshotCount > run.snapshotIds.length && (
              <dd className="text-muted-foreground">
                Showing {run.snapshotIds.length} of {run.snapshotCount} snapshot IDs
              </dd>
            )}
            {run.snapshotIds.map((id) => (
              <dd key={id}>{id}</dd>
            ))}
          </div>
        )}
        {run.releaseId && (
          <div>
            <dt>Release</dt>
            {run.stackId && (
              <dd>
                <Link
                  to={'/stacks/edit/' + run.stackId + '/#releases'}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="inline-flex items-center gap-1 text-primary hover:underline">
                  View releases <ArrowUpRight aria-hidden className="size-3" />
                </Link>
              </dd>
            )}
            <dd>{run.releaseId}</dd>
          </div>
        )}
      </dl>
    </div>
  );
}
