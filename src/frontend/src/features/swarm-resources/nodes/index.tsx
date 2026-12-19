import { filterByText } from '@/lib/resource-search';
import { RegularResourceComponents } from '@/pages/types';
import { CitadelIcons } from '@/lib/icons';
import { SwarmNodeListView, useNodesGroup } from './hooks/useNodesGroup';
import { NodesTable } from './table';
import { NodeEditDropdownAction } from './node-edit-dialog';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { NodeGroupActions } from './actions';

export const NodeComponents: RegularResourceComponents<SwarmNodeListView> = {
  emptyState: { title: 'No nodes found', description: 'The Swarm manager returned no nodes.' },
  Icon: CitadelIcons.Node,
  header: {
    title: 'Nodes',
    subtitle: 'Docker Swarm node inventory and task placement.',
    showAdd: false,
  },
  Content: NodesTable,
  DropdownActions: { edit: NodeEditDropdownAction },
  GroupActions: resourceGroupActions('Node', NodeGroupActions),
  useData: (platformId) => {
    const { items, isLoading, error, refetch, isFetching } = useNodesGroup(platformId);
    return { error, refetch, isFetching, items, isLoading, capabilities: undefined };
  },
  filterItems: (items, search) => filterByText(items, search.trim(), (item) => [item.hostname, item.id, item.address]),
};
