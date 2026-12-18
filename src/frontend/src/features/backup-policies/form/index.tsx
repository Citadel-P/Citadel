import { activitiesTab, configTab, resourceActions } from '@/components/custom/resource-form-parts';
import { History } from 'lucide-react';
import { BackupPolicyView, ResourceControlState } from '@/api/generated/api.types';
import { StateIndicator } from '@/components/custom/state-indicator';
import { ResourceHeaderTagsEditor } from '@/features/tags/components';
import { hasCapability } from '@/lib/resource-capabilities';
import { useBackupPolicyGroup } from '../hooks/useBackupPolicyGroup';
import { RequiredFormComponents, RequiredFormFields } from '@/pages/types';
import { BackupPolicyInfoActions } from '../actions';
import { BackupPolicyForm } from './form';
import { BackupPolicyRunsTab } from './runs';
import { BackToResource } from './back-to-resource';

type BackupPolicyFormResource = BackupPolicyView & RequiredFormFields;

export const BackupPolicyFormComponents: RequiredFormComponents<BackupPolicyFormResource> = {
  AddForm: {
    Header: {
      title: 'Backup Policy',
    },
    Navigation: BackToResource,
    Content: () => <BackupPolicyForm mode="add" />,
  },
  EditForm: {
    Navigation: BackToResource,
    Header: {
      Indicator: ({ resource }) => {
        const policy = resource as BackupPolicyView;
        return (
          <StateIndicator
            variant="badge"
            value={policy.enabled}
            isProcessing={policy.controlState === ResourceControlState.Processing}
            enableLabel
          />
        );
      },
      PrimaryAction: BackupPolicyInfoActions.run,
      ActionButtons: resourceActions(BackupPolicyInfoActions, ['edit']),
      Tags: ({ resource }) => (
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <ResourceHeaderTagsEditor
            resourceType="BackupPolicy"
            resourceId={(resource as BackupPolicyView).id}
            tags={(resource as BackupPolicyView).tags}
            disabled={!hasCapability(resource, 'canWrite')}
          />
        </div>
      ),
    },
    Tabs: [
      configTab(BackupPolicyForm),
      {
        label: 'Runs',
        Icon: History,
        Content: ({ resource }) => <BackupPolicyRunsTab resource={resource as BackupPolicyView} />,
      },
      activitiesTab('BackupPolicy'),
    ],
    useData(id: string) {
      const { data, isLoading, error, refetch, isFetching } = useBackupPolicyGroup(id);
      return { error, refetch, isFetching, item: data?.data as BackupPolicyFormResource | undefined, isLoading };
    },
  },
};
