import { useMemo } from 'react';
import { BackupStatusFilter, useBackupStatusFilter } from '@/features/backup-policies/table-coverage';
import {
  type HealthResourceKind,
  WorkloadHealthFilter,
  WorkloadHealthColumns,
  useWorkloadHealthFilter,
} from '@/features/workload-health/table';
import type { Workload } from './workload-form-parts';
import { UpdatesAvailableFilter, useUpdatesAvailableFilter } from './updates-available-filter';

const EMPTY: never[] = [];

export function workloadFilters(kind: HealthResourceKind) {
  const showUpdates = kind !== 'SwarmService';
  return {
    showTagFilter: true,
    showPlatformFilter: true,
    Filters: () => (
      <>
        {showUpdates && <UpdatesAvailableFilter />}
        <BackupStatusFilter />
        <WorkloadHealthFilter kind={kind} />
      </>
    ),
    Extra: () => <WorkloadHealthColumns kind={kind} />,
    activeFilterParams: [...(showUpdates ? ['updates'] : []), 'backupStatus', 'health'],
  };
}

export function useWorkloadFilters<T extends Workload>(
  kind: HealthResourceKind,
  rows: T[] = EMPTY,
  hasUpdate?: (row: T) => boolean,
) {
  const { updatesAvailableOnly } = useUpdatesAvailableFilter();
  const covered = useBackupStatusFilter(rows);
  const { items, pausedFilterParams } = useWorkloadHealthFilter(covered, kind);
  const filtered = useMemo(
    () => (updatesAvailableOnly && hasUpdate ? items.filter(hasUpdate) : items),
    [items, updatesAvailableOnly, hasUpdate],
  );
  return { items: filtered, pausedFilterParams };
}
