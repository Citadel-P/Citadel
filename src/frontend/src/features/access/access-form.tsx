import type { FC } from 'react';
import type { TeamView, UserView } from '@/api/generated/api.types';
import { activitiesTab, configTab, resourceActions } from '@/components/custom/resource-form-parts';
import { StateIndicator } from '@/components/custom/state-indicator';
import { useRead } from '@/lib/hooks';
import type { ButtonActionComponent, RequiredFormComponents } from '@/pages/types';

type AccessViews = { User: UserView; Team: TeamView };

export function accessForm<K extends keyof AccessViews>(
  kind: K,
  Form: FC<{ mode: 'add' | 'edit'; resource?: AccessViews[K]; disabled?: boolean }>,
  actions: Record<string, ButtonActionComponent<AccessViews[K]>>,
): RequiredFormComponents<AccessViews[K]> {
  return {
    AddForm: { Header: { title: kind }, Content: () => <Form mode="add" /> },
    EditForm: {
      skipMetadataUpdate: true,
      supportsHeaderRename: true,
      Header: {
        canEditDescription: false,
        Indicator: ({ resource }) => <StateIndicator variant="badge" value={resource.isEnabled} enableLabel />,
        ActionButtons: resourceActions(actions),
      },
      Tabs: [configTab<AccessViews[K]>(Form), activitiesTab(kind)],
      useData(id) {
        const { data, isLoading, error, refetch, isFetching } = useRead(kind === 'User' ? 'getUser' : 'getTeam', {
          id,
        });
        return { error, refetch, isFetching, item: data?.data, isLoading };
      },
    },
  };
}
