import { useAtomValue } from 'jotai';
import { ActionWithDialog } from '@/components/custom/action-with-dialog';
import { useActionMutation } from '@/lib/hooks';
import { dirtyHostStack } from './host-state';
import { Unlink } from 'lucide-react';
import { useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { StackGitChange, StackSource, StackView } from '@/api/generated/api.types';
import { useStackReconciliation } from '@/hooks/useWorkloadReconciliation';
import { canSuggestApply } from '@/lib/workload-apply';
import { StackUpdateCheckButton } from '../check-updates';
import {
  deleteAction,
  removingBlocked,
  deployAction,
  pauseAction,
  startAction,
  stopAction,
  syncAction,
} from '../actions';
import { getStackGitUpdateState, getStackGitWarning, hasStackUpdateAvailable } from '../update-status';

export function stackRedeployHint(stack: StackView) {
  if (stack.needsSopsCredential || !canSuggestApply(stack) || getStackGitWarning(getStackGitUpdateState(stack))) return;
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
      emphasized: (resource) => !resource.needsSopsCredential && hasStackUpdateAvailable(resource),
      pendingHint: stackRedeployHint,
      updateHint: (resource) => {
        if (resource.needsSopsCredential || !canSuggestApply(resource)) return undefined;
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
    ...deleteAction,
    useSuccessHandler: () => {
      const navigate = useNavigate();
      return () => {
        navigate(`/stacks`);
      };
    },
  })
  .build();

export function StopManagingStack({ stack }: { stack: StackView }) {
  const { mutateAsync } = useActionMutation('detachStack', {
    title: 'Stop managing',
    resources: stack,
    successMessage: 'Stack removed from Citadel',
  });
  const reconcile = useStackReconciliation();
  const navigate = useNavigate();
  const dirty = useAtomValue(dirtyHostStack) === stack.id;
  const confirmation = stack.stackSource === StackSource.Host ? stack.spec?.projectName : stack.name;
  if (!stack.capabilities?.canDelete || !confirmation) return null;
  return (
    <ActionWithDialog
      title="Stop managing"
      icon={<Unlink />}
      iconPosition="left"
      variant="destructive"
      name={confirmation}
      disabled={dirty || removingBlocked(stack)}
      disabledReason={dirty ? 'Save or reset your file edits first.' : 'Wait for the current operation to finish.'}
      description="Remove this Stack from Citadel, including settings, tags, bindings and release history. Docker containers, services, networks, volumes and host files stay unchanged."
      onClick={async () => {
        await mutateAsync({ stackId: stack.id, data: { rowVersion: stack.rowVersion, confirmation } });
        reconcile();
        navigate('/stacks', { replace: true });
      }}
    />
  );
}

function DeleteStack({ resource }: { resource: StackView }) {
  const dirty = useAtomValue(dirtyHostStack) === resource.id;
  return dirty ? null : <actions.delete resource={resource} />;
}

export const StackActions: typeof actions = { ...actions, delete: DeleteStack, checkUpdates: StackUpdateCheckButton };
