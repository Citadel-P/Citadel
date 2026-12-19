import { filterByNameAndId } from '@/lib/resource-search';
import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { useRegistriesGroup } from './useRegistriesGroup';
import type { AuthorizedRegistryView } from '@/api/generated/api.types';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { RegistryDropdownActions, RegistryGroupActions } from './actions';
import { RegistriesTable } from './table';
import { CitadelIcons } from '@/lib/icons';
import { useResourceTagFilter } from '@/features/tags/components';

const EMPTY_REGISTRIES: never[] = [];

export const RegistryComponents: RequiredComponents = {
  Icon: CitadelIcons.Registry,
  Content: RegistriesTable,
  header: {
    subtitle: 'Connect and configure container image registries.',
    showTagFilter: true,
  },
  DropdownActions: RegistryDropdownActions,
  GroupActions: resourceGroupActions('Registry', RegistryGroupActions),

  useData: function (): ResourceDataHookResult<AuthorizedRegistryView> {
    const { selectedTagNames, filterReady } = useResourceTagFilter();
    const { registries, capabilities, isLoading, error, refetch, isFetching } = useRegistriesGroup(
      selectedTagNames,
      filterReady,
    );
    return {
      error,
      refetch,
      isFetching,
      items: registries ?? EMPTY_REGISTRIES,
      isLoading,
      capabilities,
    };
  },
  filterItems: filterByNameAndId,
};
