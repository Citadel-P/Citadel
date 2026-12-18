import { filterByText } from '@/lib/resource-search';
import { AuthorizedPool } from '@/api/generated/api.types';
import { ActionBar } from '@/components/custom/action-bar';
import { CitadelIcons } from '@/lib/icons';
import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { BuildPoolDropdownActions, BuildPoolGroupActions } from './actions';
import { BuildPoolsTable } from './table';
import { useBuildPoolsGroup } from './useBuildPoolsGroup';

export const BuildPoolComponents: RequiredComponents<AuthorizedPool> = {
  Icon: CitadelIcons.BuildAgentPool,
  Content: ({ items, actions, isLoading }) => <BuildPoolsTable items={items} actions={actions} isLoading={isLoading} />,
  header: {
    joined: true,
    title: 'Build Pools',
    subtitle: 'Configure external builders for Citadel build projects.',
    showSearch: true,
    showAdd: true,
    showTagFilter: true,
    addButtonTitle: 'Add Pool',
  },
  DropdownActions: BuildPoolDropdownActions,
  GroupActions: ({ items }) => (
    <ActionBar type="BuildAgentPool" items={items} actions={Object.values(BuildPoolGroupActions)} />
  ),
  useData(): ResourceDataHookResult<AuthorizedPool> {
    const { pools, isLoading, capabilities, error, refetch, isFetching } = useBuildPoolsGroup();
    return { error, refetch, isFetching, items: pools, isLoading, capabilities };
  },
  filterItems: (items, search) => filterByText(items, search, (item) => [item.name, item.description, item.provider]),
};
