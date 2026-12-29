import { actionsColumn, platformColumn, selectionColumn, tagsColumn } from '@/components/custom/resource-columns';
import { ProfileTimestamp } from '@/components/custom/timestamp';
import { workloadHealthColumn, useHealthColumn } from '@/features/workload-health/table';
import { stackBackupTarget } from './backup-cell';
import { backupColumn } from '@/features/backup-policies/table-coverage';
import { StateIndicator } from '@/components/custom/state-indicator';
import { StateBadge } from '@/components/custom/state-badge';
import { DataTable, DataTableEmptyState } from '@/components/ui/data-table';
import {
  AutoUpdateStatus,
  ImageUpdateState,
  RecreateStackOnNewCommitState,
  ResourceControlState,
  StackSource,
  StackView,
} from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { sortFns, type ColumnDef, type StockFeatures } from '@tanstack/react-table';
import { useMemo } from 'react';
import { Link, useNavigate } from 'react-router';
import { useSetSelectedResources } from '@/lib/atoms';
import { DropdownActionComponent } from '@/pages/types';
import { UPDATE_STATUS_UI, UpdateStatusIcon } from '@/components/custom/common';
import { truncate } from '@/lib/truncate';
import { ImageUpdate, UpdateStatusPopover } from '@/components/custom/image-update';
import { parseCitadelDate } from '@/lib/date-time';
import { formatId } from '@/lib/utils';
import { FileText, GitBranch } from 'lucide-react';
import { EmptyValue } from '@/features/tags/components';
import {
  getLatestStackUpdateCheckTime,
  getStackGitUpdateState,
  getStackImageUpdateStates,
  getStackUpdateStatus,
  getStackGitWarning,
} from './update-status';

export const StacksTable = ({
  items,
  actions,
  isLoading,
  emptyState,
}: {
  items: StackView[];
  isLoading: boolean;
  emptyState?: DataTableEmptyState;
  actions: Record<string, DropdownActionComponent<StackView>>;
}) => {
  const setSelectedResources = useSetSelectedResources<StackView>('Stack');
  const showHealth = useHealthColumn('Stack');
  const cols = useMemo(
    () => columns(actions ?? {}).filter((column) => showHealth || column.id !== 'probeHealth'),
    [actions, showHealth],
  );

  return (
    <DataTable
      memoizeRows
      columns={cols}
      data={items}
      isLoading={isLoading}
      emptyState={emptyState}
      onSelectionChange={setSelectedResources}
    />
  );
};

const columns = (
  actions: Record<string, DropdownActionComponent<StackView>>,
): ColumnDef<StockFeatures, StackView>[] => [
  selectionColumn<StackView>('Select stack'),
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => <StackNameRow stack={row.original} />,
    sortFn: (rowA: any, rowB: any): number => rowA.original?.name?.localeCompare(rowB.original?.name),
  },
  {
    accessorKey: 'status',
    header: ({ column }) => <SortableCell cellName="Status" column={column} />,
    cell: ({ row }) => (
      <StateBadge
        value={row.original.status}
        isProcessing={row.original.controlState === ResourceControlState.Processing}
      />
    ),
  },
  {
    id: 'source',
    accessorFn: getStackSourceLabel,
    header: ({ column }) => <SortableCell cellName="Source" column={column} />,
    cell: ({ row }) => <StackSourceCell stack={row.original} />,
  },
  {
    id: 'updateStatus',
    accessorFn: getStackUpdateStatus,
    header: ({ column }) => <SortableCell cellName="Update status" column={column} />,
    cell: ({ row }) => <StackUpdateStatusCell stack={row.original} />,
    sortFn: sortFns.text,
  },

  platformColumn<StackView>(),
  tagsColumn<StackView>(),
  workloadHealthColumn('Stack'),
  backupColumn<StackView>((row) => stackBackupTarget(row.id, row.backupCoverage)),
  actionsColumn(actions),
];

const StackNameRow = ({ stack }: { stack: StackView }) => {
  const navigate = useNavigate();
  function onClick() {
    navigate(`/stacks/edit/${stack.id}/`);
  }
  return (
    <div className="flex items-center whitespace-nowrap">
      <div className="flex items-center">
        <StateIndicator
          className="hidden md:flex"
          value={stack.status}
          isProcessing={stack.controlState === ResourceControlState.Processing}
        />
      </div>
      <span
        className="cursor-pointer text-foreground hover:underline"
        onClick={onClick}
        title={stack.name}
        onKeyDown={(e) => {
          if (e.key === 'Enter' || e.key === ' ') {
            onClick();
          }
        }}
        tabIndex={0}
        role="button"
        aria-label="Show stack details">
        {truncate(stack.name ?? '', 32, 'right')}
      </span>
    </div>
  );
};

const StackSourceCell = ({ stack }: { stack: StackView }) => {
  if (stack.stackSource === StackSource.Git) {
    const repositoryName = (stack.catalogGit ?? stack.source)?.gitRepositoryName ?? 'Git repository';
    const branch = (stack.catalogGit ?? stack.source)?.branch;
    const label = branch ? `${repositoryName}/${branch}` : repositoryName;

    return (
      <span className="flex min-w-0 items-center gap-2 text-sm " title={label}>
        <GitBranch className="size-3.5 shrink-0 text-foreground/80" />
        <span className="truncate">{label}</span>
      </span>
    );
  }

  return (
    <span className="flex min-w-0 items-center gap-2 text-sm" title={getStackSourceLabel(stack)}>
      <FileText className="size-3.5 shrink-0 text-foreground/80" />
      <span className="truncate">{getStackSourceLabel(stack)}</span>
    </span>
  );
};

const StackUpdateStatusCell = ({ stack }: { stack: StackView }) => {
  const states = [...getStackImageUpdateStates(stack)].sort(
    (a, b) => Number(b.updateAvailable) - Number(a.updateAvailable),
  );
  const gitState = getStackGitUpdateState(stack);
  const warning = getStackGitWarning(gitState);
  const status = getStackUpdateStatus(stack);

  if (status === AutoUpdateStatus.Unknown) {
    return <span className="text-muted-foreground text-sm">Not checked</span>;
  }

  const showSummary = gitState !== null || !states[0]?.updateAvailable;
  const updatedAt = showSummary && getLatestStackUpdateCheckTime(stack);

  return (
    <UpdateStatusPopover status={status} className="divide-y p-0">
      {showSummary && (
        <div className="space-y-3 px-4 py-3">
          <div className="flex items-start justify-between gap-2">
            <div className="min-w-0 space-y-1">
              <h4 className="wrap-anywhere text-sm font-medium leading-none text-foreground">{stack.name}</h4>
              {updatedAt && (
                <p className="text-xs text-muted-foreground">
                  Last successful check <ProfileTimestamp value={updatedAt} className="text-inherit" />
                </p>
              )}
            </div>
            <UpdateStatusIcon updateStatus={status} />
          </div>
          {gitState && <StackGitUpdateStateRow stack={stack} state={gitState} />}
          {warning && <p className="text-xs text-status-warning-foreground">{warning.description}</p>}
        </div>
      )}
      {states.slice(0, 4).map((state) => (
        <StackUpdateStateRow key={`${state.serviceName}:${state.imageName}`} state={state} />
      ))}
      {states[4]?.updateAvailable ? (
        <Link className="block px-4 py-2.5 text-xs text-primary hover:underline" to={`/stacks/edit/${stack.id}/`}>
          View all image updates
        </Link>
      ) : (
        states.length > 4 && (
          <p className="px-4 py-2.5 text-xs text-muted-foreground">+{states.length - 4} more services</p>
        )
      )}
    </UpdateStatusPopover>
  );
};

const StackGitUpdateStateRow = ({ stack, state }: { stack: StackView; state: RecreateStackOnNewCommitState }) => {
  const source = stack.catalogGit ?? stack.source;
  const remoteCommit = state.remoteCommitSha ?? undefined;

  return (
    <div className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 text-sm">
      <span className="text-muted-foreground text-xs">Git Repository</span>
      <span className="truncate" title={source?.gitRepositoryName ?? undefined}>
        {source?.gitRepositoryName ?? <EmptyValue />}
      </span>
      <span className="text-muted-foreground text-xs">Branch</span>
      <span className="truncate" title={source?.branch ?? undefined}>
        {source?.branch ?? <EmptyValue />}
      </span>
      <span className="text-muted-foreground text-xs">Current</span>
      <span className="font-mono text-xs text-foreground/80 truncate" title={state.currentCommitSha}>
        {formatId(state.currentCommitSha)}
      </span>
      {remoteCommit && (
        <>
          <span className="text-muted-foreground text-xs">Available</span>
          <span className="font-mono text-xs text-status-warning-foreground truncate" title={remoteCommit}>
            {formatId(remoteCommit)}
          </span>
        </>
      )}
    </div>
  );
};

const StackUpdateStateRow = ({ state }: { state: ImageUpdateState }) => {
  if (state.updateAvailable) return <ImageUpdate state={state} image={state.imageName} display="card" />;

  const status = parseCitadelDate(state.lastCheckedAt) ? AutoUpdateStatus.UpToDate : AutoUpdateStatus.Unknown;
  return (
    <div
      role="group"
      aria-label={state.serviceName}
      className="flex items-center justify-between gap-3 px-4 py-2.5 text-xs text-muted-foreground">
      <div className="min-w-0 wrap-anywhere">
        <span className="block font-medium text-foreground">{state.serviceName}</span>
        {state.imageName}
      </div>
      <div className="flex shrink-0 flex-col items-end">
        <span className="inline-flex items-center gap-1.5 font-medium text-foreground">
          <UpdateStatusIcon updateStatus={status} />
          {status === AutoUpdateStatus.Unknown ? 'Not checked' : UPDATE_STATUS_UI[status].label}
        </span>
        <span className="font-mono" title={state.currentDigest}>
          <span className="sr-only">Current digest </span>
          {formatId(state.currentDigest)}
        </span>
      </div>
    </div>
  );
};

const getStackSourceLabel = (stack: StackView): string => {
  if (stack.stackSource === StackSource.Host) return 'Host files';
  if (stack.stackSource !== StackSource.Git) return 'UI defined';

  const source = stack.catalogGit ?? stack.source;
  const repositoryName = source?.gitRepositoryName ?? 'Git repository';
  return source?.branch ? `${repositoryName}/${source.branch}` : repositoryName;
};
