import { activitiesTab, resourceActions } from '@/components/custom/resource-form-parts';
import { SlidersHorizontal } from 'lucide-react';
import { OidcProviderView, ResourceCapabilitiesView } from '@/api/generated/api.types';
import { StateIndicator } from '@/components/custom/state-indicator';
import { useRead } from '@/lib/hooks';
import { RequiredFormComponents, RequiredFormFields } from '@/pages/types';
import { OidcProviderInfoActions } from '../actions';
import { OidcProviderForm } from './form';

type OidcProviderFormResource = OidcProviderView & RequiredFormFields & { capabilities: ResourceCapabilitiesView };

export const OidcProviderFormComponents: RequiredFormComponents<OidcProviderFormResource> = {
  AddForm: {
    Header: {
      title: 'OIDC Provider',
    },
    Content: () => <OidcProviderForm mode="add" />,
  },
  EditForm: {
    Header: {
      canEditTitle: true,
      canEditDescription: true,
      Indicator: ({ resource }) => (
        <StateIndicator variant="badge" value={Boolean((resource as OidcProviderView).enabled)} enableLabel />
      ),
      PrimaryAction: OidcProviderInfoActions.test,
      ActionButtons: resourceActions(OidcProviderInfoActions, ['edit']),
    },
    Tabs: [
      {
        label: 'Config',
        Icon: SlidersHorizontal,
        Content: ({ resource }) => <OidcProviderForm mode="edit" resource={resource as OidcProviderFormResource} />,
      },
      activitiesTab('OidcProvider'),
    ],
    useData(id: string) {
      const { data, isLoading, error, refetch, isFetching } = useRead('getOidcProvider', { id });
      return {
        error,
        refetch,
        isFetching,
        item: data?.data
          ? ({
              ...data.data,
              status: data.data.enabled,
              description: data.data.description,
              capabilities: { canRead: true, canWrite: true, canExecute: false },
            } satisfies OidcProviderFormResource)
          : undefined,
        isLoading,
      };
    },
  },
};
