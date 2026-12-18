import { actionsColumn, selectionColumn, tagsColumn } from '@/components/custom/resource-columns';
import { DataTable } from '@/components/ui/data-table';
import { AuthorizedGitRepositoryView, GitRepositoryStatus, ResourceControlState } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { Link } from 'react-router';
import { DropdownActionComponent } from '@/pages/types';
import { useSetSelectedResources } from '@/lib/atoms';
import { useMemo } from 'react';
import { StateIndicator } from '@/components/custom/state-indicator';
import { EmptyValue } from '@/features/tags/components';
import { Timestamp } from '@/components/custom/timestamp';
import type { DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';

const columns = (
  actions: Record<string, DropdownActionComponent<AuthorizedGitRepositoryView>>,
  formatDateTime: DateTimeFormatter,
): ColumnDef<StockFeatures, AuthorizedGitRepositoryView>[] => [
  selectionColumn<AuthorizedGitRepositoryView>('Select repository'),
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => <RepoNameRow repo={row.original} />,
    sortFn: (rowA, rowB) => rowA.original.name.localeCompare(rowB.original.name),
  },
  {
    accessorKey: 'url',
    header: ({ column }) => <SortableCell cellName="URL" column={column} />,
    cell: ({ row }) => (
      <span className="text-sm text-muted-foreground truncate max-w-75 block">{row.original.url}</span>
    ),
    sortFn: (rowA, rowB) => rowA.original.url.localeCompare(rowB.original.url),
  },
  {
    accessorKey: 'defaultBranch',
    header: ({ column }) => <SortableCell cellName="Branch" column={column} />,
    cell: ({ row }) => <span className="text-sm">{row.original.defaultBranch ?? <EmptyValue />}</span>,
  },
  {
    accessorKey: 'createdAt',
    header: ({ column }) => <SortableCell cellName="Created" column={column} />,
    cell: ({ row }) => <Timestamp value={row.original.createdAt} formatDateTime={formatDateTime} />,
    sortFn: (rowA, rowB) => String(rowA.original.createdAt).localeCompare(String(rowB.original.createdAt)),
  },
  tagsColumn<AuthorizedGitRepositoryView>(),
  actionsColumn(actions),
];

export const GitReposTable = ({
  items,
  actions,
  isLoading,
}: {
  items: AuthorizedGitRepositoryView[];
  isLoading: boolean;
  actions: Record<string, DropdownActionComponent<AuthorizedGitRepositoryView>>;
}) => {
  const setSelectedResources = useSetSelectedResources<AuthorizedGitRepositoryView>('GitRepository');
  const formatDateTime = useProfileDateTimeFormatter();
  const cols = useMemo(() => columns(actions ?? {}, formatDateTime), [actions, formatDateTime]);

  return <DataTable columns={cols} data={items} isLoading={isLoading} onSelectionChange={setSelectedResources} />;
};

const RepoNameRow = ({ repo }: { repo: AuthorizedGitRepositoryView }) => {
  const status = repo.status ?? GitRepositoryStatus.Unknown;

  return (
    <div className="flex items-center gap-1">
      <StateIndicator
        value={status}
        isProcessing={repo.controlState === ResourceControlState.Processing || status === GitRepositoryStatus.Pending}
      />
      <Link to={`../git-repos/edit/${repo.id}`} className="hover:underline">
        {repo.name}
      </Link>
    </div>
  );
};
