import { actionsColumn, selectionColumn, tagsColumn } from '@/components/custom/resource-columns';
import { BuildProjectBuilderKind, AuthorizedProject, BuildRunStatus, BuildRunView } from '@/api/generated/api.types';
import { LastRunCell } from '@/components/custom/last-run-cell';
import { Timestamp } from '@/components/custom/timestamp';
import SortableCell from '@/components/custom/sortable-cell';
import { StateIndicator } from '@/components/custom/state-indicator';
import { DataTable } from '@/components/ui/data-table';
import { useSetSelectedResources } from '@/lib/atoms';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import type { DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { DropdownActionComponent } from '@/pages/types';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { GitBranch, Server } from 'lucide-react';
import { useContext, useMemo } from 'react';
import { Link } from 'react-router';
import { isActiveBuildRun, isBuildProjectActive } from './build-run-state';

type ActionMap = Record<string, DropdownActionComponent<AuthorizedProject>>;

export function BuildsTable({
  items,
  actions,
  isLoading,
}: {
  items: AuthorizedProject[];
  isLoading: boolean;
  actions: ActionMap;
}) {
  const setSelectedResources = useSetSelectedResources<AuthorizedProject>('Build');
  const formatDateTime = useProfileDateTimeFormatter();
  const latestRuns = useMemo(() => indexLatestRuns(items), [items]);
  const cols = useMemo(() => columns(actions ?? {}, latestRuns, formatDateTime), [actions, latestRuns, formatDateTime]);

  return <DataTable columns={cols} data={items} isLoading={isLoading} onSelectionChange={setSelectedResources} />;
}

function RunnerName({ platformId, snapshot }: { platformId?: string | null; snapshot?: string | null }) {
  const platforms = useContext(PlatformInventoryContext)?.platforms;
  const name = platforms?.find((platform) => platform.id === platformId)?.name ?? snapshot ?? platformId ?? '-';
  return (
    <span className="truncate" title={name}>
      {name}
    </span>
  );
}

const columns = (
  actions: ActionMap,
  latestRuns: Map<string, BuildRunView>,
  formatDateTime: DateTimeFormatter,
): ColumnDef<StockFeatures, AuthorizedProject>[] => [
  selectionColumn<AuthorizedProject>('Select build'),
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => <BuildNameRow project={row.original} run={latestRuns.get(row.original.id)} />,
    sortFn: (rowA, rowB) => rowA.original.name.localeCompare(rowB.original.name),
  },
  {
    accessorKey: 'branch',
    header: ({ column }) => <SortableCell cellName="Source" column={column} />,
    cell: ({ row }) => (
      <span className="inline-flex min-w-0 max-w-72 items-center gap-2 text-sm">
        <GitBranch className="size-3.5 shrink-0 text-muted-foreground" />
        <span className="truncate" title={row.original.branch}>
          {row.original.branch}
        </span>
      </span>
    ),
    sortFn: (rowA, rowB) => rowA.original.branch.localeCompare(rowB.original.branch),
  },
  {
    accessorKey: 'platformId',
    header: ({ column }) => <SortableCell cellName="Runner" column={column} />,
    cell: ({ row }) => {
      const run = latestRuns.get(row.original.id);
      const isPoolBuild = row.original.builderKind === BuildProjectBuilderKind.BuildAgentPool;
      const label = isPoolBuild ? row.original.buildAgentPoolId : (run?.platformSnapshot?.name ?? undefined);
      return (
        <span className="inline-flex min-w-0 max-w-72 items-center gap-2 text-sm">
          <Server className="size-3.5 shrink-0 text-muted-foreground" />
          {isPoolBuild ? (
            <span className="truncate" title={label ?? undefined}>
              Build pool
            </span>
          ) : (
            <RunnerName platformId={row.original.platformId} snapshot={label} />
          )}
        </span>
      );
    },
  },
  {
    accessorKey: 'imageRepository',
    header: ({ column }) => <SortableCell cellName="Image" column={column} />,
    cell: ({ row }) => (
      <span className="inline-flex min-w-0 max-w-80 flex-col text-sm">
        <span
          className="truncate"
          title={row.original.pushToRegistry === false ? 'Local image' : row.original.imageRepository}>
          {row.original.pushToRegistry === false ? 'Local image' : row.original.imageRepository}
        </span>
        <span className="truncate text-xs text-muted-foreground" title={row.original.tagTemplates.join(', ')}>
          {row.original.tagTemplates.join(', ')}
        </span>
      </span>
    ),
  },
  {
    id: 'lastRun',
    header: ({ column }) => <SortableCell cellName="Last run" column={column} />,
    cell: ({ row }) => {
      const run = latestRuns.get(row.original.id);
      const isProjectProcessing = isBuildProjectProcessing(row.original);
      if (!run) {
        return (
          <LastRunCell status={isProjectProcessing ? BuildRunStatus.Queued : undefined}>
            {isProjectProcessing ? 'In progress' : null}
          </LastRunCell>
        );
      }

      return (
        <LastRunCell status={run.status}>
          <Timestamp value={run.completedAt ?? run.startedAt ?? run.queuedAt} formatDateTime={formatDateTime} />
        </LastRunCell>
      );
    },
    sortFn: (rowA, rowB) =>
      String(latestRuns.get(rowA.original.id)?.queuedAt ?? '').localeCompare(
        String(latestRuns.get(rowB.original.id)?.queuedAt ?? ''),
      ),
  },
  tagsColumn<AuthorizedProject>(),
  actionsColumn(actions),
];

const BuildNameRow = ({ project, run }: { project: AuthorizedProject; run?: BuildRunView }) => (
  <div className="flex min-w-0 items-center gap-1">
    {run ? (
      <StateIndicator
        value={run.status}
        isProcessing={isBuildProjectProcessing(project) && isActiveRun(run)}
        kind="buildRun"
      />
    ) : isBuildProjectProcessing(project) ? (
      <StateIndicator value={BuildRunStatus.Queued} isProcessing kind="buildRun" />
    ) : (
      <StateIndicator value={project.enabled} enableLabel />
    )}
    <Link to={`../builds/edit/${project.id}`} title={project.name} className="truncate text-sm hover:underline">
      {project.name}
    </Link>
  </div>
);

function indexLatestRuns(projects: AuthorizedProject[]) {
  const map = new Map<string, BuildRunView>();

  for (const project of projects) {
    if (project.latestRun) map.set(project.id, project.latestRun);
  }

  return map;
}

export function isActiveRun(run: Pick<BuildRunView, 'status'>) {
  return isActiveBuildRun(run);
}

function isBuildProjectProcessing(project: Pick<AuthorizedProject, 'controlState' | 'currentRunId' | 'latestRun'>) {
  return isBuildProjectActive(project);
}
