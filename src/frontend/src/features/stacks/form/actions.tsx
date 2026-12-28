import { Trash } from 'lucide-react';
import { useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { StackGitChange, StackView } from '@/api/generated/api.types';
import { useStackReconciliation } from '@/hooks/useWorkloadReconciliation';
import { canSuggestApply } from '@/lib/workload-apply';
import { StackUpdateCheckButton } from '../check-updates';
import {
  managedSource,
  deployAction,
  pauseAction,
  startAction,
  stopAction,
  syncAction,
  useVariables,
} from '../actions';
import { getStackGitUpdateState, getStackGitWarning, hasStackUpdateAvailable } from '../update-status';

export function stackRedeployHint(stack: StackView) {
  if (!canSuggestApply(stack) || getStackGitWarning(getStackGitUpdateState(stack))) return;
  if (stack.spec?.$type === 'Host') {
    if (stack.spec.changedFiles?.length) return 'Redeploy to apply the changes.';
  }
  if (stack.hasPendingDesiredChanges) return 'Redeploy to apply the saved stack configuration.';
}

const { info: actions } = createActionsBuilder<StackView>()
  .addAction({
    ...deployAction,
    secondary: {
      ...deployAction.secondary,
      emphasized: hasStackUpdateAvailable,
      pendingHint: stackRedeployHint,
      updateHint: (resource) => {
        if (!canSuggestApply(resource)) return undefined;
        const git = getStackGitUpdateState(resource);
        if (
          git?.change === StackGitChange.Configuration &&
          git.remoteCommitSha &&
          git.remoteCommitSha !== git.currentCommitSha
        ) {
          return 'Redeploy to apply the configuration changes from Git.';
        }
      },
    },
  })
  .addAction(syncAction)
  .addAction(startAction)
  .addAction(stopAction)
  .addAction(pauseAction)
  .addAction({
    key: 'delete',
    isVisible: managedSource,
    type: 'command',
    icon: Trash,
    mutateKey: 'deleteStacks',
    confirm: true,
    destructive: true,
    resourceType: 'Stack',
    useVariables,
    useSettledHandler: useStackReconciliation,
    useSuccessHandler: () => {
      const navigate = useNavigate();
      return () => {
        navigate(`/stacks`);
      };
    },
  })
  .build();

export const StackActions: typeof actions = { ...actions, checkUpdates: StackUpdateCheckButton };
