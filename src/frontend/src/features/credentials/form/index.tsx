import { StateBadge } from '@/components/custom/state-badge';
import { Activity, SlidersHorizontal } from 'lucide-react';
import { useQueryClient } from '@tanstack/react-query';
import { useMutate } from '@/lib/hooks';
import { requestErrorStatus } from '@/lib/request-error';
import { CredentialForm, validateCredentialName, validateCredentialDescription } from './form';
import { CredentialActions } from './actions';
import { RequiredFormComponents, ResourceFormDataHookResult } from '@/pages/types';
import { invalidateCredentials, useCredentialConfig } from '../queries';
import { GenericActionBarButtons } from '@/components/custom/action-bar';
import { AuthorizedCredentialView } from '@/api/generated/api.types';
import { ActivitiesTab } from '@/features/activities';
import { hasCapability } from '@/lib/resource-capabilities';
import { ResourceHeaderTagsEditor } from '@/features/tags/components';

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
      ActionButtons: ({ resource }) => {
        return <GenericActionBarButtons resource={resource} actions={Object.values(CredentialActions)} />;
      },
      Tags: ({ resource }: { resource: AuthorizedCredentialView }) => (
        <ResourceHeaderTagsEditor
          resourceType="Credential"
          resourceId={resource.id}
          tags={resource.tags}
          disabled={!hasCapability(resource, 'canWrite')}
        />
      ),
    },
    Tabs: [
      {
        label: 'Config',
        Icon: SlidersHorizontal,
        Content: ({ resource }) => {
          return <CredentialForm mode="edit" resource={resource} disabled={!hasCapability(resource, 'canWrite')} />;
        },
      },
      {
        label: 'Activities',
        Icon: Activity,
        Content: ({ resource }: { resource: AuthorizedCredentialView }) => {
          return <ActivitiesTab resourceId={resource.id} resourceType="Credential" />;
        },
      },
    ],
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
