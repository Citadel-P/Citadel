import { Trash } from 'lucide-react';
import { useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { StackView } from '@/api/generated/api.types';
import { canSuggestApply } from '@/lib/workload-apply';
import { StackUpdateCheckButton } from '../check-updates';
import { deployAction, pauseAction, startAction, stopAction, syncAction, useVariables } from '../actions';
import { hasStackUpdateAvailable } from '../update-status';

const { info: actions } = createActionsBuilder<StackView>()
  .addAction({
    ...deployAction,
    secondary: {
      ...deployAction.secondary,
      emphasized: hasStackUpdateAvailable,
      pendingHint: (resource) =>
        resource.hasPendingDesiredChanges && canSuggestApply(resource)
          ? 'Redeploy to apply the saved stack configuration.'
          : undefined,
    },
  })
  .addAction(syncAction)
  .addAction(startAction)
  .addAction(stopAction)
  .addAction(pauseAction)
  .addAction({
    key: 'delete',
    type: 'command',
    icon: Trash,
    mutateKey: 'deleteStacks',
    confirm: true,
    destructive: true,
    resourceType: 'Stack',
    useVariables,
    useSuccessHandler: () => {
      const navigate = useNavigate();
      return () => {
        navigate(`/stacks`);
      };
    },
  })
  .build();

export const StackActions: typeof actions = { ...actions, checkUpdates: StackUpdateCheckButton };
