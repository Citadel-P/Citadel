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
import { useNavigate } from 'react-router';
import { useSetSelectedResources } from '@/lib/atoms';
import { DropdownActionComponent } from '@/pages/types';
import { UPDATE_STATUS_UI, UpdateStatusIcon } from '@/components/custom/common';
import { truncate } from '@/lib/truncate';
import { HoverCard, HoverCardContent, HoverCardTrigger } from '@/components/ui/hover-card';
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
  if (stack.stackSource === StackSource.Host) {
    return (
      <span className="flex items-center gap-2 text-sm">
        <FileText className="size-3.5 text-foreground/80" />
        Host files
        {stack.stackUpdateState?.$type === 'Host' && stack.stackUpdateState.sourceState !== 'Unchanged' && (
          <StateBadge kind="hostSource" value={stack.stackUpdateState.sourceState} />
        )}
      </span>
    );
  }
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
    <span className="flex min-w-0 items-center gap-2 text-sm" title="UI defined">
      <FileText className="size-3.5 shrink-0 text-foreground/80" />
      <span className="truncate">UI defined</span>
    </span>
  );
};

const StackUpdateStatusCell = ({ stack }: { stack: StackView }) => {
  const states = getStackImageUpdateStates(stack);
  const gitState = getStackGitUpdateState(stack);
  const warning = getStackGitWarning(gitState);
  const status = getStackUpdateStatus(stack);
  const { label } = UPDATE_STATUS_UI[status];

  if (status === AutoUpdateStatus.Unknown) {
    return <span className="text-muted-foreground text-sm">Not checked</span>;
  }

  const updatedAt = getLatestStackUpdateCheckTime(stack);

  return (
    <HoverCard openDelay={150} closeDelay={150}>
      <HoverCardTrigger asChild>
        <div className="inline-flex cursor-default items-center gap-2">
          <UpdateStatusIcon updateStatus={status} />
          <span>{label}</span>
        </div>
      </HoverCardTrigger>
      <HoverCardContent align="start" className="w-96 p-4 shadow-lg border-border">
        <div className="flex justify-between items-start mb-4">
          <div className="space-y-1">
            <h4 className="text-sm font-medium leading-none text-foreground">{stack.name}</h4>
            {updatedAt && (
              <p className="text-xs text-muted-foreground">
                Checked <ProfileTimestamp value={updatedAt} className="text-inherit" />
              </p>
            )}
          </div>
          <UpdateStatusIcon updateStatus={status} />
        </div>

        <div className="space-y-3">
          {gitState && <StackGitUpdateStateRow stack={stack} state={gitState} />}
          {warning && <p className="text-xs text-status-warning-foreground">{warning.description}</p>}
          {states.slice(0, 4).map((state) => (
            <StackUpdateStateRow key={`${state.serviceName}:${state.imageName}`} state={state} />
          ))}
          {states.length > 4 && <p className="text-xs text-muted-foreground">+{states.length - 4} more services</p>}
        </div>
      </HoverCardContent>
    </HoverCard>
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
  return (
    <div className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 text-sm">
      <span className="text-muted-foreground text-xs">Service</span>
      <span className="truncate" title={state.serviceName}>
        {state.serviceName}
      </span>
      <span className="text-muted-foreground text-xs">Image</span>
      <span className="truncate text-xs" title={state.imageName}>
        {truncate(state.imageName, 36)}
      </span>
      <span className="text-muted-foreground text-xs">Current</span>
      <span className="font-mono text-xs text-foreground/80 truncate" title={state.currentDigest}>
        {formatId(state.currentDigest)}
      </span>
      {state.updateAvailable && (
        <>
          <span className="text-muted-foreground text-xs">Available</span>
          <span
            className="font-mono text-xs text-status-warning-foreground truncate"
            title={state.remoteDigest ?? undefined}>
            {formatId(state.remoteDigest ?? undefined)}
          </span>
        </>
      )}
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
