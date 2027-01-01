import { WorkflowMembership } from '@/features/workflows/definitions';
import { historyTab, configTab, resourceActions, resourceTags } from '@/components/custom/resource-form-parts';
import { History } from 'lucide-react';
import { StateBadge } from '@/components/custom/state-badge';
import { AuthorizedScript, ResourceControlState } from '@/api/generated/api.types';
import { StateIndicator } from '@/components/custom/state-indicator';
import { useScriptGroup } from '../hooks/useScriptGroup';
import { RequiredFormComponents, RequiredFormFields } from '@/pages/types';
import { ScriptInfoActions } from '../actions';
import { ScriptForm } from './form';
import { ScriptRunsTab } from './runs';

type ScriptFormResource = AuthorizedScript & RequiredFormFields;

export const ScriptFormComponents: RequiredFormComponents<ScriptFormResource> = {
  AddForm: {
    Header: {
      title: 'Script',
    },
    Content: () => <ScriptForm mode="add" />,
  },
  EditForm: {
    Header: {
      canEditTitle: true,
      canEditDescription: true,
      Indicator: ({ resource }) => {
        const script = resource as AuthorizedScript;
        const status = script.latestRun?.status ?? script.enabled;
        return (
          <StateBadge
            value={status}
            kind={typeof status === 'boolean' ? 'default' : 'run'}
            label={typeof status === 'boolean' ? (status ? 'Enabled' : 'Disabled') : undefined}
            isProcessing={script.controlState === ResourceControlState.Processing}
            indicator={
              <StateIndicator
                value={status}
                enableLabel={typeof status === 'boolean'}
                kind={typeof status === 'boolean' ? undefined : 'scriptRun'}
                className="mr-0"
              />
            }
          />
        );
      },
      PrimaryAction: ScriptInfoActions.run,
      ActionButtons: resourceActions(ScriptInfoActions, ['edit', 'duplicate']),
      Tags: resourceTags('Script'),
      SecondaryActions: ({ resource }) => <ScriptInfoActions.duplicate resource={resource} />,
    },
    TabActions: ({ resource }) => <WorkflowMembership scriptId={resource.id} />,
    Tabs: [
      configTab(ScriptForm),
      {
        label: 'Runs',
        Icon: History,
        Content: ({ resource }) => <ScriptRunsTab resource={resource as AuthorizedScript} />,
      },
      historyTab('Script'),
    ],
    useData(id: string) {
      const { data, isLoading, error, refetch, isFetching } = useScriptGroup(id);
      return {
        error,
        refetch,
        isFetching,
        item: data?.data
          ? ({
              ...data.data,
              status: data.data.latestRun?.status ?? data.data.enabled,
              description: data.data.description,
            } satisfies ScriptFormResource)
          : undefined,
        isLoading,
      };
    },
  },
};
