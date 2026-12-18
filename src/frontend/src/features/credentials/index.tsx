import { RegularResourceComponents, ResourceDataHookResult } from '@/pages/types';
import { useCredentialsGroup } from './useCredentialsGroup';
import type { AuthorizedCredentialView } from '@/api/generated/api.types';
import { ActionBar } from '@/components/custom/action-bar';
import { CredentialDropdownActions, CredentialGroupActions } from './actions';
import { CredentialFilters, useCredentialFilters } from './filters';
import { methodLabels, usageLabel } from './methods';
import { CredentialsTable } from './table';
import { CitadelIcons } from '@/lib/icons';
import { useResourceTagFilter } from '@/features/tags/components';

const EMPTY_CREDENTIALS: never[] = [];

export const CredentialComponents: RegularResourceComponents<AuthorizedCredentialView> = {
  Icon: CitadelIcons.Credential,
  Content: ({ items, actions, isLoading }) => {
    return <CredentialsTable items={items} actions={actions} isLoading={isLoading} />;
  },
  header: {
    joined: true,
    subtitle: 'Manage reusable logins for Git repositories and container registries.',
    showSearch: true,
    showAdd: true,
    showTagFilter: true,
    Filters: CredentialFilters,
    activeFilterParams: ['usage', 'method'],
  },
  emptyState: { description: 'Add a login to reuse it across Git repositories or container registries.' },
  DropdownActions: CredentialDropdownActions,
  GroupActions: ({ items }) => {
    return <ActionBar type="Credential" items={items} actions={Object.values(CredentialGroupActions)} />;
  },

  useData: function (): ResourceDataHookResult<AuthorizedCredentialView> {
    const { selectedTagNames, filterReady } = useResourceTagFilter();
    const { credentials, capabilities, isLoading, error, refetch, isFetching } = useCredentialsGroup(
      selectedTagNames,
      filterReady,
    );
    return {
      error,
      refetch,
      isFetching,
      items: useCredentialFilters(credentials ?? EMPTY_CREDENTIALS),
      total: credentials?.length,
      isLoading,
      capabilities,
    };
  },
  filterItems: (items, search) => {
    if (!search.trim()) return items;
    const term = search.trim().toLowerCase();
    return items.filter((item) =>
      [item.name, item.destination, usageLabel(item.usage), methodLabels[item.method], item.id].some((value) =>
        value.toLowerCase().includes(term),
      ),
    );
  },
};
