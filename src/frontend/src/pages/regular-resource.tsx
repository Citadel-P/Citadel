import { TableSelectionScope } from '@/components/ui/table-selection';
import { cn, humanizeResourceLabel } from '@/lib/utils';
import { ResourceListContent, useListSearch } from './resource-list';
import { AppContent } from '@/components/custom/app-content';
import { PluralResourceMap, ResourceType } from '@/api/types';
import { PageEmptyStateProvider } from '@/components/ui/empty-state';
import TaskSheet from '@/components/custom/task-sheet';
import { useSetSelectedResources } from '@/lib/atoms';
import { Fragment, useMemo, useState, useEffect, type ReactNode } from 'react';
import { useNavigate, useParams, useSearchParams } from 'react-router';
import { RegularResourceComponents } from './types';
import { ResourceHeader, resourceAddAction } from './resource-header';
import { resourceEmptyState } from './resource-empty-state';

type RegularResourceViewProps<T = any> = {
  Components: RegularResourceComponents<T>;
  type: string;
  showTaskSheet?: boolean;
  toolbarControl?: ReactNode;
};

const EMPTY_ITEMS: never[] = [];

export function RegularResourceView<T>(props: RegularResourceViewProps<T>) {
  const Provider = props.Components.Provider ?? Fragment;
  return (
    <Provider>
      <ResourceList {...props} />
    </Provider>
  );
}

const ResourceList = <T,>({ Components, type, showTaskSheet = true, toolbarControl }: RegularResourceViewProps<T>) => {
  const navigate = useNavigate();
  const platformId = useParams().platformId ?? '';
  const [searchParams, setSearchParams] = useSearchParams();
  const updatesFilter = searchParams.get('updates') === 'available';
  const { search, setSearch, searchKey, clearSearch } = useListSearch();
  const [addDialogOpen, setAddDialogOpen] = useState(false);

  const {
    items,
    total,
    capabilities,
    isLoading = false,
    error,
    refetch,
    isFetching,
    realtimeGroup,
    pausedFilterParams,
  } = Components.useData?.(platformId) ?? {};
  const header = Components.header ?? {};
  const AddDialog = header.AddDialog;

  const filtered = useMemo(
    () => (Components.filterItems ? Components.filterItems(items ?? EMPTY_ITEMS, search) : (items ?? EMPTY_ITEMS)),
    [items, search, Components],
  );

  const setSelected = useSetSelectedResources(type as ResourceType);
  useEffect(() => {
    return () => setSelected([]);
  }, [type, setSelected, updatesFilter]);

  const filterParams = [
    ...(header.showTagFilter ? ['tags'] : []),
    ...(header.showPlatformFilter ? ['platformId'] : []),
    ...(header.activeFilterParams ?? []),
  ];
  const clearFilters = () => {
    clearSearch();
    setSearchParams((params) => {
      const next = new URLSearchParams(params);
      [...filterParams, 'page', 'cursor'].forEach((parameter) => next.delete(parameter));
      return next;
    });
  };
  const handleAdd = () => (AddDialog ? setAddDialogOpen(true) : navigate(header.addButtonUrl ?? './add'));
  const activeFilterCount = filterParams.filter(
    (key) => !pausedFilterParams?.includes(key) && searchParams.getAll(key).some((value) => value.trim().length > 0),
  ).length;
  const isFiltered = Boolean(search.trim()) || activeFilterCount > 0;
  const add = resourceAddAction(type, header, !capabilities?.canWrite, handleAdd);
  const emptyState = resourceEmptyState({
    label: header.itemLabel ?? header.title ?? humanizeResourceLabel(PluralResourceMap[type as ResourceType] ?? type),
    Icon: Components.Icon,
    isFiltered,
    onClearFilters: clearFilters,
    unfiltered: Components.emptyState,
    add,
  });

  const Content = Components.Content;
  const joined = header.joined !== false && !error;
  const ContentWrapper = toolbarControl ? 'div' : AppContent;

  return (
    <div className="flex-col justify-between relative">
      <TableSelectionScope>
        <ContentWrapper
          className={cn(
            'flex flex-col gap-(--section-gap)',
            joined &&
              '[&_[data-slot=table-container]]:rounded-t-none [&_[data-slot=table-container]]:border-t-0 [&_[data-slot=table-header]_tr]:bg-sidebar!',
          )}>
          <ResourceHeader
            {...header}
            toolbarControl={toolbarControl}
            type={type}
            icon={Components.Icon}
            joined={joined}
            Panel={joined ? Components.SubHeader : undefined}
            count={header.showSearch !== false && !isLoading && Array.isArray(items) ? filtered.length : undefined}
            total={total ?? items?.length}
            add={add}
            activeFilterCount={activeFilterCount}
            onSearch={setSearch}
            searchKey={searchKey}
          />
          {AddDialog && <AddDialog open={addDialogOpen} onOpenChange={setAddDialogOpen} />}

          {Components.SubHeader && !joined && <Components.SubHeader />}

          <ResourceListContent items={items} error={error} refetch={refetch} isFetching={isFetching}>
            <PageEmptyStateProvider value={emptyState}>
              <Content
                key={Components.GroupActions ? String(updatesFilter) : undefined}
                items={filtered}
                realtimeGroup={realtimeGroup}
                actions={Components.DropdownActions ?? {}}
                isLoading={isLoading}
                search={search}
                isFiltered={isFiltered}
              />
            </PageEmptyStateProvider>
          </ResourceListContent>
        </ContentWrapper>

        {!error && Components.GroupActions && <Components.GroupActions items={filtered} />}
      </TableSelectionScope>
      {showTaskSheet && type !== 'Alert' && type !== 'Activity' && <TaskSheet type={type as ResourceType} />}
    </div>
  );
};
