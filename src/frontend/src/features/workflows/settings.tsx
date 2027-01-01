import type { StartWorkflowInput } from '@/api/generated/api.types';
import { ResourceSelectorField } from '@/components/custom/common';
import { targetStatus } from './target-field';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import Loader from '@/components/ui/loader';
import { CitadelIcons } from '@/lib/icons';
import { useContext, useState } from 'react';
import { Operations } from '@/lib/operations';
import { useNavigate } from 'react-router';
import { randomUuid } from '@/lib/utils';
import { useMutate, useRead } from '@/lib/hooks';
import type { ReviewedTargets, useWorkflowTargets } from './targets';
import { stackTargets } from './nodes';
import { runStacks, type useWorkflowHistory } from './hooks/useWorkflowRunsGroup';

export const option = ({ id, name }: { id: string; name: string }) => ({ value: id, label: name });

export function useSettings(
  values: Omit<StartWorkflowInput, 'requestId'>,
  targets: ReturnType<typeof useWorkflowTargets>,
  activity: ReturnType<typeof useWorkflowHistory>,
  {
    reviewed,
    needsStack,
    editing = false,
    actionNames,
  }: {
    reviewed?: ReviewedTargets;
    needsStack: boolean;
    editing?: boolean;
    actionNames?: ReadonlyMap<string, string>;
  },
) {
  const { history, runs, accepted } = activity;
  const { stackList, policyList, failed, pending } = targets;
  const navigate = useNavigate();
  const operations = useContext(Operations);
  const [requestId, newRequest] = useState(randomUuid);
  const [refreshing, setRefreshing] = useState(false);
  const start = useMutate('startWorkflow', { retry: false, onSuccess: ({ data }) => accepted(data, true) });
  const input: StartWorkflowInput = {
    ...values,
    requestId,
    stackVersion: needsStack ? reviewed?.stackVersion : undefined,
    backupPolicyVersion: needsStack ? reviewed?.backupPolicyVersion : undefined,
  };
  const stack = stackList.find((s) => s.id === input.stackId);
  const policy = policyList.find((p) => p.id === input.backupPolicyId);
  const changed = !!(
    (input.stackId && (input.stackId !== reviewed?.stackId || stack?.rowVersion !== input.stackVersion)) ||
    (input.backupPolicyId &&
      (input.backupPolicyId !== reviewed?.backupPolicyId || policy?.rowVersion !== input.backupPolicyVersion))
  );
  function resetStart() {
    start.reset();
    newRequest(randomUuid());
  }
  async function refresh() {
    setRefreshing(true);
    try {
      const next = await targets.refreshTargets(input);
      // An unchanged retry after an ambiguous response must keep the original ID.
      if (
        !next ||
        (!changed && next.stackVersion === input.stackVersion && next.backupPolicyVersion === input.backupPolicyVersion)
      )
        return;
      resetStart();
      return next;
    } finally {
      setRefreshing(false);
    }
  }
  const id = input.workflow?.id;
  const coverage = useRead(
    'getStackBackupSourcePreview',
    { stackId: input.stackId ?? '' },
    { enabled: !!input.stackId, cacheRevision: String(input.stackVersion), staleTime: 0 },
  );
  const preview = coverage.data?.data;
  const candidates = stackList.filter(
    (s) =>
      s.capabilities?.canApply &&
      s.stackSource === 'WebEditor' &&
      s.platformType === 'Docker' &&
      s.hasApplied &&
      !s.imported,
  );
  const eligible = policyList.flatMap((p) =>
    p.capabilities?.canExecute && p.enabled && !p.archivedAt && p.source.$type === 'Stack'
      ? [
          {
            ...option(p),
            stackId: p.source.stackId,
            controlState: p.controlState,
            status: p.latestRun?.status,
            statusAt: p.latestRun?.completedAt,
          },
        ]
      : [],
  );
  const matching = eligible.filter((p) => p.stackId === stack?.id);
  const unavailable =
    input.stackId && !candidates.some((s) => s.id === input.stackId)
      ? 'The selected Stack is unavailable. Choose a different Stack.'
      : input.backupPolicyId && !matching.some((p) => p.value === input.backupPolicyId)
        ? 'The selected policy is unavailable. Choose an enabled backup policy for this Stack.'
        : undefined;
  const targetIssue = failed
    ? 'Open Back up to retry loading the Stack and backup policy.'
    : pending
      ? 'Loading Stack and policy options…'
      : changed
        ? 'The Stack or backup policy changed. Refresh settings and review your selection.'
        : undefined;
  function runIssue() {
    if ((!editing || id) && history.isPending) return 'Loading recent runs…';
    if (id && runs.some((r) => r.definition?.id === id && r.status === 'Running'))
      return 'This workflow is already running.';
    const requested = stackTargets(targets.nodes, input.stackId);
    if (requested.size) {
      for (const run of runs) {
        if (run.status !== 'Running') continue;
        for (const target of runStacks(run)) {
          if (!requested.has(target)) continue;
          const name = actionNames?.get(target) ?? stackList.find((s) => s.id === target)?.name;
          return name
            ? `A workflow is already running on Stack “${name}”.`
            : 'A workflow is already running on this Stack.';
        }
      }
    }
    if (!needsStack) return;
    if (failed || pending) return targetIssue;
    if (unavailable || changed) return unavailable ?? targetIssue;
    if (!candidates.length) return 'You need Apply access to a deployed Standalone Web Editor Stack.';
    if (!stack) return editing ? 'Select Back up to choose a Stack and backup policy.' : undefined;
    if (stack.controlState !== 'Idle' || stack.status !== 'Healthy') return 'Choose an idle, running Stack.';
    if (
      stack.probeHealth.status !== 'Healthy' ||
      !stack.probeHealth.coverageComplete ||
      stack.probeHealth.membersTruncated
    )
      return 'Configure health checks for every container and wait for complete, healthy coverage.';
    if (!matching.length) return 'Enable a backup policy for this Stack and check your Execute access.';
    if (!policy) return editing ? 'Select Back up to choose a backup policy.' : undefined;
    if (policy.controlState !== 'Idle') return 'Wait for this backup policy to finish its current run.';
    if (coverage.isFetching) return 'Checking storage…';
    if (!coverage.isSuccess || !preview?.volumes.length || preview.warnings?.length)
      return editing
        ? 'Select Back up and review the storage preview before running.'
        : 'Review the storage preview before running.';
  }
  const issue = runIssue();

  const ready = !issue && !history.isError && (!needsStack || (!!stack && !!policy));
  const busy = refreshing || start.isPending;
  function startRun(onStarted?: () => void) {
    if (!ready || busy) return;
    start.mutate(
      { data: input },
      {
        onSuccess: ({ data }) => {
          // The form stays mounted behind the sheet. Rotate only on confirmed
          // acceptance so a lost response still retries the same request.
          newRequest(randomUuid());
          onStarted?.();
          if (operations) operations.track('workflow', data.id, data.definition?.id);
          else navigate('/workflows?run=' + data.id);
        },
      },
    );
  }
  return {
    input,
    failed,
    pending,
    changed,
    targetIssue,
    resetStart,
    refresh,
    refreshing,
    busy,
    starting: start.isPending,
    startRun,
    review: (stack?: string | null, policy?: string | null) => targets.review(stack ?? '', policy ?? '', reviewed),
    stack,
    policy,
    coverage,
    preview,
    candidates,
    matching,
    eligible,
    issue,
    unavailable,
    ready,
  };
}

export function StackFields({
  settings,
  chooseBackup,
}: {
  settings: ReturnType<typeof useSettings>;
  chooseBackup: (stackId: string, policyId?: string) => void;
}) {
  const { failed, pending, input, coverage, preview, candidates, matching } = settings;
  return failed ? (
    <ResourceReadError error={failed.error} refetch={failed.refetch} isFetching={failed.isFetching} />
  ) : pending ? (
    <Loader />
  ) : (
    <>
      <div className="space-y-1.5">
        Stack
        <ResourceSelectorField
          aria-label="Stack"
          selected={input.stackId ?? ''}
          placeholder="Choose a Stack"
          searchPlaceholder="Search Stack…"
          allowClear={false}
          items={candidates.map((s) => ({
            id: s.id,
            name: [s.name, s.platformName].filter(Boolean).join(' · '),
            status: s.platformStatus && s.platformStatus !== 'Online' ? 'Unknown' : s.status,
            group: 'Standalone · Web Editor',
          }))}
          getIcon={() => CitadelIcons.Stack}
          getStatus={(s) => targetStatus('actionStacks', s)}
          onSelect={(s) => {
            if (s) chooseBackup(s.id);
          }}
        />
      </div>
      <div className="space-y-1.5">
        Backup policy
        <ResourceSelectorField
          aria-label="Backup policy"
          selected={input.backupPolicyId ?? ''}
          placeholder="Choose a policy"
          searchPlaceholder="Search backup policy…"
          disabled={!matching.length}
          allowClear={false}
          items={matching.map((p) => ({ ...p, id: p.value, name: p.label, group: 'Enabled policies for this Stack' }))}
          getIcon={() => CitadelIcons.BackupPolicy}
          getStatus={(p) => targetStatus('policies', p)}
          onSelect={(p) => {
            if (p) chooseBackup(input.stackId ?? '', p.id);
          }}
        />
        {matching.some((p) => p.value === input.backupPolicyId && p.controlState !== 'Idle') && (
          <p role="status">Wait for this policy to finish its current run.</p>
        )}
      </div>
      {input.stackId && (
        <div className="space-y-1 text-xs text-muted-foreground" aria-live="polite">
          {coverage.isFetching ? (
            'Checking storage…'
          ) : coverage.isError ? (
            <ResourceReadError error={coverage.error} refetch={coverage.refetch} />
          ) : (
            preview && (
              <>
                <p className="break-all">
                  {preview.volumes.length
                    ? 'Storage to back up · ' + preview.volumes.map((v) => v.name).join(', ')
                    : 'No supported storage found.'}
                </p>
                {preview.warnings?.map((w) => (
                  <p key={w}>{w}</p>
                ))}
              </>
            )
          )}
        </div>
      )}
    </>
  );
}
