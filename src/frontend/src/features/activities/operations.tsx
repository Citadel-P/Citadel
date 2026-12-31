import { useCallback, useContext, useEffect, useMemo, useRef, useState, useId, type ReactNode } from 'react';
import { useSearchParams } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import type { ColumnDef, StockFeatures } from '@tanstack/react-table';
import { ListFilter, RotateCcw, SquareStack } from 'lucide-react';
import { ActivityResourceType, LookupResourceType, type OperationHistoryItem } from '@/api/generated/api.types';
import { ActorCell, PagedDataTable, ResourceSelectorField, SelectField } from '@/components/custom/common';
import { createResourceTargetColumn } from '@/components/custom/resource-target-column';
import SortableCell from '@/components/custom/sortable-cell';
import { StateBadge } from '@/components/custom/state-badge';
import { Timestamp } from '@/components/custom/timestamp';
import { PageEmptyStateProvider } from '@/components/ui/empty-state';
import { Button } from '@/components/ui/button';
import { TabActions } from '@/components/custom/tab-actions';
import { cn } from '@/lib/utils';
import { useIsMobile } from '@/hooks/use-mobile';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { historyKinds, labels } from '@/layout/operations/model';
import { formatRunDuration } from '@/lib/date-time';
import { useRead } from '@/lib/hooks';
import { reconcileEventPages } from '@/lib/collection-scope';
import { CitadelIcons, OperationsIcon } from '@/lib/icons';
import { Operations } from '@/lib/operations';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { humanizeResourceLabel } from '@/lib/utils';
import { resourceEmptyState } from '@/pages/resource-empty-state';
import { ResourceListContent } from '@/pages/resource-list';

export type HistoryScope = { resourceType: ActivityResourceType; resourceId: string };
export const operationTypes = [
  'Stack',
  'Deployment',
  'Platform',
  'SwarmService',
  'BackupPolicy',
  'Script',
  'Build',
] as const;
const resourceOptions = operationTypes.map((value) => ({
  value,
  label: humanizeResourceLabel(value),
  icon: CitadelIcons[value],
}));
const field = 'w-full shrink min-w-0 @min-[32rem]/history:w-48';
const empty: OperationHistoryItem[] = [];
function label(kind: string) {
  if (kind === 'SwarmService') return 'Swarm action';
  const key = historyKinds[kind];
  return key ? labels[key] : kind;
}

function useOperationUpdates() {
  const client = useQueryClient();
  const invalidate = useCallback(() => {
    void reconcileEventPages(
      client,
      'listOperations',
      (key) => !(key[1] as { query?: { activityId?: string } })?.query?.activityId,
    );
  }, [client]);
  useRealtimeGroup({
    groupName: 'operation-history',
    setupEventListeners: useCallback((hub) => hub.on('OperationHistoryChanged', invalidate), [invalidate]),
    removeEventListeners: useCallback((hub) => hub.off('OperationHistoryChanged', invalidate), [invalidate]),
  });
}

function useOperationFilters(scope?: HistoryScope) {
  const [search, setSearch] = useSearchParams();
  const [local, setLocal] = useState(() => new URLSearchParams());
  const params = scope ? local : search;
  const read = (key: string) => params.get(key) || undefined;
  const resourceType = scope?.resourceType ?? read('resourceType');
  const resourceId = scope?.resourceId ?? read('resourceId');
  const platformId = read('platformId');
  const id = scope ? undefined : read('operation');
  const page = Math.max(1, parseInt(read('page') ?? '1', 10) || 1);
  const pageSize = [25, 50, 100, 200].find((n) => n === Number(read('pageSize'))) ?? 25;
  const patch = (changes: Record<string, string | number | undefined>) => {
    const next = new URLSearchParams(params);
    for (const key of ['page', 'operation', 'kind', 'status', 'range', 'since', 'until']) next.delete(key);
    for (const [key, value] of Object.entries(changes)) {
      if (!value || value === 'All') next.delete(key);
      else next.set(key, String(value));
    }
    if (scope) setLocal(next);
    else setSearch(next, { replace: true });
  };
  const reset = () => patch({ resourceType: undefined, resourceId: undefined, platformId: undefined });
  const filtered = !!(id || (!scope && (resourceType || resourceId || platformId)));
  return {
    query: { resourceType, resourceId, platformId, id, page, pageSize },
    patch,
    reset,
    filtered,
  };
}

// Use the width of the History toolbar, including when a sidebar is open.
export function HistoryFilters({ children, count }: { children: ReactNode; count: number }) {
  const [expanded, setExpanded] = useState(false);
  const id = useId();
  return (
    <TabActions>
      <Button
        type="button"
        className="ml-auto @max-[24rem]/history:px-2 @min-[60rem]/history:hidden"
        variant="outline"
        size="sm"
        aria-label={count ? `Filters, ${count} active` : 'Filters'}
        aria-expanded={expanded}
        aria-controls={id}
        onClick={() => setExpanded(!expanded)}>
        <ListFilter />
        <span className="@max-[24rem]/history:sr-only">Filters</span>
        {count > 0 && <span className="rounded-sm bg-primary/10 px-1.5 text-xs text-primary">{count}</span>}
      </Button>
      <div
        id={id}
        className={cn(
          'ml-auto min-w-0 flex-1 items-center justify-end gap-2 [&>*]:min-w-0 @max-[76rem]/history:[&_[role=combobox]]:gap-1 @max-[76rem]/history:[&_[role=combobox]]:px-2',
          expanded
            ? 'flex @max-[60rem]/history:order-last @max-[60rem]/history:basis-full @max-[60rem]/history:flex-wrap @max-[60rem]/history:py-2'
            : 'hidden @min-[60rem]/history:flex',
        )}>
        {children}
      </div>
    </TabActions>
  );
}

function Filters({ filters }: { filters: ReturnType<typeof useOperationFilters> }) {
  const {
    query: { resourceType, resourceId, platformId },
    patch,
    filtered,
    reset,
  } = filters;
  const target = operationTypes.find((type) => type === resourceType);
  return (
    <HistoryFilters count={[resourceType, resourceId, platformId].filter(Boolean).length}>
      <SelectField
        aria-label="Resource type"
        value={resourceType ?? 'All'}
        className={field}
        onChange={(value) => patch({ resourceType: value, resourceId: undefined, platformId: undefined })}
        options={resourceOptions}
        allIcon={SquareStack}
        allLabel="All resources"
        placeholder="All resources"
      />
      {target && (
        <ResourceSelectorField
          aria-label="Resource"
          targetType={LookupResourceType[target]}
          selected={resourceId}
          onSelect={(v) => patch({ resourceId: v?.id })}
          placeholder={'Select ' + humanizeResourceLabel(target)}
          className={field}
        />
      )}
      {target !== 'Platform' && target !== 'Script' && target !== 'Build' && (
        <ResourceSelectorField
          aria-label="Platform"
          targetType={LookupResourceType.Platform}
          selected={platformId}
          onSelect={(v) => patch({ platformId: v?.id })}
          placeholder="All platforms"
          className={field}
        />
      )}
      {filtered && (
        <Button type="button" variant="ghost" size="sm" onClick={reset} title="Reset filters" aria-label="Reset">
          <RotateCcw className="@min-[76rem]/history:hidden" />
          <span className="@max-[76rem]/history:sr-only">Reset</span>
        </Button>
      )}
    </HistoryFilters>
  );
}

export function OperationTable({ scope }: { scope?: HistoryScope }) {
  const filters = useOperationFilters(scope);
  const { query, filtered, reset, patch } = filters;
  const { data, error, isFetching, isLoading, refetch } = useRead(
    'listOperations',
    { query },
    { gcTime: 0, refetchOnMount: 'always', retry: false },
  );
  useOperationUpdates();
  const format = useProfileDateTimeFormatter();
  const inspect = useContext(Operations)?.inspect;
  const select = useCallback((item: OperationHistoryItem) => inspect?.(item), [inspect]);
  const selected = useRef<string | undefined>(undefined);
  const rows = data?.data.items ?? empty;
  useEffect(() => {
    if (!query.id) selected.current = undefined;
    const item = rows.find((item) => item.id === query.id);
    if (!error && item && selected.current !== item.id) {
      selected.current = item.id;
      select(item);
    }
  }, [rows, query.id, error, select]);
  const mobile = useIsMobile();
  const showTrigger = rows.some((item) => item.trigger);
  const columns = useMemo(() => {
    const columns: ColumnDef<StockFeatures, OperationHistoryItem>[] = [
      {
        id: 'operation',
        header: 'Operation',
        cell: ({ row: { original: item } }) => (
          <button type="button" className="table-link text-left whitespace-normal" onClick={() => select(item)}>
            {label(item.kind)}
            {((mobile && !scope) || item.kind === 'Pull' || item.kind === 'Copy') && (
              <span className="block text-xs font-normal text-muted-foreground wrap-anywhere">{item.name}</span>
            )}
          </button>
        ),
      },
    ];
    if (!scope) {
      columns.push(
        createResourceTargetColumn({
          id: 'target',
          header: 'Target',
          getValue: (item: OperationHistoryItem) =>
            item.resourceName
              ? {
                  target: {
                    resourceType: item.resourceType,
                    resourceId: item.resourceId,
                    resourceName: item.resourceName,
                  },
                }
              : { label: '', content: '—' },
        }),
      );
    }
    columns.push({
      id: 'status',
      header: 'Status',
      cell: ({ row: { original: item } }) => (
        <StateBadge
          className="whitespace-normal"
          kind="operation"
          value={item.status === 'Warning' ? 'SucceededWithWarnings' : item.status}
        />
      ),
    });
    if (showTrigger) columns.push({ id: 'trigger', header: 'Trigger', cell: ({ row }) => row.original.trigger ?? '—' });
    columns.push(
      {
        id: 'duration',
        header: 'Duration',
        cell: ({ row: { original: item } }) =>
          item.finishedAt
            ? formatRunDuration(Math.max(0, Date.parse(item.finishedAt) - Date.parse(item.startedAt)))
            : '—',
      },
      {
        id: 'started',
        header: 'Started',
        cell: ({ row }) => (
          <Timestamp className="whitespace-normal" value={row.original.startedAt} formatDateTime={format} />
        ),
      },
      {
        id: 'user',
        accessorFn: (item) => item.actorName ?? undefined,
        sortUndefined: 'last',
        header: ({ column }) => <SortableCell cellName="User" column={column} />,
        cell: ({ row: { original: item } }) =>
          item.actorType && item.actorName ? <ActorCell type={item.actorType} name={item.actorName} /> : '—',
      },
    );
    return columns;
  }, [select, format, scope, showTrigger, mobile]);
  return (
    <div className="flex flex-col gap-3">
      {!scope && <Filters filters={filters} />}
      {query.id && (
        <Button className="self-start" variant="outline" size="sm" onClick={() => patch({})}>
          Show all operations
        </Button>
      )}
      <ResourceListContent items={rows} error={error} refetch={refetch} isFetching={isFetching}>
        <PageEmptyStateProvider
          value={resourceEmptyState({
            label: 'Operations',
            Icon: OperationsIcon,
            isFiltered: filtered,
            onClearFilters: reset,
            unfiltered: { description: 'Operations appear here when an accessible run is recorded.' },
          })}>
          <PagedDataTable
            mobileColumns={['operation', 'status']}
            columns={columns}
            data={rows}
            isLoading={isLoading}
            query={query}
            setQuery={patch}
            totalCount={data?.data.totalCount}
            getRowId={(row) => row.kind + '-' + row.id}
          />
        </PageEmptyStateProvider>
      </ResourceListContent>
    </div>
  );
}
