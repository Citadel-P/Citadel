import { filterByNameAndId } from '@/lib/resource-search';
import { RegularResourceComponents } from '@/pages/types';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { KeyRound } from 'lucide-react';
import { useSecretsGroup } from './hooks/useSecretsGroup';
import { SecretsTable } from './table';
import { SecretDropdownActions, SecretGroupActions } from './actions';

export const SecretComponents: RegularResourceComponents = {
  emptyState: { title: 'No secrets found', description: 'The Swarm manager returned no secrets.' },
  Icon: KeyRound,
  header: {
    title: 'Secrets',
    subtitle: 'Secret metadata only. Citadel never reads or returns secret data.',
  },
  Content: SecretsTable,
  DropdownActions: SecretDropdownActions,
  GroupActions: resourceGroupActions('Secret', SecretGroupActions),
  useData: useSecretsGroup,
  filterItems: (items, search) => filterByNameAndId(items, search.trim()),
};
