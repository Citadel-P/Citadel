import { activitiesTab, configTab, resourceActions, resourceTags } from '@/components/custom/resource-form-parts';
import { RegistryForm } from './form';
import { StateIndicator } from '@/components/custom/state-indicator';
import { RegistryActions } from './actions';
import { RequiredFormComponents, ResourceFormDataHookResult, RequiredFormFields } from '@/pages/types';
import { useRegistryConfig } from '../queries';

export const RegistryFormComponents: RequiredFormComponents = {
  AddForm: {
    Content: () => {
      return <RegistryForm mode="add" />;
    },
  },
  EditForm: {
    Header: {
      Indicator: ({ resource }: { resource: RequiredFormFields }) => {
        return <StateIndicator variant="badge" value={resource.status as any} />;
      },
      ActionButtons: resourceActions(RegistryActions),
      Tags: resourceTags('Registry'),
    },
    Tabs: [configTab(RegistryForm), activitiesTab('Registry')],
    useData: function (id?: string): ResourceFormDataHookResult {
      const { data, isLoading, error, refetch, isFetching } = useRegistryConfig(id);
      return { error, refetch, isFetching, item: data?.data, isLoading };
    },
  },
};
