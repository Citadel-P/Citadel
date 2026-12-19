import { filterByNameAndId } from '@/lib/resource-search';
import { RegularResourceComponents } from '@/pages/types';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { FileCode2 } from 'lucide-react';
import { useConfigsGroup } from './hooks/useConfigsGroup';
import { ConfigsTable } from './table';
import { ConfigDropdownActions, ConfigGroupActions } from './actions';

export const ConfigComponents: RegularResourceComponents = {
  emptyState: { title: 'No configs found', description: 'The Swarm manager returned no configs.' },
  Icon: FileCode2,
  header: {
    title: 'Configs',
    subtitle: 'Swarm config metadata and service references.',
  },
  Content: ConfigsTable,
  DropdownActions: ConfigDropdownActions,
  GroupActions: resourceGroupActions('Config', ConfigGroupActions),
  useData: useConfigsGroup,
  filterItems: (items, search) => filterByNameAndId(items, search.trim()),
};
