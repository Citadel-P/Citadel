import { useLocalStorage } from '@/lib/hooks';
import { TabsContent, TabsList, TabsTrigger } from '../ui/tabs';
import { TabsWithActions as Tabs, TabActionsSlot } from './tab-actions';
import { cn } from '@/lib/utils';
import type { RequiredFormFields, ResourceTabElement } from '@/pages/types';
import { useSegmentTitle } from '@/lib/atoms';
import { ReactNode, useEffect, useMemo } from 'react';
import { useLocation, useNavigate } from 'react-router';

export const resourceTabCardContentClassName = [
  'min-w-0 overflow-hidden rounded-b-lg',
  '[&_[data-slot=log-viewer]]:rounded-none [&_[data-slot=log-viewer]]:border-0',
  '[&_[data-slot=inspection-panel]]:gap-0',
  '[&_[data-slot=inspection-editor]]:rounded-none [&_[data-slot=inspection-editor]]:border-0',
  '[&_[data-slot=detail-section]]:rounded-none [&_[data-slot=detail-section]]:border-x-0 [&_[data-slot=detail-section]]:border-b-0 [&_[data-slot=detail-section]]:shadow-none',
  '[&_[data-slot=stats-panels]]:gap-0',
  '[&_[data-slot=card]]:rounded-none [&_[data-slot=card]]:border-0 [&_[data-slot=card]]:bg-transparent [&_[data-slot=card]]:shadow-none',
  '[&_[data-slot=card]+[data-slot=card]]:border-t-8 [&_[data-slot=card]+[data-slot=card]]:border-sidebar',
].join(' ');

const getTabHash = (label: string) => label.toLowerCase().replace(/\s+/g, '-');

export const resourceTabBarClassName = 'flex min-w-0 flex-wrap items-center gap-x-2 rounded-lg border bg-sidebar';
export const resourceTabTriggerClassName =
  'h-[calc(var(--control-height)+0.5rem)] shrink-0 rounded-none px-2 after:inset-x-2 after:h-0.5 after:rounded-none data-[state=active]:text-primary sm:px-4 sm:text-sm sm:after:inset-x-4';

export const ResourceTabs = <T extends RequiredFormFields>({
  localKey,
  resource,
  tabs,
  metadataChanged,
  actions,
}: {
  localKey: string;
  resource: T;
  tabs: ResourceTabElement<T>[];
  metadataChanged?: boolean;
  actions?: ReactNode;
}) => {
  const [_, setSegmentTitle] = useSegmentTitle();
  const location = useLocation();
  const navigate = useNavigate();
  const firstTabLabel = tabs[0]?.label;

  useEffect(() => {
    if (resource?.name) {
      setSegmentTitle({ action: firstTabLabel, name: resource?.name });
    }
  }, [firstTabLabel, resource?.name, setSegmentTitle]);

  const [activeTab, setActiveTab] = useLocalStorage(localKey, tabs[0]?.label ?? 'default');
  const enabledTabs = useMemo(() => tabs.filter((tab) => !(tab.disabled?.(resource) ?? false)), [tabs, resource]);
  const hashTab = useMemo(() => {
    const hash = (location.hash || window.location.hash).replace(/^#/, '');
    if (!hash) return undefined;

    return tabs.find((tab) => getTabHash(tab.label) === hash && !(tab.disabled?.(resource) ?? false));
  }, [location.hash, resource, tabs]);
  const currentTabEnabled = useMemo(
    () => tabs.some((tab) => tab.label === activeTab && !(tab.disabled?.(resource) ?? false)),
    [activeTab, resource, tabs],
  );
  const effectiveActiveTab = hashTab?.label ?? (currentTabEnabled ? activeTab : (enabledTabs[0]?.label ?? activeTab));

  useEffect(() => {
    if (effectiveActiveTab !== activeTab) {
      setActiveTab(effectiveActiveTab);
    }
  }, [activeTab, effectiveActiveTab, setActiveTab]);

  const handleTabChange = (tab: string) => {
    setActiveTab(tab);
    navigate(`${location.pathname}${location.search}#${getTabHash(tab)}`, { replace: true });
  };

  return (
    <Tabs value={effectiveActiveTab} onValueChange={handleTabChange}>
      <div className={cn(resourceTabBarClassName, 'sticky top-0 z-30')}>
        <TabsList
          aria-label="Resource sections"
          className="h-auto min-w-0 flex-auto gap-0 overflow-x-auto border-0 sm:gap-1">
          {tabs.map((tab) => (
            <TabsTrigger
              key={tab.label}
              value={tab.label}
              disabled={tab.disabled?.(resource) ?? false}
              className={resourceTabTriggerClassName}>
              {tab.Icon && <tab.Icon aria-hidden="true" />}
              {tab.label}
            </TabsTrigger>
          ))}
        </TabsList>
        <TabActionsSlot className={actions ? undefined : 'pr-2'} />
        {actions && <div className="ml-auto flex shrink-0 items-center py-1 sm:border-l sm:pl-3">{actions}</div>}
      </div>

      {tabs
        .filter((tab) => !(tab.disabled?.(resource) ?? false))
        .map((tab) => (
          <TabsContent key={tab.label} value={tab.label} className="scrollbar-transparent-track mt-3 min-w-0">
            <tab.Content resource={resource} metadataChanged={metadataChanged} />
          </TabsContent>
        ))}
    </Tabs>
  );
};
