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
].join(' ');

const getTabHash = (label: string) => label.toLowerCase().replace(/\s+/g, '-');

export const resourceTabBarClassName = 'flex min-w-0 flex-wrap items-center gap-x-2 rounded-lg border bg-sidebar';
export const resourceTabTriggerClassName =
  'h-[calc(var(--control-height)+0.5rem)] shrink-0 rounded-none px-2 max-md:gap-1.5 max-md:[&>svg:first-child]:hidden md:px-4';
export const resourceTabIndicatorClassName = 'rounded-none';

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
  const visibleTabs = useMemo(() => tabs.filter((tab) => !tab.hidden?.(resource)), [tabs, resource]);
  const enabledTabs = useMemo(() => visibleTabs.filter((tab) => !tab.disabled?.(resource)), [visibleTabs, resource]);
  const routeTab = enabledTabs.find((tab) => tab.route?.matches?.(location.pathname, resource));
  const hashTab = useMemo(() => {
    const hash = (location.hash || window.location.hash).replace(/^#/, '');
    if (!hash) return undefined;

    return enabledTabs.find((tab) => getTabHash(tab.label) === hash || tab.alternateHashes?.includes(hash));
  }, [location.hash, enabledTabs]);
  const storedTab = enabledTabs.find((tab) => tab.label === activeTab && !tab.route?.matches);
  const effectiveTab = routeTab ?? hashTab ?? storedTab ?? enabledTabs[0];
  const effectiveActiveTab = effectiveTab?.label ?? activeTab;

  useEffect(() => {
    if (!effectiveTab?.route?.matches && effectiveActiveTab !== activeTab) {
      setActiveTab(effectiveActiveTab);
    }
  }, [activeTab, effectiveActiveTab, effectiveTab, setActiveTab]);

  const handleTabChange = (tab: string) => {
    const route = enabledTabs.find((item) => item.label === tab)?.route;
    // A navigation guard may decline this change. Persist only the accepted tab in the effect above.
    const href = route?.href(resource);
    if (href && !href.startsWith(`${location.pathname}#`)) {
      navigate(href);
      return;
    }
    navigate(`${location.pathname}${location.search}#${getTabHash(tab)}`, { replace: true });
  };

  return (
    <Tabs
      value={effectiveActiveTab}
      onValueChange={handleTabChange}
      activationMode={visibleTabs.some((tab) => tab.route) ? 'manual' : undefined}>
      <div className={cn(resourceTabBarClassName, 'sticky top-0 z-30')}>
        <TabsList
          aria-label="Resource sections"
          className="h-auto min-w-0 flex-auto gap-0 overflow-x-auto border-0 sm:gap-1"
          indicatorClassName={resourceTabIndicatorClassName}>
          {visibleTabs.map((tab) => (
            <TabsTrigger
              key={tab.label}
              value={tab.label}
              disabled={tab.disabled?.(resource) ?? false}
              className={resourceTabTriggerClassName}>
              {tab.Icon && <tab.Icon aria-hidden="true" />}
              {tab.label}
              {tab.Count && <tab.Count resource={resource} />}
            </TabsTrigger>
          ))}
        </TabsList>
        <TabActionsSlot className={actions ? undefined : 'pr-2'} />
        {actions && <div className="ml-auto flex shrink-0 items-center py-1">{actions}</div>}
      </div>

      {enabledTabs.map((tab) => (
        <TabsContent key={tab.label} value={tab.label} className="scrollbar-transparent-track mt-3 min-w-0">
          <tab.Content resource={resource} metadataChanged={metadataChanged} />
        </TabsContent>
      ))}
    </Tabs>
  );
};
