import { TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { TabActionsSlot, TabsWithActions as Tabs } from '@/components/custom/tab-actions';
import { ResourceListContent } from '@/pages/resource-list';
import { HistoryFilters, OperationTable, operationTypes, type HistoryScope } from './operations';
import { Activity, MoveUpRight, SquareStack } from 'lucide-react';
import { useMemo, useState } from 'react';
import { RequiredComponents } from '@/pages/types';
import { useActivitiesGroup, useScopedActivitiesGroup } from './hooks/useActivitiesGroup';
import { ActivitiesTable, ScopedActivitiesTable } from './table';
import { ActivityEventType, ActivityResourceType, LookupResourceType } from '@/api/generated/api.types';
import { type ActivityQueryState, ActivityFiltersState, useActivityQuery } from '@/lib/atoms';
import { filterFieldClassName, ResourceSelectorField, SelectField } from '@/components/custom/common';
import { Link, useLocation, useNavigate, useSearchParams } from 'react-router';
import { CitadelIcons, HistoryIcon, OperationsIcon } from '@/lib/icons';
import { formatActivityEvent, humanizeResourceLabel } from '@/lib/utils';
import { useRead, useLocalStorage } from '@/lib/hooks';

const activityEventPrefixes = {
  [ActivityResourceType.Deployment]: 'Deployment',
  [ActivityResourceType.Binding]: 'Binding',
  [ActivityResourceType.Credential]: 'Credential',
  [ActivityResourceType.Registry]: 'Registry',
  [ActivityResourceType.Platform]: 'Platform',
  [ActivityResourceType.Stack]: 'Stack',
  [ActivityResourceType.Workflow]: 'Workflow',
  [ActivityResourceType.Dashboard]: 'Dashboard',
  [ActivityResourceType.AlertRule]: 'AlertRule',
  [ActivityResourceType.GitRepository]: 'GitRepo',
  [ActivityResourceType.OidcProvider]: 'OidcProvider',
  [ActivityResourceType.Script]: 'Script',
  [ActivityResourceType.User]: 'User',
  [ActivityResourceType.Team]: 'Team',
  [ActivityResourceType.Role]: 'Role',
  [ActivityResourceType.License]: 'License',
  [ActivityResourceType.Updates]: 'Update',
  [ActivityResourceType.Instance]: 'Instance',
  [ActivityResourceType.Volume]: 'Volume',
  [ActivityResourceType.Build]: 'Build',
  [ActivityResourceType.BuildAgentPool]: 'BuildAgentPool',
  [ActivityResourceType.BackupPolicy]: 'Backup',
  [ActivityResourceType.SwarmService]: 'SwarmService',
  [ActivityResourceType.ServiceAccount]: 'ServiceAccount',
} satisfies Record<ActivityResourceType, string>;

const activityResourceLabels: Partial<Record<ActivityResourceType, string>> = {
  [ActivityResourceType.BuildAgentPool]: 'Build Agent Pool',
  [ActivityResourceType.BackupPolicy]: 'Backup Policy',
  [ActivityResourceType.ServiceAccount]: 'Service Account',
};

const activityLookupTargets = {
  [ActivityResourceType.Deployment]: LookupResourceType.Deployment,
  [ActivityResourceType.Binding]: undefined,
  [ActivityResourceType.Credential]: LookupResourceType.Credential,
  [ActivityResourceType.Registry]: LookupResourceType.Registry,
  [ActivityResourceType.Platform]: LookupResourceType.Platform,
  [ActivityResourceType.Stack]: LookupResourceType.Stack,
  [ActivityResourceType.AlertRule]: LookupResourceType.Alert,
  [ActivityResourceType.GitRepository]: LookupResourceType.GitRepository,
  [ActivityResourceType.OidcProvider]: LookupResourceType.OidcProvider,
  [ActivityResourceType.Script]: LookupResourceType.Script,
  [ActivityResourceType.User]: LookupResourceType.User,
  [ActivityResourceType.Team]: LookupResourceType.Team,
  [ActivityResourceType.Role]: LookupResourceType.Role,
  [ActivityResourceType.License]: LookupResourceType.License,
  [ActivityResourceType.Updates]: undefined,
  [ActivityResourceType.Instance]: undefined,
  [ActivityResourceType.Workflow]: undefined,
  [ActivityResourceType.Dashboard]: undefined,
  [ActivityResourceType.Volume]: LookupResourceType.Platform,
  [ActivityResourceType.Build]: LookupResourceType.Build,
  [ActivityResourceType.BuildAgentPool]: LookupResourceType.BuildAgentPool,
  [ActivityResourceType.BackupPolicy]: LookupResourceType.BackupPolicy,
  [ActivityResourceType.SwarmService]: LookupResourceType.SwarmService,
  [ActivityResourceType.ServiceAccount]: LookupResourceType.ServiceAccount,
} satisfies Record<ActivityResourceType, LookupResourceType | undefined>;

const administratorActivityResourceTypes = new Set<ActivityResourceType>([
  ActivityResourceType.OidcProvider,
  ActivityResourceType.User,
  ActivityResourceType.Team,
  ActivityResourceType.Role,
  ActivityResourceType.License,
  ActivityResourceType.Updates,
  ActivityResourceType.Instance,
  ActivityResourceType.ServiceAccount,
]);

export const getActivityResourceOptions = (isAdministrator: boolean) =>
  Object.values(ActivityResourceType)
    .filter((type) => isAdministrator || !administratorActivityResourceTypes.has(type))
    .map((type) => ({
      value: type,
      label: activityResourceLabels[type] ?? humanizeResourceLabel(type),
      icon: CitadelIcons[type],
    }));

export const ActivityComponents: RequiredComponents = {
  Icon: HistoryIcon,
  Content: () => <HistoryTabs />,
  header: {
    title: 'History',
    itemLabel: 'Activities',
    joined: false,
    showSearch: false,
    showAdd: false,
    subtitle: 'Review resource changes and follow operation progress and results.',
    activeFilterParams: ['resourceType', 'resourceId', 'eventType'],
  },
};

function GlobalActivities() {
  const { pagedActivities, isLoading, error, refetch, isFetching } = useActivitiesGroup();
  return (
    <div className="flex flex-col gap-3">
      <SearchSection />
      <ResourceListContent items={pagedActivities?.items} error={error} refetch={refetch} isFetching={isFetching}>
        <ActivitiesTable pagedResult={pagedActivities} isLoading={isLoading} displayTarget displayPagging />
      </ResourceListContent>
    </div>
  );
}

export function ResourceActivities({ resourceType, resourceId }: HistoryScope) {
  const [query, setQuery] = useState<ActivityQueryState>({
    resourceType,
    resourceId,
    page: 1,
    pageSize: 25,
    eventType: 'All',
  });
  const { pagedActivities, isLoading, error, refetch, isFetching } = useScopedActivitiesGroup(query);
  return (
    <ResourceListContent items={pagedActivities?.items} error={error} refetch={refetch} isFetching={isFetching}>
      <ScopedActivitiesTable
        pagedResult={pagedActivities}
        isLoading={isLoading}
        displayPagging
        query={query}
        setQuery={(patch) => setQuery((prev) => ({ ...prev, ...patch }))}
      />
    </ResourceListContent>
  );
}

export function HistoryTabs({ scope }: { scope?: HistoryScope }) {
  const [params] = useSearchParams();
  const navigate = useNavigate();
  const { hash } = useLocation();
  const [saved, remember] = useLocalStorage('workload-history-view', 'operations');
  const requested = scope
    ? ['#activities', '#activity'].includes(hash)
      ? 'activities'
      : (params.get('history') ?? saved)
    : params.get('view');
  const view = requested === 'operations' ? 'operations' : 'activities';
  const change = (next: string) => {
    const query = new URLSearchParams(params);
    if (scope) {
      remember(next);
      query.set('history', next);
      navigate({ search: query.toString(), hash: '#history' }, { replace: true });
    } else {
      for (const field of ['page', 'eventType', 'kind', 'status', 'platformId', 'range', 'operation', 'since', 'until'])
        query.delete(field);
      if (next === 'operations') {
        query.set('view', next);
        if (!operationTypes.some((type) => type === query.get('resourceType'))) {
          query.delete('resourceType');
          query.delete('resourceId');
        }
      } else query.delete('view');
      navigate({ search: query.toString() });
    }
  };
  const global = scope && new URLSearchParams({ ...scope, view });
  return (
    <Tabs value={view} onValueChange={change} activationMode="manual" className="gap-3">
      <div
        role="group"
        aria-label="History toolbar"
        className="@container/history flex min-w-0 flex-wrap items-center gap-2">
        <TabsList
          aria-label="History views"
          className="h-(--control-height) mr-auto shrink-0 gap-0.5 rounded-lg border-0 bg-secondary/60 p-0.5"
          indicatorClassName="hidden">
          {(['activities', 'operations'] as const).map((key) => (
            <TabsTrigger
              key={key}
              value={key}
              className="h-full gap-1.5 rounded-md px-2.5 text-foreground/80 hover:text-foreground focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/50 data-[state=active]:bg-background data-[state=active]:font-normal data-[state=active]:shadow-sm data-[state=active]:hover:bg-background @max-[24rem]/history:px-2 @max-[24rem]/history:text-xs @max-[24rem]/history:[&>svg]:hidden">
              {key === 'activities' ? (
                <>
                  <Activity />
                  Activities
                </>
              ) : (
                <>
                  <OperationsIcon />
                  Operations
                </>
              )}
            </TabsTrigger>
          ))}
        </TabsList>
        <TabActionsSlot className="contents" />
        {global && (
          <Link
            className="table-link inline-flex items-center gap-1 text-xs shrink-0 @max-[30rem]/history:p-1.5"
            title="View global history"
            to={'/activities?' + global}>
            <span className="@max-[30rem]/history:sr-only">View global history</span>{' '}
            <MoveUpRight className="size-3.5" />
          </Link>
        )}
      </div>
      <TabsContent value="activities">
        {scope ? <ResourceActivities key={scope.resourceId} {...scope} /> : <GlobalActivities />}
      </TabsContent>
      <TabsContent value="operations">
        <OperationTable key={scope?.resourceId} scope={scope} />
      </TabsContent>
    </Tabs>
  );
}

export function getActivityEventOptions(resourceType: ActivityFiltersState['resourceType']) {
  // Historical exception events remain readable in the audit trail.
  const all = Object.values(ActivityEventType).filter(
    (event) => event !== ActivityEventType.PlatformLimitExceptionChanged,
  );
  const eventPrefix = resourceType === 'All' ? '' : activityEventPrefixes[resourceType];
  const events =
    resourceType === 'All'
      ? all
      : all.filter(
          (e) =>
            (e.startsWith(eventPrefix) ||
              (resourceType === ActivityResourceType.Platform && e.endsWith('SecurityOverridesChanged')) ||
              (resourceType === ActivityResourceType.Updates &&
                (e.startsWith('InstanceUpdate') || e.startsWith('AgentUpdate')))) &&
            (resourceType !== ActivityResourceType.Build || !e.startsWith('BuildAgentPool')) &&
            (resourceType !== ActivityResourceType.Instance || !e.startsWith('InstanceUpdate')),
        );
  return events.flatMap<string | { value: string; label: string }>((event) =>
    event === ActivityEventType.BackupRunCompleted
      ? [event, { value: 'BackupRunFailed', label: 'Backup run failed' }]
      : [event],
  );
}

function SearchSection() {
  const [query, setQuery] = useActivityQuery();
  const { data: profileResponse } = useRead('getCurrentProfile');
  const isAdministrator = profileResponse?.data.authorization.isAdministrator === true;

  const resourceOptions = useMemo(() => getActivityResourceOptions(isAdministrator), [isAdministrator]);

  const eventOptions = useMemo(
    () =>
      getActivityEventOptions(query.resourceType).map((event) =>
        typeof event === 'string' ? { value: event, label: formatActivityEvent(event) } : event,
      ),
    [query.resourceType],
  );

  const lookupTarget = query.resourceType === 'All' ? undefined : activityLookupTargets[query.resourceType];
  const handleResourceTypeChange = (value: string) => {
    setQuery({
      ...query,
      resourceType: value as ActivityResourceType | 'All',
      resourceId: undefined,
      eventType: 'All',
      page: 1,
    });
  };

  const handleEventChange = (value: string) => {
    setQuery({
      eventType: value as ActivityFiltersState['eventType'],
      page: 1,
    });
  };

  const handleResourceChange = (value: { id: string; name: string } | undefined) => {
    setQuery({
      resourceId: value?.id,
      page: 1,
    });
  };

  return (
    <HistoryFilters
      count={[query.resourceType !== 'All', query.resourceId, query.eventType !== 'All'].filter(Boolean).length}>
      <SelectField
        aria-label="Resource type"
        value={query.resourceType}
        options={resourceOptions}
        onChange={handleResourceTypeChange}
        placeholder="All Resources"
        allLabel="All Resources"
        allIcon={SquareStack}
        className={filterFieldClassName}
      />
      {lookupTarget && (
        <ResourceSelectorField
          targetType={lookupTarget}
          onSelect={handleResourceChange as any}
          selected={query.resourceId}
          placeholder={
            query.resourceType === ActivityResourceType.Volume
              ? 'Select Platform'
              : 'Select ' + humanizeResourceLabel(query.resourceType)
          }
          className={filterFieldClassName}
        />
      )}
      <SelectField
        aria-label="Event type"
        value={query.eventType}
        options={eventOptions}
        onChange={handleEventChange}
        placeholder="All Events"
        allLabel="All Events"
        className={filterFieldClassName}
      />
    </HistoryFilters>
  );
}

export function ActivitiesTab({
  resourceId,
  resourceType,
}: {
  resourceId: string;
  resourceType: `${ActivityResourceType}`;
}) {
  const { pagedActivities, isLoading } = useActivitiesGroup(resourceId, resourceType, 20);
  const link = useMemo(
    () => `../activities?resourceType=${resourceType}&resourceId=${resourceId}`,
    [resourceId, resourceType],
  );
  return (
    <div className="flex flex-col gap-4">
      <ActivitiesTable pagedResult={pagedActivities as any} isLoading={isLoading} />
      <Link
        to={link}
        className="border border-dashed p-2 rounded-md flex items-center justify-center text-muted-foreground gap-2 cursor-pointer">
        <span>Show All</span>
        <MoveUpRight className="h-3.5 w-3.5" />
      </Link>
    </div>
  );
}
