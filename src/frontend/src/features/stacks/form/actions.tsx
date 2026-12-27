import { useNavigate } from 'react-router';
import { StackGitChange, StackSource, StackReleaseStatus } from '@/api/generated/api.types';
import { canSuggestApply } from '@/lib/workload-apply';
import { StackUpdateCheckButton } from '../check-updates';
import { HostDeployment } from './host-source';
import { deleteAction, deployAction, isProcessing, stackActionBuilder } from '../actions';
import { getStackGitUpdateState, getStackGitWarning, hasStackUpdateAvailable } from '../update-status';

const { info: actions } = stackActionBuilder({
  ...deployAction,
  secondary: {
    ...deployAction.secondary,
    emphasized: hasStackUpdateAvailable,
    pendingHint: (resource) =>
      resource.hasPendingDesiredChanges &&
      canSuggestApply(resource) &&
      !getStackGitWarning(getStackGitUpdateState(resource))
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
  .addAction({
    ...deleteAction,
    useSuccessHandler: () => {
      const navigate = useNavigate();
      return () => {
        navigate(`/stacks`);
      };
    },
  })
  .build();

export const StackActions: typeof actions = {
  ...actions,
  deployToggle: ({ resource }) => {
    if (resource.stackSource !== StackSource.Host) return <actions.deployToggle resource={resource} />;
    return resource.capabilities?.canApply ? (
      <HostDeployment
        stackId={resource.id}
        disabled={isProcessing(resource) || resource.status === StackReleaseStatus.Applying}
      />
    ) : null;
  },
  checkUpdates: StackUpdateCheckButton,
};
