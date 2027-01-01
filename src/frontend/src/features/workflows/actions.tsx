import type { WorkflowDefinitionView } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { duplicateAction, editAction, removeEachAction } from '@/components/custom/resource-actions';
import { useQueryReconciliation } from '@/hooks/useQueryReconciliation';

export const {
  dropdown: WorkflowDropdownActions,
  group: WorkflowGroupActions,
  info: WorkflowActions,
} = createActionsBuilder<WorkflowDefinitionView>()
  .addAction(editAction((id) => '/workflows/edit/' + id + '/'))
  .addAction(duplicateAction({ path: '/workflows/add', useCanCreate: () => true }))
  .addAction({
    ...removeEachAction<'deleteWorkflowDefinition', WorkflowDefinitionView>({
      type: 'Workflow',
      mutateKey: 'deleteWorkflowDefinition',
      listPath: '/workflows',
      variables: ({ id, version }) => ({ id, version }),
      message: (count, total) => (total === 1 ? 'Workflow deleted' : count + ' of ' + total + ' workflows deleted'),
      separatorBefore: true,
      useOnRemoved: () => {
        const reconcile = useQueryReconciliation();
        return () =>
          Promise.all([
            reconcile('workflow-runs', 'listWorkflowDefinitions'),
            reconcile('workflow-runs', 'getWorkflowDefinition'),
          ]);
      },
    }),
    confirmationDescription: 'Existing runs and their history are preserved.',
  })
  .build();
