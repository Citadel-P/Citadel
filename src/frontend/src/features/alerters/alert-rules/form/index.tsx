import { activitiesTab, configTab, resourceActions } from '@/components/custom/resource-form-parts';
import { StateIndicator } from '@/components/custom/state-indicator';
import { AlertRuleForm } from './form';
import { StateBadge } from '@/components/custom/state-badge';
import { RequiredFormComponents, ResourceFormDataHookResult, RequiredFormFields } from '@/pages/types';
import { useRead } from '@/lib/hooks';
import { AlertRuleActions } from './actions';

const title = 'Rule';
export const AlertRuleFormComponents: RequiredFormComponents = {
  AddForm: {
    Header: {
      title,
    },
    Content: () => {
      return <AlertRuleForm mode="add" />;
    },
  },
  EditForm: {
    Header: {
      Indicator: ({ resource }: { resource: RequiredFormFields }) => {
        return (
          <StateBadge
            indicator={<StateIndicator value={resource.status as any} className="mr-0" />}
            value={resource.status as any}
          />
        );
      },
      ActionButtons: resourceActions(AlertRuleActions),
    },
    Tabs: [configTab(AlertRuleForm), activitiesTab('AlertRule')],
    useData: function (id?: string): ResourceFormDataHookResult {
      const { data, isLoading, error, refetch, isFetching } = useRead('getAlertRuleConfig', { id });
      return { error, refetch, isFetching, item: data?.data as any, isLoading };
    },
  },
};
