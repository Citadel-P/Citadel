import { useLocalStorage, useStickySentinel } from '@/lib/hooks';
import { TabsContent, TabsList, TabsTrigger } from '../ui/tabs';
import { TabsWithActions as Tabs, TabActionsSlot } from './tab-actions';
import { cn } from '@/lib/utils';
import type { RequiredFormFields, ResourceTabElement, ResourceTabsVariant } from '@/pages/types';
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

const tabBarStyles: Record<ResourceTabsVariant, string> = {
  bar: 'rounded-lg border bg-card',
  card: 'rounded-t-lg border-b bg-sidebar',
  underline: 'flex-wrap gap-y-0 rounded-lg border bg-sidebar',
};

export const ResourceTabs = <T extends RequiredFormFields>({
  localKey,
  resource,
  tabs,
  metadataChanged,
  actions,
  variant = 'bar',
}: {
  localKey: string;
  resource: T;
  tabs: ResourceTabElement<T>[];
  metadataChanged?: boolean;
  actions?: ReactNode;
  variant?: ResourceTabsVariant;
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
  const { sentinelRef, isStuck } = useStickySentinel();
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
    <Tabs
      value={effectiveActiveTab}
      onValueChange={handleTabChange}
      className={cn(variant === 'card' && 'scrollbar-transparent-track mt-2 gap-0 rounded-lg border bg-sidebar')}>
      <div ref={sentinelRef} aria-hidden className="-mb-2 h-px" />
      <div
        className={cn(
          'sticky top-0 right-0 left-0 z-30 flex min-w-0 items-center gap-2 overflow-hidden transition-shadow duration-200',
          tabBarStyles[variant],
          isStuck && variant !== 'card' && 'shadow-sm',
        )}>
        <TabsList
          aria-label="Resource sections"
          className={cn(
            'h-auto min-w-0 overflow-x-auto border-0',
            variant === 'underline' ? 'flex-auto gap-0 sm:gap-1' : 'flex-1 gap-1',
          )}>
          {tabs.map((tab) => (
            <TabsTrigger
              key={tab.label}
              value={tab.label}
              disabled={tab.disabled?.(resource) ?? false}
              className={cn(
                'h-[calc(var(--control-height)+0.5rem)] shrink-0 rounded-none after:inset-x-3 after:h-0.5 after:rounded-none',
                variant === 'underline'
                  ? 'px-2 after:inset-x-2 sm:px-4 sm:text-sm sm:after:inset-x-4'
                  : 'px-4',
                variant !== 'bar' && 'data-[state=active]:text-primary',
                variant === 'bar' && 'data-[state=active]:bg-primary/10 data-[state=active]:hover:bg-primary/10',
              )}>
              {tab.Label ? <tab.Label /> : tab.label}
            </TabsTrigger>
          ))}
        </TabsList>
        <TabActionsSlot className={actions ? undefined : 'pr-2'} />
        {actions && (
          <div
            className={cn(
              'flex shrink-0 items-center',
              variant === 'underline' ? 'ml-auto py-1 sm:border-l sm:pl-3' : 'pr-2',
            )}>
            {actions}
          </div>
        )}
      </div>

      {tabs
        .filter((tab) => !(tab.disabled?.(resource) ?? false))
        .map((tab) => (
          <TabsContent
            key={tab.label}
            value={tab.label}
            className={variant === 'card' ? resourceTabCardContentClassName : 'mt-3'}>
            <tab.Content resource={resource} metadataChanged={metadataChanged} />
          </TabsContent>
        ))}
    </Tabs>
  );
};
