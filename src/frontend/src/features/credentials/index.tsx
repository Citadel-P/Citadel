import { filterByText } from '@/lib/resource-search';
import { RegularResourceComponents, ResourceDataHookResult } from '@/pages/types';
import { useCredentialsGroup } from './useCredentialsGroup';
import type { AuthorizedCredentialView } from '@/api/generated/api.types';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { CredentialDropdownActions, CredentialGroupActions } from './actions';
import { CredentialFilters, useCredentialFilters } from './filters';
import { methodLabels, usageLabel } from './methods';
import { CredentialsTable } from './table';
import { CitadelIcons } from '@/lib/icons';
import { useResourceTagFilter } from '@/features/tags/components';

const EMPTY_CREDENTIALS: never[] = [];

export const CredentialComponents: RegularResourceComponents<AuthorizedCredentialView> = {
  Icon: CitadelIcons.Credential,
  Content: CredentialsTable,
  header: {
    subtitle: 'Manage reusable logins for Git repositories, container registries and secret providers.',
    showTagFilter: true,
    Filters: CredentialFilters,
    activeFilterParams: ['usage', 'method'],
  },
  emptyState: {
    description: 'Add a login to reuse it across Git repositories, container registries or secret providers.',
  },
  DropdownActions: CredentialDropdownActions,
  GroupActions: resourceGroupActions('Credential', CredentialGroupActions),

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
  filterItems: (items, search) =>
    filterByText(items, search.trim(), (item) => [
      item.name,
      item.destination,
      usageLabel(item.usage),
      methodLabels[item.method],
      item.id,
    ]),
};
