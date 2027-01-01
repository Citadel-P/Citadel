import { canManageAlertEvents } from '@/lib/resource-capabilities';
import { useRead } from '@/lib/hooks';
import { filterByText } from '@/lib/resource-search';
import { SwitchFilter } from '@/features/tags/components';
import { SquareStack } from 'lucide-react';
import { useMemo } from 'react';
import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { AlertEventDropdownActions, AlertEventGroupActions } from './actions';
import { AlertEventsTable } from './table';
import { useAlertEventsList } from './hooks/useAlertEventsList';
import { AlertResourceType, AlertType, LookupResourceType } from '@/api/generated/api.types';
import { useAlertEventQuery } from '@/lib/atoms';
import { FilterBar, filterFieldClassName, ResourceSelectorField, SelectField } from '@/components/custom/common';
import { CitadelIcons } from '@/lib/icons';
import { formatActivityEvent } from '@/lib/utils';

const EMPTY_ALERT_EVENTS: never[] = [];

export const AlertEventComponents: RequiredComponents = {
  Icon: CitadelIcons.Alert,
  header: {
    title: 'Alerts',
    subtitle: 'View past alerts and track their status and resolution.',
    showSearch: false,
    showAdd: false,
    activeFilterParams: ['resourceType', 'alertType', 'resourceId', 'unresolvedOnly'],
    Filters: SearchSection,
  },
  Content: ({ actions }) => <AlertEventsContent actions={actions as any} />,
  DropdownActions: AlertEventDropdownActions,
  GroupActions: resourceGroupActions('Alert', AlertEventGroupActions),

  useData: function (): ResourceDataHookResult<any> {
    const { pagedAlertEvents, isLoading, error, refetch, isFetching } = useAlertEventsList();
    return {
      error,
      refetch,
      isFetching,
      items: pagedAlertEvents?.items ?? EMPTY_ALERT_EVENTS,
      isLoading,
      capabilities: undefined,
    };
  },
  filterItems: (items, search) =>
    filterByText(items, search, (item) => [item.name, item.message, item.type, item.resourcePath, item.id]),
};

function AlertEventsContent({ actions }: { actions: RequiredComponents['DropdownActions'] }) {
  const { pagedAlertEvents, isLoading } = useAlertEventsList();

  const profile = useRead('getCurrentProfile');
  const canManage = canManageAlertEvents(profile.data?.data.authorization);
  return (
    <AlertEventsTable
      canManage={canManage}
      pagedResult={pagedAlertEvents as any}
      actions={actions as any}
      isLoading={isLoading}
    />
  );
}

const resourceOptions = Object.values(AlertResourceType).map((value) => ({
  value,
  label: value,
  icon: CitadelIcons[value],
}));

function SearchSection() {
  const [query, setQuery] = useAlertEventQuery();

  const alertTypeOptions = useMemo(() => {
    const all = Object.values(AlertType);
    if (query.resourceType === 'All') return all;
    const resource = query.resourceType;
    return all.filter((type) =>
      type.startsWith('Workflow')
        ? [
            AlertResourceType.Workflow,
            AlertResourceType.Stack,
            AlertResourceType.Script,
            AlertResourceType.Deployment,
          ].includes(resource)
        : getAlertTypeResourceType(type) === resource,
    );
  }, [query.resourceType]);

  const handleResourceTypeChange = (value: string) => {
    setQuery({
      resourceType: value as AlertResourceType | 'All',
      resourceId: undefined,
      alertType: 'All',
      page: 1,
    });
  };

  const handleAlertTypeChange = (value: string) => {
    setQuery({
      alertType: value as AlertType | 'All',
      page: 1,
    });
  };

  const handleResourceChange = (value: { id: string; name: string } | undefined) => {
    setQuery({
      resourceId: value?.id,
      page: 1,
    });
  };

  const handleUnresolvedOnlyChange = (checked: boolean | string) => {
    setQuery({
      unresolvedOnly: checked === true,
      page: 1,
    });
  };

  return (
    <FilterBar>
      <SwitchFilter
        id="unresolvedOnly"
        label="Unresolved only"
        checked={query.unresolvedOnly ?? false}
        onCheckedChange={handleUnresolvedOnlyChange}
        className="w-full sm:w-auto"
      />
      <SelectField
        value={query.resourceType}
        options={resourceOptions}
        onChange={handleResourceTypeChange}
        placeholder="All Resources"
        allLabel="All Resources"
        allIcon={SquareStack}
        className={filterFieldClassName}
      />
      {query.resourceType !== 'All' &&
        query.resourceType !== AlertResourceType.Workflow &&
        query.resourceType !== AlertResourceType.Webhook &&
        query.resourceType !== AlertResourceType.Updates &&
        query.resourceType !== AlertResourceType.License && (
          <ResourceSelectorField
            sourceType={LookupResourceType.Alert}
            targetType={LookupResourceType[query.resourceType]}
            onSelect={handleResourceChange as any}
            selected={query.resourceId}
            placeholder={`Select ${query.resourceType}`}
            className={filterFieldClassName}
          />
        )}
      <SelectField
        value={query.alertType}
        options={alertTypeOptions.map((value) => ({ value, label: formatActivityEvent(value) }))}
        onChange={handleAlertTypeChange}
        placeholder="All Alerts"
        allLabel="All Alerts"
        className={filterFieldClassName}
      />
    </FilterBar>
  );
}

function getAlertTypeResourceType(type: AlertType): AlertResourceType {
  if (type === AlertType.CoreUpdateAvailable || type === AlertType.AgentUpdatesAvailable)
    return AlertResourceType.Updates;
  if (type.startsWith('Script')) return AlertResourceType.Script;
  if (type.startsWith('Webhook')) return AlertResourceType.Webhook;
  if (type.startsWith('License')) return AlertResourceType.License;
  if (type.startsWith('Backup')) return AlertResourceType.BackupPolicy;
  if (type.startsWith('Build')) return AlertResourceType.Build;
  if (type.startsWith('Deployment')) return AlertResourceType.Deployment;
  if (type.startsWith('SwarmService')) return AlertResourceType.SwarmService;
  if (type.startsWith('Stack')) return AlertResourceType.Stack;
  return AlertResourceType.Platform;
}
