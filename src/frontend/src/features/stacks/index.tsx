import { ImportFromHost } from './import-from-host';
import { workloadFilters, useWorkloadFilters } from '@/components/custom/workload-list';
import { filterByNameAndId } from '@/lib/resource-search';
import { RegularResourceComponents } from '@/pages/types';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { StackDropdownActions, StackGroupActions } from './actions';
import { StacksTable } from './table';
import { useStacksGroup } from './hooks/useStacksGroup';
import { CitadelIcons } from '@/lib/icons';
import { hasStackUpdateAvailable } from './update-status';
import { type StackView } from '@/api/generated/api.types';

export const StackComponents: RegularResourceComponents<StackView> = {
  Icon: CitadelIcons.Stack,
  header: {
    subtitle: 'Run and manage stacks on your servers.',
    ...workloadFilters('Stack'),
    Actions: ImportFromHost,
  },

  Content: StacksTable,
  DropdownActions: StackDropdownActions,
  GroupActions: resourceGroupActions('Stack', StackGroupActions),

  useData() {
    const { stacks, capabilities, isLoading, error, refetch, isFetching } = useStacksGroup();
    const filters = useWorkloadFilters('Stack', stacks, hasStackUpdateAvailable);
    return { ...filters, error, refetch, isFetching, isLoading, capabilities };
  },
  filterItems: filterByNameAndId,
};
