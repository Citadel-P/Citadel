import { useMemo } from 'react';
import { sortByName } from '@/lib/utils';
import { Network } from 'lucide-react';
import { NetworkViews } from './views';
import { NetworkColumnsButton } from './table-columns';
import { RequiredComponents, RequiredFormComponents, ResourceDataHookResult } from '@/pages/types';
import { NetworkDropdownActions, NetworkGroupActions } from './actions';
import { ActionBar } from '@/components/custom/action-bar';
import NetworkForm from './form';
import { useNetworksGroup } from './hooks/useNetworksGroup';
import { networkFilterParams, NetworkFilters, useNetworkFilters } from './filters';
import { filterNetworks } from './network-presentation';

const EMPTY_NETWORKS: never[] = [];

export const NetworkComponents: RequiredComponents = {
  Icon: Network,
  Content: ({ items, actions, isLoading }) => {
    return <NetworkViews items={items} actions={actions} isLoading={isLoading} />;
  },
  DropdownActions: NetworkDropdownActions,
  GroupActions: ({ items }) => <ActionBar type="Network" items={items} actions={Object.values(NetworkGroupActions)} />,
  useData: function (platformId: string): ResourceDataHookResult<any> {
    const { networks, isLoading, capabilities, error, refetch, isFetching } = useNetworksGroup(platformId);
    const sorted = useMemo(() => sortByName(networks?.networks ?? EMPTY_NETWORKS), [networks?.networks]);
    const items = useNetworkFilters(sorted);
    return { error, refetch, isFetching, items, isLoading, capabilities };
  },
  header: {
    joined: true,
    subtitle: 'Docker networks on this platform and the containers connected to them.',
    showSearch: true,
    showAdd: true,
    activeFilterParams: networkFilterParams,
    Filters: NetworkFilters,
    Extra: NetworkColumnsButton,
  },
  filterItems: filterNetworks,
};

export const NetworkFormComponents: RequiredFormComponents = {
  AddForm: {
    Content: () => <NetworkForm mode="add" />,
  },
  EditForm: undefined,
};
