import { activitiesTab, configTab, resourceActions, resourceTags } from '@/components/custom/resource-form-parts';
import { StateBadge } from '@/components/custom/state-badge';
import { useQueryClient } from '@tanstack/react-query';
import { useMutate } from '@/lib/hooks';
import { requestErrorStatus } from '@/lib/request-error';
import { CredentialForm, validateCredentialName, validateCredentialDescription } from './form';
import { CredentialSummary } from './details';
import { CredentialActions } from './actions';
import { RequiredFormComponents, ResourceFormDataHookResult } from '@/pages/types';
import { invalidateCredentials, useCredentialConfig } from '../queries';
import { AuthorizedCredentialView } from '@/api/generated/api.types';

export const CredentialFormComponents: RequiredFormComponents = {
  AddForm: {
    Content: () => {
      return <CredentialForm mode="add" />;
    },
  },
  EditForm: {
    skipMetadataUpdate: true,
    Header: {
      Indicator: ({ resource }: { resource: AuthorizedCredentialView }) => (
        <StateBadge value={resource.configured} label={resource.configured ? 'Configured' : 'Missing material'} />
      ),
      ActionButtons: resourceActions(CredentialActions),
      Tags: resourceTags('Credential'),
      Footer: CredentialSummary,
    },
    Tabs: [configTab<AuthorizedCredentialView>(CredentialForm), activitiesTab('Credential')],
    useData: function (id?: string): ResourceFormDataHookResult {
      const { data, isLoading, error, refetch, isFetching } = useCredentialConfig(id);
      const client = useQueryClient();
      const { mutateAsync: update } = useMutate('updateCredential', {
        onError: async (error) => {
          if (requestErrorStatus(error) === 409) await refetch();
        },
      });
      const item = data?.data;
      return {
        error,
        refetch,
        isFetching,
        item,
        isLoading,
        headerEdits: item && {
          version: item.rowVersion,
          validateName: validateCredentialName,
          validateDescription: validateCredentialDescription,
          save: async (patch) => {
            await update({ id: item.id, data: { ...patch, rowVersion: item.rowVersion } });
            await invalidateCredentials(client, [item.id]);
          },
        },
      };
    },
  },
};
