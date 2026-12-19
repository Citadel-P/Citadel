import { workloadFilters, useWorkloadFilters } from '@/components/custom/workload-list';
import { filterByNameAndId } from '@/lib/resource-search';
import { type DeploymentView } from '@/api/generated/api.types';
import { RegularResourceComponents } from '@/pages/types';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { DeploymentDropdownActions, DeploymentGroupActions } from './actions';
import { DeploymentsTable } from './table';
import { useDeploymentsGroup } from './hooks/useDeploymentsGroup';
import { CitadelIcons } from '@/lib/icons';
import { hasDeploymentUpdateAvailable } from './update-status';

export const DeploymentComponents: RegularResourceComponents<DeploymentView> = {
  Icon: CitadelIcons.Deployment,
  header: {
    subtitle: 'Run and manage containers on your servers.',
    ...workloadFilters('Deployment'),
  },

  Content: DeploymentsTable,
  DropdownActions: DeploymentDropdownActions,
  GroupActions: resourceGroupActions('Deployment', DeploymentGroupActions),

  useData() {
    const { deployments, capabilities, isLoading, error, refetch, isFetching } = useDeploymentsGroup();
    const filters = useWorkloadFilters('Deployment', deployments, hasDeploymentUpdateAvailable);
    return { ...filters, error, refetch, isFetching, isLoading, capabilities };
  },
  filterItems: filterByNameAndId,
};
