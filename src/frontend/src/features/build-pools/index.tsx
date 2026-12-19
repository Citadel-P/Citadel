import { filterByText } from '@/lib/resource-search';
import { AuthorizedPool } from '@/api/generated/api.types';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { CitadelIcons } from '@/lib/icons';
import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { BuildPoolDropdownActions, BuildPoolGroupActions } from './actions';
import { BuildPoolsTable } from './table';
import { useBuildPoolsGroup } from './useBuildPoolsGroup';

export const BuildPoolComponents: RequiredComponents<AuthorizedPool> = {
  Icon: CitadelIcons.BuildAgentPool,
  Content: BuildPoolsTable,
  header: {
    title: 'Build Pools',
    subtitle: 'Configure external builders for Citadel build projects.',
    showTagFilter: true,
    addButtonTitle: 'Add Pool',
  },
  DropdownActions: BuildPoolDropdownActions,
  GroupActions: resourceGroupActions('BuildAgentPool', BuildPoolGroupActions),
  useData(): ResourceDataHookResult<AuthorizedPool> {
    const { pools, isLoading, capabilities, error, refetch, isFetching } = useBuildPoolsGroup();
    return { error, refetch, isFetching, items: pools, isLoading, capabilities };
  },
  filterItems: (items, search) => filterByText(items, search, (item) => [item.name, item.description, item.provider]),
};
