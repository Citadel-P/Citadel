import { useActionMutation } from '@/lib/hooks';
import { DuplicateWorkloadAction } from '@/components/custom/resource-copies/duplicate-actions';
import { ResourceCopyKind } from '@/api/generated/api.types';
import { Eye, Rocket, RefreshCw, Zap, Trash } from 'lucide-react';
import { useNavigate } from 'react-router';
import {
  AutoUpdateStatus,
  ManagedSwarmServiceView,
  ResourceControlState,
  SwarmServiceOperationKind,
} from '@/api/generated/api.types';
import { createActionsBuilder, ActionConfig } from '@/components/custom/actions-builder';
import { useTaskSheet } from '@/lib/atoms';
import { canSuggestApply } from '@/lib/workload-apply';
import { toast } from 'sonner';
import { serviceReviewState } from './failure-alert';

const ids = (value: ManagedSwarmServiceView | ManagedSwarmServiceView[]) =>
  Array.isArray(value) ? value.map((item) => item.id) : [value.id];
const idle = (value: ManagedSwarmServiceView) => value.controlState !== ResourceControlState.Processing;

export const applySwarmServiceAction: ActionConfig<ManagedSwarmServiceView, any> = {
  key: 'apply',
  type: 'command',
  icon: Rocket,
  title: 'Apply',
  emphasized: (service) =>
    !service.needsSopsCredential &&
    !serviceReviewState(service) &&
    service.autoUpdateState?.status === AutoUpdateStatus.UpdateAvailable,
  pendingHint: (service) =>
    service.hasPendingDesiredChanges && canSuggestApply(service) && !serviceReviewState(service)
      ? 'Apply the saved configuration to this Service.'
      : undefined,
  confirm: true,
  resourceType: 'SwarmService',
  requiredCapabilities: ['canRead', 'canApply'],
  useHandler: ({ resources }) => {
    const { open } = useTaskSheet('SwarmService');
    const service = Array.isArray(resources) ? resources[0] : resources;
    const disabledReason = service?.needsSopsCredential
      ? 'Connect an age credential in Bindings before applying.'
      : undefined;
    const canExecute = !!service && !disabledReason && !Array.isArray(resources) && idle(service);
    return {
      canExecute,
      disabledReason,
      isPending: !!service && !idle(service) && service.currentOperation?.kind === SwarmServiceOperationKind.Apply,
      run: () => {
        if (canExecute)
          open({
            kind: 'swarmService',
            payload: { id: service.id, name: service.name, platformName: service.platformName, action: 'apply' },
          });
      },
    };
  },
};

export const forceUpdateSwarmServiceAction: ActionConfig<ManagedSwarmServiceView, any> = {
  key: 'forceUpdate',
  type: 'command',
  icon: Zap,
  title: 'Restart Tasks',
  confirm: true,
  resourceType: 'SwarmService',
  requiredCapabilities: ['canRead', 'canApply'],
  useHandler: ({ resources }) => {
    const { open } = useTaskSheet('SwarmService');
    const service = Array.isArray(resources) ? resources[0] : resources;
    const canExecute =
      !!service && !Array.isArray(resources) && !!service.dockerServiceId && !service.isAdopted && idle(service);
    return {
      canExecute,
      disabledReason: service?.isAdopted ? 'Apply this Service once before restarting Tasks.' : undefined,
      isPending: false,
      run: () => {
        if (canExecute)
          open({
            kind: 'swarmService',
            payload: { id: service.id, name: service.name, platformName: service.platformName, action: 'force-update' },
          });
      },
    };
  },
};

const { dropdown, group, info } = createActionsBuilder<ManagedSwarmServiceView>()
  .addAction(applySwarmServiceAction)
  .addAction(forceUpdateSwarmServiceAction)
  .addAction({
    key: 'checkUpdates',
    type: 'command',
    icon: RefreshCw,
    title: 'Check for Updates',
    mutateKey: 'checkSwarmServiceUpdates',
    requiredCapabilities: ['canWrite'],
    useHandler: ({ resources, title }) => {
      const service = Array.isArray(resources) ? resources[0] : resources;
      const multiple = Array.isArray(resources) && resources.length > 1;
      const { mutateAsync, isPending } = useActionMutation('checkSwarmServiceUpdates', { title, resources });
      const disabledReason = getUpdateCheckDisabledReason(service, multiple);
      return {
        canExecute: disabledReason === undefined,
        disabledReason,
        isPending,
        run: async () => {
          if (!service || disabledReason) return;
          const response = await mutateAsync({ id: service.id });
          if (response.data.autoUpdateState.status === 'UpdateAvailable')
            toast.info('Image update available', { description: 'The image has changed for this tag.' });
          else toast.success('Image is up to date', { description: 'No image change was detected.' });
        },
      };
    },
  })
  .addAction({
    key: 'details',
    type: 'command',
    icon: Eye,
    separatorBefore: true,
    useHandler: ({ resources }) => {
      const navigate = useNavigate();
      const service = Array.isArray(resources) ? resources[0] : resources;
      return {
        canExecute: !!service && !Array.isArray(resources),
        isPending: false,
        run: () => service && navigate(`/swarm-services/edit/${service.id}`),
      };
    },
  })
  .addAction({
    key: 'delete',
    type: 'command',
    icon: Trash,
    mutateKey: 'deleteSwarmServices',
    destructive: true,
    confirm: true,
    separatorBefore: true,
    resourceType: 'SwarmService',
    requiredCapabilities: ['canExecute'],
    canExecute: (service) => (Array.isArray(service) ? service.every(idle) : idle(service)),
    useVariables: (resources) => ({ data: ids(resources) }),
    useSuccessHandler: () => {
      const navigate = useNavigate();
      return () => navigate('/swarm-services');
    },
  })
  .build();

const getUpdateCheckDisabledReason = (
  service: ManagedSwarmServiceView | undefined,
  multiple: boolean,
): string | undefined => {
  if (multiple) return 'Select one Service to check its image.';
  if (!service) return 'Select a Service to check its image.';
  if (!idle(service)) return 'Wait for the current Service operation to finish.';
  if (service.spec.image.$type !== 'External') return 'Image checks require an external tagged image.';
  if (service.spec.image.imageTag.includes('@')) return 'Digest-pinned images do not support image checks.';
  if (!service.appliedImageDigest)
    return service.isAdopted
      ? 'Docker could not verify the current image digest for this tag.'
      : 'Deploy this Service once so Citadel has an applied digest to compare.';
  return undefined;
};

export const SwarmServiceInfoActions = info;

const { details, delete: deleteDropdown, ...primaryDropdown } = dropdown;

export const SwarmServiceDropdownActions: typeof dropdown = {
  ...primaryDropdown,
  duplicate: ({ resource }) => (
    <DuplicateWorkloadAction resources={resource} kind={ResourceCopyKind.SwarmService} submenu />
  ),
  details,
  delete: deleteDropdown,
};
export const SwarmServiceGroupActions: typeof group = {
  duplicate: ({ resources }) => <DuplicateWorkloadAction resources={resources} kind={ResourceCopyKind.SwarmService} />,
  ...group,
};
