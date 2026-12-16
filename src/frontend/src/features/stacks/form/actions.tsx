import { Trash } from 'lucide-react';
import { useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { StackGitChange, StackView } from '@/api/generated/api.types';
import { canSuggestApply } from '@/lib/workload-apply';
import { StackUpdateCheckButton } from '../check-updates';
import { deployAction, pauseAction, startAction, stopAction, syncAction, useVariables } from '../actions';
import { getStackGitUpdateState, hasStackUpdateAvailable } from '../update-status';

const { info: actions } = createActionsBuilder<StackView>()
  .addAction({
    ...deployAction,
    secondary: {
      ...deployAction.secondary,
      emphasized: hasStackUpdateAvailable,
      pendingHint: (resource) =>
        resource.hasPendingDesiredChanges &&
        canSuggestApply(resource) &&
        getStackGitUpdateState(resource)?.change !== StackGitChange.MissingConfiguration
          ? 'Redeploy to apply the saved stack configuration.'
          : undefined,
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
