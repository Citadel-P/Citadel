import { actionsColumn, selectionColumn, tagsColumn } from '@/components/custom/resource-columns';
import { BuildProjectBuilderKind, AuthorizedProject, BuildRunStatus, BuildRunView } from '@/api/generated/api.types';
import { LastRunCell } from '@/components/custom/last-run-cell';
import { Timestamp } from '@/components/custom/timestamp';
import SortableCell from '@/components/custom/sortable-cell';
import { StateIndicator } from '@/components/custom/state-indicator';
import { DataTable } from '@/components/ui/data-table';
import { useSetSelectedResources } from '@/lib/atoms';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { parseCitadelDate, type DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { DropdownActionComponent } from '@/pages/types';
import { StockFeatures, ColumnDef, sortFn_basic } from '@tanstack/react-table';
import { GitBranch, Server } from 'lucide-react';
import { useContext, useMemo } from 'react';
import { Link } from 'react-router';
import { isActiveBuildRun, isBuildProjectActive } from './build-run-state';

type ActionMap = Record<string, DropdownActionComponent<AuthorizedProject>>;

type BuildRow = AuthorizedProject & { runnerName: string };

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
  const platforms = useContext(PlatformInventoryContext)?.platforms;
  const rows = useMemo(() => {
    const names = new Map(platforms?.map((platform) => [platform.id, platform.name]));
    return items.map((project) => ({
      ...project,
      runnerName:
        project.builderKind === BuildProjectBuilderKind.BuildAgentPool
          ? 'Build pool'
          : (names.get(project.platformId ?? '') ??
            project.latestRun?.platformSnapshot?.name ??
            project.platformId ??
            '-'),
    }));
  }, [items, platforms]);
  const cols = useMemo(() => columns(actions ?? {}, formatDateTime), [actions, formatDateTime]);
  return <DataTable columns={cols} data={rows} isLoading={isLoading} onSelectionChange={setSelectedResources} />;
}

const runTime = (run: BuildRunView | null) => run?.completedAt ?? run?.startedAt ?? run?.queuedAt;

const columns = (actions: ActionMap, formatDateTime: DateTimeFormatter): ColumnDef<StockFeatures, BuildRow>[] => [
  selectionColumn<BuildRow>('Select build'),
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => <BuildNameRow project={row.original} run={row.original.latestRun ?? undefined} />,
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
    id: 'platformId',
    accessorKey: 'runnerName',
    header: ({ column }) => <SortableCell cellName="Runner" column={column} />,
    cell: ({ row }) => {
      const { runnerName, builderKind, buildAgentPoolId } = row.original;
      return (
        <span className="inline-flex min-w-0 max-w-72 items-center gap-2 text-sm">
          <Server className="size-3.5 shrink-0 text-muted-foreground" />
          <span
            className="truncate"
            title={
              builderKind === BuildProjectBuilderKind.BuildAgentPool ? (buildAgentPoolId ?? undefined) : runnerName
            }>
            {runnerName}
          </span>
        </span>
      );
    },
  },
  {
    id: 'imageRepository',
    accessorFn: (project) => (project.pushToRegistry === false ? 'Local image' : project.imageRepository),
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
    accessorFn: (project) => parseCitadelDate(runTime(project.latestRun))?.getTime(),
    sortFn: sortFn_basic,
    sortUndefined: 'last',
    header: ({ column }) => <SortableCell cellName="Last run" column={column} />,
    cell: ({ row }) => {
      const run = row.original.latestRun;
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
          <Timestamp value={runTime(run)} formatDateTime={formatDateTime} />
        </LastRunCell>
      );
    },
  },
  tagsColumn<BuildRow>(),
  actionsColumn<BuildRow>(actions),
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

export function isActiveRun(run: Pick<BuildRunView, 'status'>) {
  return isActiveBuildRun(run);
}

function isBuildProjectProcessing(project: Pick<AuthorizedProject, 'controlState' | 'currentRunId' | 'latestRun'>) {
  return isBuildProjectActive(project);
}
