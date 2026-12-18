import { TableSelectionScope } from '@/components/ui/table-selection';
import { canShowCachedResource } from '@/lib/request-error';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { AppContent } from '@/components/custom/app-content';
import { PluralResourceMap, ResourceType } from '@/api/types';
import { SearchField } from '@/components/custom/search-field';
import TaskSheet from '@/components/custom/task-sheet';
import { Button } from '@/components/ui/button';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useSetSelectedResources } from '@/lib/atoms';
import { useLocalStorage } from '@/lib/hooks';
import {
  resourceTabBarClassName,
  resourceTabIndicatorClassName,
  resourceTabTriggerClassName,
} from '@/components/custom/resource-tabs';
import { Plus } from 'lucide-react';
import { useState, useEffect } from 'react';
import { PageEmptyStateProvider } from '@/components/ui/empty-state';
import { resourceEmptyState } from './resource-empty-state';
import { useNavigate, useParams } from 'react-router';
import { ResourceHeader } from './resource-header';
import { TabElement, TabbedResourceComponents } from './types';
import { usePlatformContext } from '@/lib/context/app-context';
import { hasCapability } from '@/lib/resource-capabilities';

type TabbedResourceViewProps<T = any> = {
  Components: TabbedResourceComponents<T>;
  type: ResourceType;
  tab?: ResourceType;
  showTaskSheet?: boolean;
};

export const TabbedResourceView = <T,>({ Components, type, tab, showTaskSheet = true }: TabbedResourceViewProps<T>) => {
  const navigate = useNavigate();
  const { platformId = '', tab: routeSegment } = useParams();
  const [search, setSearch] = useState('');
  const [searchKey, setSearchKey] = useState(0);
  const clearSearch = () => {
    setSearch('');
    setSearchKey((key) => key + 1);
  };
  const setSelected = useSetSelectedResources(type);

  const tabs = Components.Tabs;
  const header = {
    showSearch: true,
    showAdd: true,
    ...Components.header,
  };

  const [storedTab, setStoredTab] = useLocalStorage(`${type}-active-tab`, tabs[0].label);

  const resourceTab =
    tab && PluralResourceMap[tab]
      ? tabs.find((t) => {
          const plural = PluralResourceMap[tab].toLowerCase();
          return t.label.toLowerCase() === plural || t.slug?.toLowerCase() === plural;
        })
      : undefined;

  const routeTab = tabs.find((item) => item.slug && item.slug.toLowerCase() === routeSegment?.toLowerCase());
  const activeTab = routeTab ?? resourceTab ?? tabs.find((t) => t.label === storedTab) ?? tabs[0];

  useEffect(() => {
    return () => setSelected([]);
  }, [type, setSelected]);

  const basePath = platformId ? `/platforms/${platformId}/${type.toLocaleLowerCase()}` : `/${type.toLowerCase()}`;

  const navigateToTab = (t: (typeof tabs)[number]) => {
    if (!t.slug) return;
    navigate(`${basePath}/${t.slug}`);
  };

  const handleTabChange = (label: string) => {
    setStoredTab(label);
    const t = tabs.find((t) => t.label === label);
    if (t) navigateToTab(t);
  };

  // Header
  const tabHeader = activeTab.Header ?? {};

  const showTopSearch = header.showSearch && !tabHeader.showSearch;

  const showTabSearch = tabHeader.showSearch;
  const showAdd = tabHeader.showAdd ?? header.showAdd;
  const { currentPlatform } = usePlatformContext();
  const addDisabled = !hasCapability(currentPlatform, 'canWrite');

  return (
    <div className="flex-col relative">
      <AppContent className="flex flex-col gap-(--section-gap)">
        <ResourceHeader
          type={type}
          icon={Components.Icon}
          title={header.title}
          subtitle={header.subtitle}
          itemLabel={header.itemLabel}
          variant={header.variant}
          Details={header.Details}
          showSearch={showTopSearch}
          showAdd={header.showAdd}
          showTagFilter={header.showTagFilter}
          showPlatformFilter={header.showPlatformFilter}
          addDisabled={addDisabled}
          addButtonTitle={header.addButtonTitle}
          Extra={header.Extra}
          Actions={header.Actions}
          onSearch={setSearch}
          searchKey={searchKey}
          onAdd={() => navigate('./add')}
        />

        {Components.SubHeader && <Components.SubHeader />}

        <Tabs value={activeTab.label} onValueChange={handleTabChange} className="gap-(--section-gap)">
          <div className={resourceTabBarClassName}>
            {/* Tabs */}
            <TabsList
              aria-label="Resource sections"
              className="h-auto min-w-0 overflow-x-auto border-0"
              indicatorClassName={resourceTabIndicatorClassName}>
              {tabs.map((t) => (
                <TabsTrigger
                  className={resourceTabTriggerClassName}
                  key={t.label}
                  value={t.label}
                  disabled={t.disabled?.(null as any) ?? false}
                  onClick={() => navigateToTab(t)}>
                  {t.Icon && <t.Icon aria-hidden="true" />}
                  {t.Label ? <t.Label /> : t.label}
                </TabsTrigger>
              ))}
            </TabsList>

            {/* Actions */}
            <div className="ml-auto flex min-w-0 flex-wrap items-center justify-end gap-2 px-2 py-1 empty:hidden">
              {showTabSearch && (
                <SearchField
                  key={searchKey}
                  placeholder={tabHeader.searchPlaceholder}
                  onSearch={(q) => {
                    tabHeader.onSearch?.(q);
                    setSearch(q);
                  }}
                />
              )}

              {showAdd && (
                <Button onClick={() => navigate(tabHeader.addButtonUrl ?? './add')} disabled={addDisabled}>
                  <Plus className="h-3 w-3" />
                  {tabHeader.addButtonTitle ?? header.addButtonTitle ?? `Add ${type}`}
                </Button>
              )}

              {tabHeader.Extra && <tabHeader.Extra />}
              {Components.TabActions && <Components.TabActions />}
            </div>
          </div>

          {/* Content */}
          {tabs.map((t) => (
            <TabsContent key={t.label} value={t.label}>
              <PageEmptyStateProvider
                value={resourceEmptyState({
                  label: t.label,
                  Icon: Components.Icon,
                  isFiltered: Boolean(search.trim()),
                  onClearFilters: clearSearch,
                  unfiltered: Components.emptyState,
                  add:
                    (t.Header?.showAdd ?? header.showAdd)
                      ? {
                          title: t.Header?.addButtonTitle ?? header.addButtonTitle ?? `Add ${type}`,
                          disabled: addDisabled,
                          onAdd: () => navigate(t.Header?.addButtonUrl ?? './add'),
                        }
                      : undefined,
                })}>
                <TabContentWrapper key={t.label} tab={t} Components={Components} search={search} />
              </PageEmptyStateProvider>
            </TabsContent>
          ))}
        </Tabs>
      </AppContent>

      {showTaskSheet && <TaskSheet type={type} />}
    </div>
  );
};

type TabContentWrapperProps<T> = {
  tab: TabElement<T>;
  Components: TabbedResourceComponents<T>;
  search: string;
};

const TabContentWrapper = <T,>({ tab, Components, search }: TabContentWrapperProps<T>) => {
  const { items = [], isLoading = false, error, refetch, isFetching } = tab.useData?.() ?? {};
  const filtered = Components.filterItems ? Components.filterItems(items, search) : items;
  const hasItems = Array.isArray(items)
    ? items.length > 0
    : Boolean((items as { items?: unknown[] } | undefined)?.items?.length);
  const showContent = !error || (hasItems && canShowCachedResource(error));
  const GroupActions = tab.GroupActions ?? Components.GroupActions;
  return (
    <TableSelectionScope>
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
        <tab.Content
          items={filtered}
          actions={tab.DropdownActions ?? Components.DropdownActions ?? {}}
          isLoading={isLoading}
          isFiltered={!!search.trim()}
        />
      )}
      {!error && GroupActions && <GroupActions items={items} />}
    </TableSelectionScope>
  );
};
