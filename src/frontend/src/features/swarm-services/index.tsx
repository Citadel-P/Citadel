import { workloadFilters, useWorkloadFilters } from '@/components/custom/workload-list';
import { filterByText } from '@/lib/resource-search';
import { type ManagedSwarmServiceView } from '@/api/generated/api.types';
import { ActionBar } from '@/components/custom/action-bar';
import { RegularResourceComponents } from '@/pages/types';
import { CitadelIcons } from '@/lib/icons';
import { SwarmServiceDropdownActions, SwarmServiceGroupActions } from './actions';
import { SwarmServicesTable } from './table';
import { useSwarmServicesGroup } from './hooks/useSwarmServicesGroup';

const { duplicate, checkUpdates, ...groupedServiceActions } = SwarmServiceGroupActions;

export const SwarmServiceComponents: RegularResourceComponents<ManagedSwarmServiceView> = {
  Icon: CitadelIcons.SwarmService,
  header: {
    title: 'Swarm Services',
    subtitle: 'Create and manage first-class Docker Swarm Services.',
    ...workloadFilters('SwarmService'),
  },

  Content: SwarmServicesTable,
  DropdownActions: SwarmServiceDropdownActions,
  GroupActions: ({ items }) => (
    <ActionBar
      type="SwarmService"
      items={items}
      actions={Object.values(groupedServiceActions)}
      standaloneActions={[duplicate, checkUpdates]}
    />
  ),
  useData() {
    const { services, capabilities, isLoading, error, refetch, isFetching } = useSwarmServicesGroup();
    const filters = useWorkloadFilters('SwarmService', services);
    return { ...filters, error, refetch, isFetching, isLoading, capabilities };
  },
  filterItems: (items, search) => filterByText(items, search.trim(), (item) => [item.name, item.dockerName, item.id]),
};
