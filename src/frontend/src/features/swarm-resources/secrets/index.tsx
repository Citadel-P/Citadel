import { filterByNameAndId } from '@/lib/resource-search';
import { RegularResourceComponents } from '@/pages/types';
import { ActionBar } from '@/components/custom/action-bar';
import { KeyRound } from 'lucide-react';
import { useSecretsGroup } from './hooks/useSecretsGroup';
import { SecretsTable } from './table';
import { SecretDropdownActions, SecretGroupActions } from './actions';

export const SecretComponents: RegularResourceComponents = {
  emptyState: { title: 'No secrets found', description: 'The Swarm manager returned no secrets.' },
  Icon: KeyRound,
  header: {
    joined: true,
    title: 'Secrets',
    subtitle: 'Secret metadata only. Citadel never reads or returns secret data.',
    showAdd: true,
    showSearch: true,
  },
  Content: ({ items, actions, isLoading }) => <SecretsTable items={items} actions={actions} isLoading={isLoading} />,
  DropdownActions: SecretDropdownActions,
  GroupActions: ({ items }) => <ActionBar type="Secret" items={items} actions={Object.values(SecretGroupActions)} />,
  useData: useSecretsGroup,
  filterItems: (items, search) => filterByNameAndId(items, search.trim()),
};
