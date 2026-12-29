import { useActionMutation, useRead } from '@/lib/hooks';
import { RefreshCw, Trash } from 'lucide-react';
import { useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { ActivityStatus, DeploymentStatus, DeploymentView } from '@/api/generated/api.types';
import { canSuggestApply } from '@/lib/workload-apply';
import { deployAction, pauseAction, startAction, stopAction, useVariables } from '../actions';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import { getDeploymentUpdateCheckDisabledReason, hasDeploymentUpdateAvailable } from '../update-status';

export const hasUnlinkedApplyFailure = (deployment: DeploymentView) =>
  !deployment.dockerContainerId &&
  (deployment.status === DeploymentStatus.Failed ||
    (deployment.status === DeploymentStatus.Degraded &&
      deployment.latestActivityView?.status === ActivityStatus.Failure &&
      deployment.latestActivityView.info.$type === 'DeploymentApplied'));

export const { info: DeploymentActions } = createActionsBuilder<DeploymentView>()
  .addAction({
    ...deployAction,
    secondary: {
      ...deployAction.secondary,
      emphasized: hasDeploymentUpdateAvailable,
      pendingHint: (resource) => {
        if (!canSuggestApply(resource)) return undefined;
        if (hasUnlinkedApplyFailure(resource)) {
          return 'Redeploy to retry with the saved name and configuration.';
        }
        return resource.hasPendingDesiredChanges ? 'Redeploy to apply changes.' : undefined;
      },
    },
  })
  .addAction(startAction)
  .addAction(stopAction)
  .addAction(pauseAction)
  .addAction({
    key: 'checkUpdates',
    title: 'Check for updates',
    type: 'command',
    icon: RefreshCw,
    requiredCapabilities: ['canWrite'],
    useHandler: ({ resources, title }) => {
      const queryClient = useQueryClient();
      const selected = Array.isArray(resources) ? resources[0] : resources;
      const multiSelect = Array.isArray(resources) && resources.length > 1;
      const { mutateAsync, isPending } = useActionMutation('checkDeploymentUpdates', { title, resources });
      const precondition = multiSelect
        ? 'Select one deployment to check for updates.'
        : getDeploymentUpdateCheckDisabledReason(selected);
      const verifyAccess = !!selected?.adopted && !precondition;
      const registries = useRead('listRegistries', undefined, { enabled: verifyAccess });
      const disabledReason = !verifyAccess
        ? precondition
        : registries.isLoading
          ? 'Checking registry access…'
          : getDeploymentUpdateCheckDisabledReason(selected, registries.data?.data.registries ?? []);
      const canExecute = disabledReason === undefined;

      return {
        canExecute,
        disabledReason,
        isPending,
        run: async () => {
          if (!selected || !canExecute) return;

          const result = await mutateAsync({ deploymentId: selected.id });
          if (hasDeploymentUpdateAvailable(result.data)) {
            toast.info('Update available', { description: 'A newer image digest is available.' });
          } else {
            toast.success('Deployment is up to date', {
              description: 'No newer image digest was found.',
            });
          }

          await Promise.all([
            queryClient.invalidateQueries({ queryKey: ['getDeployment'] }),
            queryClient.invalidateQueries({ queryKey: ['listDeployments'] }),
          ]);
        },
      };
    },
  })
  .addAction({
    key: 'delete',
    type: 'command',
    icon: Trash,
    mutateKey: 'deleteDeployments',
    confirm: true,
    destructive: true,
    resourceType: 'Deployment',
    useVariables,
    useSuccessHandler: () => {
      const navigate = useNavigate();
      return () => {
        navigate(`/deployments`);
      };
    },
  })
  .build();
