import { GenericActionBarButtons } from '@/components/custom/action-bar';
import { History, Play } from 'lucide-react';
import { toast } from 'sonner';
import type { WorkflowDefinitionView } from '@/api/generated/api.types';
import type { RequiredFormComponents } from '@/pages/types';
import { HistoryIcon } from '@/lib/icons';
import { ActionButton } from '@/components/custom/action-with-dialog';
import { ActivityResourceType } from '@/api/generated/api.types';
import { ResourceActivities } from '@/features/activities';
import { configTab } from '@/components/custom/resource-form-parts';
import { StateBadge } from '@/components/custom/state-badge';
import { HeaderTagPicker } from '@/features/tags/components';
import { WorkflowActions } from '../actions';
import { WorkflowRunsTab } from './runs';
import { validateName, validateDescription } from '../config';
import { AddWorkflowForm, WorkflowForm } from './form';
import { useWorkflowForm, type WorkflowFormState } from './useWorkflowForm';

type WorkflowResource = WorkflowDefinitionView & { state: WorkflowFormState };
function RunAction({ resource: { state } }: { resource: WorkflowResource }) {
  return (
    <ActionButton
      title="Run workflow"
      variant="default"
      icon={<Play />}
      disabled={state.busy || !!state.runIssue || !state.details.ready}
      disabledReason={state.runIssue}
      onClick={state.run}
    />
  );
}
function WorkflowTags({ resource }: { resource: WorkflowResource }) {
  const { state } = resource;
  return (
    <HeaderTagPicker
      tagIds={resource.tagIds}
      pending={state.busy}
      disabled={state.dirty || state.yamlDirty || state.stale}
      onReplace={async (tagIds, message) => {
        await state.saveHeader({ tagIds });
        toast.success(message);
      }}
    />
  );
}
export const WorkflowFormComponents: RequiredFormComponents<WorkflowResource> = {
  AddForm: { Content: AddWorkflowForm },
  EditForm: {
    skipMetadataUpdate: true,
    Header: {
      alignActions: 'start',
      Indicator: ({ resource: r }) =>
        r.event || r.schedule ? (
          <StateBadge value={r.enabled !== false} label={r.enabled === false ? 'Paused' : 'Enabled'} />
        ) : (
          <StateBadge value={false} label="Manual" />
        ),
      Tags: WorkflowTags,
      PrimaryAction: RunAction,
      ActionButtons: ({ resource }) => (
        <div className="flex w-full min-w-0 flex-wrap items-center justify-end gap-2 sm:w-auto">
          <GenericActionBarButtons resource={resource} standaloneActions={[RunAction]} actions={[]} />
          <WorkflowActions.delete resource={resource} />
        </div>
      ),
      SecondaryActions: WorkflowActions.duplicate,
    },
    Tabs: [
      {
        ...configTab<WorkflowResource>(({ resource }) => <WorkflowForm mode="edit" state={resource.state} />),
        alternateHashes: ['designer'],
      },
      {
        label: 'Runs',
        Icon: History,
        disabled: (r) => r.state.yamlDirty,
        Content: ({ resource }) => <WorkflowRunsTab id={resource.id} />,
      },
      {
        label: 'History',
        Icon: HistoryIcon,
        disabled: (r) => r.state.yamlDirty,
        Content: ({ resource }) => (
          <ResourceActivities key={resource.id} resourceType={ActivityResourceType.Workflow} resourceId={resource.id} />
        ),
      },
    ],
    useData(id) {
      const state = useWorkflowForm(id);
      const {
        base,
        missing,
        definitions: { error, refetch, isFetching },
      } = state;
      const item =
        base && !missing
          ? {
              ...base,
              state,
              capabilities: { canWrite: !state.dirty && !state.yamlDirty && !state.stale },
            }
          : undefined;
      return {
        item,
        error,
        refetch,
        isFetching,
        isLoading: state.loading,
        headerEdits: base && { version: base.version, validateName, validateDescription, save: state.saveHeader },
      };
    },
  },
};
