import { TableSelectionScope } from '@/components/ui/table-selection';
import { ResourceListContent, useListSearch } from './resource-list';
import { AppContent } from '@/components/custom/app-content';
import { PluralResourceMap, ResourceType } from '@/api/types';
import { SearchField } from '@/components/custom/search-field';
import TaskSheet from '@/components/custom/task-sheet';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useSetSelectedResources } from '@/lib/atoms';
import { useLocalStorage } from '@/lib/hooks';
import {
  resourceTabBarClassName,
  resourceTabIndicatorClassName,
  resourceTabTriggerClassName,
} from '@/components/custom/resource-tabs';
import { useEffect } from 'react';
import { PageEmptyStateProvider } from '@/components/ui/empty-state';
import { ResourceAddButton, resourceEmptyState } from './resource-empty-state';
import { useNavigate, useParams } from 'react-router';
import { ResourceHeader, resourceAddAction } from './resource-header';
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
  const { search, setSearch, searchKey, clearSearch } = useListSearch();
  const setSelected = useSetSelectedResources(type);
  const tabs = Components.Tabs;
  const header = Components.header ?? {};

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

  const handleTabChange = (label: string) => {
    setStoredTab(label);
    const slug = tabs.find((t) => t.label === label)?.slug;
    if (slug) navigate(`${basePath}/${slug}`);
  };

  const tabHeader = activeTab.Header ?? {};

  const { currentPlatform } = usePlatformContext();
  const addDisabled = !hasCapability(currentPlatform, 'canWrite');
  const add = resourceAddAction(type, { ...header, ...tabHeader }, addDisabled, () =>
    navigate(tabHeader.addButtonUrl ?? header.addButtonUrl ?? './add'),
  );

  return (
    <div className="flex-col relative">
      <AppContent className="flex flex-col gap-(--section-gap)">
        <ResourceHeader
          {...header}
          type={type}
          icon={Components.Icon}
          showSearch={header.showSearch !== false && !tabHeader.showSearch}
          add={tabHeader.showAdd ? undefined : add}
          onSearch={setSearch}
          searchKey={searchKey}
        />

        {Components.SubHeader && <Components.SubHeader />}

        <Tabs
          activationMode="manual"
          value={activeTab.label}
          onValueChange={handleTabChange}
          className="gap-(--section-gap)">
          <div className={resourceTabBarClassName}>
            <TabsList
              aria-label="Resource sections"
              className="h-auto min-w-0 overflow-x-auto border-0"
              indicatorClassName={resourceTabIndicatorClassName}>
              {tabs.map((t) => (
                <TabsTrigger
                  className={resourceTabTriggerClassName}
                  key={t.label}
                  value={t.label}
                  disabled={t.disabled?.()}>
                  {t.Icon && <t.Icon aria-hidden="true" />}
                  {t.Label ? <t.Label /> : t.label}
                </TabsTrigger>
              ))}
            </TabsList>

            <div className="ml-auto flex min-w-0 flex-wrap items-center justify-end gap-2 px-2 py-1 empty:hidden">
              {tabHeader.showSearch && (
                <SearchField
                  key={searchKey}
                  placeholder={tabHeader.searchPlaceholder}
                  onSearch={(q) => {
                    tabHeader.onSearch?.(q);
                    setSearch(q);
                  }}
                />
              )}

              {tabHeader.showAdd && add && <ResourceAddButton action={add} />}
              {tabHeader.Extra && <tabHeader.Extra />}
              {Components.TabActions && <Components.TabActions />}
            </div>
          </div>

          {tabs.map((t) => (
            <TabsContent key={t.label} value={t.label}>
              <PageEmptyStateProvider
                value={resourceEmptyState({
                  label: t.label,
                  Icon: Components.Icon,
                  isFiltered: Boolean(search.trim()),
                  onClearFilters: clearSearch,
                  unfiltered: Components.emptyState,
                  add,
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
  const GroupActions = tab.GroupActions ?? Components.GroupActions;
  return (
    <TableSelectionScope>
      <ResourceListContent items={items} error={error} refetch={refetch} isFetching={isFetching}>
        <tab.Content
          items={filtered}
          actions={tab.DropdownActions ?? Components.DropdownActions ?? {}}
          isLoading={isLoading}
          isFiltered={!!search.trim()}
        />
      </ResourceListContent>
      {!error && GroupActions && <GroupActions items={items} />}
    </TableSelectionScope>
  );
};
