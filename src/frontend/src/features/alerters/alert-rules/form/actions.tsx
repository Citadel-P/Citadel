import { deleteAction } from '@/components/custom/resource-actions';
import { useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { AlertRuleView } from '@/api/generated/api.types';

export const { info: AlertRuleActions } = createActionsBuilder<AlertRuleView>()
  .addAction({
    ...deleteAction('AlertRule'),
    mutateKey: 'deleteAlertRules',
    useSuccessHandler: () => {
      const navigate = useNavigate();
      return () => {
        navigate(`/alert-rules`);
      };
    },
  })
  .build();
