import { editAction, deleteAction } from '@/components/custom/resource-actions';
import { AlertRuleView } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';

export const { dropdown: AlertRuleDropdownActions, group: AlertRuleGroupActions } =
  createActionsBuilder<AlertRuleView>()
    .addAction(editAction((id) => `/alert-rules/edit/${id}/`))
    .addAction({
      ...deleteAction('AlertRule'),
      separatorBefore: true,
      mutateKey: 'deleteAlertRules',
      invalidate: 'listAlertRules',
    })
    .build();
