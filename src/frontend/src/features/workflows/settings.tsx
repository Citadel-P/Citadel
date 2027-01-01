import type { StartWorkflowInput } from '@/api/generated/api.types';
import { SelectField } from '@/components/custom/common';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import Loader from '@/components/ui/loader';
import { CitadelIcons } from '@/lib/icons';
import { useRead } from '@/lib/hooks';
import type { useWorkflowTargets } from './targets';
import type { useWorkflowHistory } from './runs';

export const option = ({ id, name }: { id: string; name: string }) => ({ value: id, label: name });

export function useSettings(
  input: StartWorkflowInput,
  targets: ReturnType<typeof useWorkflowTargets>,
  activity: ReturnType<typeof useWorkflowHistory>,
  editing: boolean,
  needsStack: boolean,
  changed: boolean,
  selected?: string | null,
) {
  const { history, runs, run } = activity;
  const { stackList, policyList, failed, pending } = targets;
  const id = input.workflow?.id;
  const coverage = useRead(
    'getStackBackupSourcePreview',
    { stackId: input.stackId ?? '' },
    { enabled: !selected && !!input.stackId, cacheRevision: String(input.stackVersion), staleTime: 0 },
  );
  const preview = coverage.data?.data;
  const target = run ?? input;
  const stack = stackList.find((s) => s.id === target.stackId);
  const policy = policyList.find((p) => p.id === target.backupPolicyId);
  const candidates = stackList.filter(
    (s) =>
      s.capabilities?.canApply &&
      s.stackSource === 'WebEditor' &&
      s.platformType === 'Docker' &&
      s.hasApplied &&
      !s.imported,
  );
  const matching = policyList.filter(
    (p) =>
      p.capabilities?.canExecute &&
      p.enabled &&
      !p.archivedAt &&
      p.source.$type === 'Stack' &&
      p.source.stackId === stack?.id,
  );
  const unavailable =
    input.stackId && !candidates.some((s) => s.id === input.stackId)
      ? 'The selected Stack is unavailable. Choose a different Stack.'
      : input.backupPolicyId && !matching.some((p) => p.id === input.backupPolicyId)
        ? 'The selected policy is unavailable. Choose an enabled backup policy for this Stack.'
        : undefined;
  function runIssue() {
    if ((!editing || id) && history.isPending) return 'Loading recent runs…';
    if (id && runs.some((r) => r.definition?.id === id && r.status === 'Running'))
      return 'This workflow is already running.';
    if (!needsStack) return;
    if (failed) return 'Open Back up to retry loading the Stack and backup policy.';
    if (pending) return 'Loading Stack and policy options…';
    if (unavailable) return unavailable;
    if (changed) return 'The Stack or backup policy changed. Refresh settings and review your selection.';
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
    if (runs.some((r) => r.stackId === stack.id && r.status === 'Running'))
      return 'A workflow is already running on this Stack.';
    if (!editing) return;
    if (!policy) return 'Select Back up to choose a backup policy.';
    if (policy.controlState !== 'Idle') return 'Wait for this backup policy to finish its current run.';
    if (coverage.isFetching) return 'Checking storage…';
    if (!coverage.isSuccess || !preview?.volumes.length || preview.warnings?.length)
      return 'Select Back up and review the storage preview before running.';
  }
  const issue = runIssue();

  const ready =
    !issue &&
    !history.isError &&
    (!needsStack ||
      (!failed &&
        !pending &&
        candidates.some((s) => s.id === input.stackId) &&
        matching.some((p) => p.id === input.backupPolicyId) &&
        policy?.controlState === 'Idle' &&
        coverage.isSuccess &&
        !coverage.isFetching &&
        !!preview?.volumes.length &&
        !preview.warnings?.length));
  return { stack, policy, coverage, preview, candidates, matching, issue, unavailable, ready };
}

export function StackFields({
  targets,
  settings,
  input,
  chooseBackup,
}: {
  targets: ReturnType<typeof useWorkflowTargets>;
  settings: ReturnType<typeof useSettings>;
  input: StartWorkflowInput;
  chooseBackup: (stackId: string, policyId?: string) => void;
}) {
  const { failed, pending } = targets;
  const { coverage, preview, candidates, matching } = settings;
  return failed ? (
    <ResourceReadError error={failed.error} refetch={failed.refetch} isFetching={failed.isFetching} />
  ) : pending ? (
    <Loader />
  ) : (
    <>
      <div className="space-y-1.5">
        Stack
        <SelectField
          aria-label="Stack"
          value={input.stackId ?? ''}
          placeholder="Choose a Stack"
          selectableLabel={false}
          allLabel="Standalone · Web Editor"
          options={candidates.map((s) => ({
            ...option(s),
            label: [s.name, s.platformName].filter(Boolean).join(' · '),
            icon: CitadelIcons.Stack,
          }))}
          onChange={(stackId) => chooseBackup(stackId)}
        />
      </div>
      <div className="space-y-1.5">
        Backup policy
        <SelectField
          aria-label="Backup policy"
          value={input.backupPolicyId ?? ''}
          placeholder="Choose a policy"
          disabled={!matching.length}
          selectableLabel={false}
          allLabel="Enabled policies for this Stack"
          options={matching.map((p) => ({ ...option(p), icon: CitadelIcons.BackupPolicy }))}
          onChange={(backupPolicyId) => chooseBackup(input.stackId ?? '', backupPolicyId)}
        />
        {matching.some((p) => p.id === input.backupPolicyId && p.controlState !== 'Idle') && (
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
