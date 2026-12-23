import { BackupCoverageStatus as Status, ResourceBackupSummaryView } from '@/api/generated/api.types';
import { StatusPopover, type StatusAppearance } from '@/components/custom/status-popover';
import { Database, DatabaseBackup, DatabaseCheck, DatabaseX } from 'lucide-react';
import { backupSummaryStatus, backupConfigurationIssue } from './coverage';
import { ResourceBackupSummary, ResourceBackupSource } from './resource-backup-summary';

function coverageAppearance(coverage?: ResourceBackupSummaryView | null): StatusAppearance {
  const neutral = { Icon: Database, className: 'text-muted-foreground' };
  const aggregate = backupSummaryStatus(coverage);
  if (!coverage || aggregate === 'Unavailable') return { ...neutral, label: 'Coverage unavailable' };
  const hasBindMounts = coverage.volumes.some((volume) => volume.hostPath);
  const statuses = coverage.volumes.map((volume) => volume.status);
  if (aggregate === Status.NotApplicable) {
    return { ...neutral, label: hasBindMounts ? 'No eligible storage targets' : 'No eligible volumes' };
  }
  if (aggregate === Status.Failed) {
    return { Icon: DatabaseX, className: 'text-status-danger', label: 'Backup failed' };
  }
  if (
    aggregate === Status.Warning &&
    (!statuses.includes(Status.Unprotected) ||
      statuses.includes(Status.Warning) ||
      coverage.warnings.length > 0 ||
      (coverage.reasons?.length ?? 0) > 0)
  ) {
    return {
      Icon: DatabaseBackup,
      className: 'text-status-warning',
      label: coverage.reasons?.some((reason) => reason === 'SchedulingUnavailable' || reason === 'ServiceAccountPaused')
        ? 'Automatic backups paused'
        : (backupConfigurationIssue(coverage.policies) ?? 'Needs attention'),
    };
  }
  if (statuses.includes(Status.Unprotected)) {
    // Lists keep an unprotected trigger neutral; the open card still flags the missing backup.
    const partial = statuses.includes(Status.Protected);
    return {
      Icon: DatabaseX,
      className: partial ? 'text-status-warning' : 'text-muted-foreground',
      cardClassName: 'text-status-warning',
      label: partial ? 'Partially protected' : hasBindMounts ? 'Storage unprotected' : 'Volumes unprotected',
    };
  }
  if (aggregate === Status.Protected) {
    return {
      Icon: DatabaseCheck,
      className: 'text-status-success',
      label: hasBindMounts ? 'All storage targets protected' : 'All volumes protected',
    };
  }
  return {
    ...neutral,
    label: statuses.includes(null) || statuses.includes(undefined) ? 'Coverage unavailable' : 'Some storage excluded',
  };
}

export function ResourceBackupIndicator({
  source,
  coverage,
  compact = false,
  returnTo,
}: {
  source: ResourceBackupSource;
  coverage?: ResourceBackupSummaryView | null;
  compact?: boolean;
  returnTo?: string;
}) {
  const target =
    source.$type === 'DockerVolume' ? source.volumeName : source.$type === 'BindMount' ? source.hostPath : undefined;
  const appearance = coverageAppearance(coverage);

  return (
    <StatusPopover
      title="Backups"
      ariaLabel={target ? `Backups for ${target}: ${appearance.label}` : `Backups: ${appearance.label}`}
      appearance={appearance}
      compact={compact}
      showLabel={!!coverage?.volumes.length && !coverage.unavailable}>
      <ResourceBackupSummary source={source} coverage={coverage} returnTo={returnTo} />
    </StatusPopover>
  );
}
