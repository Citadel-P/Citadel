import { TableSelectionScope } from '@/components/ui/table-selection';
import { cn } from '@/lib/utils';
import { canShowCachedResource } from '@/lib/request-error';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { AppContent } from '@/components/custom/app-content';
import { PluralResourceMap, ResourceType } from '@/api/types';
import { PageEmptyStateProvider } from '@/components/ui/empty-state';
import TaskSheet from '@/components/custom/task-sheet';
import { useSelectedResources } from '@/lib/atoms';
import { Fragment, useCallback, useMemo, useState, useEffect, type ReactNode } from 'react';
import { useNavigate, useParams, useSearchParams } from 'react-router';
import { RegularResourceComponents } from './types';
import { ResourceHeader } from './resource-header';
import { humanizeResourceLabel, resourceEmptyState } from './resource-empty-state';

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
  const [search, setSearch] = useState('');
  const [searchKey, setSearchKey] = useState(0);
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
  } = Components.useData?.(platformId) ?? {};
  const headerCfg = Components.header ?? { showSearch: true, showAdd: true };
  const AddDialog = headerCfg.AddDialog;

  const filtered = useMemo(
    () => (Components.filterItems ? Components.filterItems(items ?? EMPTY_ITEMS, search) : (items ?? EMPTY_ITEMS)),
    [items, search, Components],
  );

  const [_, setSelected] = useSelectedResources(type as ResourceType);
  useEffect(() => {
    return () => setSelected([]);
  }, [type, setSelected, updatesFilter]);

  const hasActiveUrlFilters =
    (headerCfg.showTagFilter && searchParams.getAll('tags').some((tag) => tag.trim().length > 0)) ||
    (headerCfg.showPlatformFilter && Boolean(searchParams.get('platformId')?.trim())) ||
    (headerCfg.activeFilterParams?.some((parameter) => Boolean(searchParams.get(parameter)?.trim())) ?? false);

  const filterParams = useMemo(
    () => [
      ...(headerCfg.showTagFilter ? ['tags'] : []),
      ...(headerCfg.showPlatformFilter ? ['platformId'] : []),
      ...(headerCfg.activeFilterParams ?? []),
    ],
    [headerCfg.showTagFilter, headerCfg.showPlatformFilter, headerCfg.activeFilterParams],
  );
  const clearFilters = useCallback(() => {
    setSearch('');
    setSearchKey((key) => key + 1);
    setSearchParams((params) => {
      const next = new URLSearchParams(params);
      [...filterParams, 'page', 'cursor'].forEach((parameter) => next.delete(parameter));
      return next;
    });
  }, [filterParams, setSearchParams]);
  const handleAdd = () => (AddDialog ? setAddDialogOpen(true) : navigate(headerCfg.addButtonUrl ?? './add'));
  const isFiltered = Boolean(search.trim()) || hasActiveUrlFilters;
  const emptyState = resourceEmptyState({
    label:
      headerCfg.itemLabel ?? headerCfg.title ?? humanizeResourceLabel(PluralResourceMap[type as ResourceType] ?? type),
    Icon: Components.Icon,
    isFiltered,
    onClearFilters: clearFilters,
    unfiltered: Components.emptyState,
    add: headerCfg.showAdd
      ? {
          title: headerCfg.addButtonTitle ?? `Add ${humanizeResourceLabel(type)}`,
          disabled: !capabilities?.canWrite,
          onAdd: handleAdd,
        }
      : undefined,
  });

  const Content = Components.Content;
  const hasItems = Array.isArray(items)
    ? items.length > 0
    : Boolean((items as { items?: unknown[] } | undefined)?.items?.length);
  const showContent = !error || (hasItems && canShowCachedResource(error));
  const joined = !!headerCfg.joined && !error;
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
            toolbarControl={toolbarControl}
            type={type}
            icon={Components.Icon}
            title={headerCfg.title}
            subtitle={headerCfg.subtitle}
            itemLabel={headerCfg.itemLabel}
            variant={headerCfg.variant}
            joined={joined}
            Panel={joined ? Components.SubHeader : undefined}
            count={headerCfg.showSearch && !isLoading && Array.isArray(items) ? filtered.length : undefined}
            total={total ?? items?.length}
            Details={headerCfg.Details}
            showSearch={headerCfg.showSearch}
            showAdd={headerCfg.showAdd}
            showTagFilter={headerCfg.showTagFilter}
            showPlatformFilter={headerCfg.showPlatformFilter}
            addDisabled={!capabilities?.canWrite}
            addButtonTitle={headerCfg.addButtonTitle}
            Extra={headerCfg.Extra}
            Actions={headerCfg.Actions}
            onSearch={setSearch}
            searchKey={searchKey}
            onAdd={handleAdd}
          />
          {AddDialog && <AddDialog open={addDialogOpen} onOpenChange={setAddDialogOpen} />}

          {Components.SubHeader && !joined && <Components.SubHeader />}

          {!!error && (
            <ResourceReadError
              page
              error={error}
              refetch={refetch}
              isFetching={isFetching}
              stale={hasItems && showContent}
            />
          )}
          {showContent && (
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
          )}
        </ContentWrapper>

        {!error && Components.GroupActions && <Components.GroupActions items={filtered} />}
      </TableSelectionScope>
      {showTaskSheet && type !== 'Alert' && type !== 'Activity' && <TaskSheet type={type as ResourceType} />}
    </div>
  );
};
