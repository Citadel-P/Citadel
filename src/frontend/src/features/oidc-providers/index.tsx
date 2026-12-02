import { OidcProviderView, ResourceCapabilitiesView } from '@/api/generated/api.types';
import { ActionBar } from '@/components/custom/action-bar';
import { CitadelIcons } from '@/lib/icons';
import { useRead } from '@/lib/hooks';
import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { OidcProviderDropdownActions, OidcProviderGroupActions } from './actions';
import { OidcProvidersTable } from './table';

const EMPTY_CAPABILITIES: ResourceCapabilitiesView = { canRead: true, canWrite: true, canExecute: false };
const EMPTY_OIDC_PROVIDERS: never[] = [];

export const OidcProviderComponents: RequiredComponents<OidcProviderView> = {
  Icon: CitadelIcons.OidcProvider,
  Content: ({ items, actions, isLoading }) => (
    <OidcProvidersTable items={items} actions={actions} isLoading={isLoading} />
  ),
  header: {
    joined: true,
    title: 'OIDC Providers',
    subtitle: 'Manage external OpenID Connect sign-in providers.',
    showSearch: true,
    showAdd: true,
    addButtonTitle: 'Add OIDC Provider',
  },
  DropdownActions: OidcProviderDropdownActions,
  GroupActions: ({ items }) => (
    <ActionBar type="OidcProvider" items={items} actions={Object.values(OidcProviderGroupActions)} />
  ),
  useData(): ResourceDataHookResult<OidcProviderView> {
    const { data, isLoading, error, refetch, isFetching } = useRead('listOidcProviders');
    return {
      error,
      refetch,
      isFetching,
      items: data?.data.providers ?? EMPTY_OIDC_PROVIDERS,
      isLoading,
      capabilities: EMPTY_CAPABILITIES,
    };
  },
  filterItems: (items, search) => {
    if (!search.trim()) return items;
    const s = search.toLowerCase();
    return items.filter(
      (provider) =>
        provider.name.toLowerCase().includes(s) ||
        provider.displayName.toLowerCase().includes(s) ||
        provider.issuer.toLowerCase().includes(s) ||
        provider.clientId.toLowerCase().includes(s),
    );
  },
};
