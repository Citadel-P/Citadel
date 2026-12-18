import { ScriptRunStatus, BackupRestoreStatus, BackupRunStatus, BuildRunStatus } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { StateBadge } from './state-badge';

export type RunStatus = ScriptRunStatus | BackupRunStatus | BackupRestoreStatus | BuildRunStatus;

const STATUS_LABELS: Record<string, string> = {
  [BackupRunStatus.ApplyingRetention]: 'Applying retention',
  [BackupRunStatus.SucceededWithWarnings]: 'Succeeded with warnings',
  [BackupRunStatus.TimedOut]: 'Timed out',
};

export const runTableColumnClasses = {
  actions: 'max-md:w-21 max-md:px-0',
};

export function RunDetailsButton({ status, onClick }: { status: RunStatus; onClick: () => void }) {
  return (
    <Button
      type="button"
      variant="ghost"
      className="px-0 hover:bg-transparent hover:underline max-md:h-auto max-md:min-h-10 max-md:py-1"
      aria-label={`View run details, ${STATUS_LABELS[status] ?? status}`}
      onClick={onClick}>
      <RunStatusBadge status={status} />
    </Button>
  );
}

export function RunStatusBadge({ status }: { status: RunStatus }) {
  return <StateBadge value={status} kind="run" label={STATUS_LABELS[status] ?? status} />;
}
