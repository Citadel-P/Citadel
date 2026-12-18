import { Activity, SlidersHorizontal, Info, Shield, Link2 } from 'lucide-react';
import { CredentialForm } from './form';
import { Overview, Permissions, Usage } from './details';
import { CredentialActions } from './actions';
import { RequiredFormComponents, ResourceFormDataHookResult } from '@/pages/types';
import { useCredentialConfig } from '../queries';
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
      canEditTitle: false,
      canEditDescription: false,
      Indicator: () => null,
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
      { label: 'Overview', Icon: Info, Content: Overview },
      {
        label: 'Configuration',
        Icon: SlidersHorizontal,
        Content: ({ resource }) => {
          return <CredentialForm mode="edit" resource={resource} disabled={!hasCapability(resource, 'canWrite')} />;
        },
      },
      {
        label: 'Usage',
        Icon: Link2,
        Content: Usage,
      },
      { label: 'Permissions', Icon: Shield, Content: Permissions },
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
      return { error, refetch, isFetching, item: data?.data, isLoading };
    },
  },
};
