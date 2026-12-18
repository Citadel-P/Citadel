import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { useCredentialsGroup } from './useCredentialsGroup';
import type { AuthorizedCredentialView } from '@/api/generated/api.types';
import { ActionBar } from '@/components/custom/action-bar';
import { CredentialDropdownActions, CredentialGroupActions } from './actions';
import { CredentialsTable } from './table';
import { CitadelIcons } from '@/lib/icons';
import { useResourceTagFilter } from '@/features/tags/components';

const EMPTY_CREDENTIALS: never[] = [];

export const CredentialComponents: RequiredComponents = {
  Icon: CitadelIcons.Credential,
  Content: ({ items, actions, isLoading }) => {
    return <CredentialsTable items={items} actions={actions} isLoading={isLoading} />;
  },
  header: {
    joined: true,
    subtitle: 'Manage reusable logins for Git and container registries.',
    showSearch: true,
    showAdd: true,
    addButtonTitle: 'Create Credential',
    showTagFilter: true,
  },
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
      items: credentials ?? EMPTY_CREDENTIALS,
      isLoading,
      capabilities,
    };
  },
  filterItems: (items, search) => {
    if (!search.trim()) return items;
    const s = search.toLowerCase();
    return items.filter(
      (v) =>
        v.destination?.toLowerCase().includes(s) ||
        v.name?.toLowerCase().includes(s) ||
        v.id?.toLowerCase().includes(s) ||
        v.id?.substring(0, 12).toLowerCase().includes(s),
    );
  },
};
