import { DuplicateWorkloadAction } from '@/components/custom/resource-copies/duplicate-actions';
import { ResourceCopyKind } from '@/api/generated/api.types';
import { Eye, Trash } from 'lucide-react';
import { useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { Ban, Pause, Play, RefreshCw, Rocket, StepForward } from 'lucide-react';
import { useTaskSheet } from '@/lib/atoms';
import { firstDeployHint } from '@/lib/workload-apply';
import { ActionConfig, ToggleAction } from '@/components/custom/actions-builder';
import { useActionMutation, useRead } from '@/lib/hooks';
import { showPolicyFindingsToast } from '@/lib/policy-action-feedback';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import {
  StackReleaseStatus,
  ResourceControlState,
  StackDrift,
  StackDriftMode,
  StackDriftPolicy,
  StackDriftReport,
  StackReconciliationResult,
  StackReconciliationStatus,
  StackGitChange,
  StackView,
  PlatformType,
  LicenseCapability,
} from '@/api/generated/api.types';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import {
  getStackUpdateCheckDisabledReason,
  getStackGitUpdateState,
  getStackImageUpdateCheckMessage,
  getStackImageUpdateStates,
  missingGitInputMessage,
} from './update-status';

export const useVariables = (resources: StackView | StackView[]) => ({
  data: Array.isArray(resources) ? resources.map((r) => r.id) : [resources.id],
});

export const isProcessing = (resource: StackView) => resource.controlState === ResourceControlState.Processing;

const everyStack = (resources: StackView | StackView[], predicate: (resource: StackView) => boolean) =>
  Array.isArray(resources) ? resources.every(predicate) : predicate(resources);

const hasStatus = (resource: StackView, ...statuses: StackReleaseStatus[]) => statuses.includes(resource.status);

const canControl = (resource: StackView, ...statuses: StackReleaseStatus[]) =>
  resource.platformType !== PlatformType.DockerSwarm && hasStatus(resource, ...statuses) && !isProcessing(resource);

const isStandaloneStack = (resources: StackView | StackView[]) =>
  everyStack(resources, (resource) => resource.platformType !== PlatformType.DockerSwarm);

const canCheckDrift = (resource: StackView) =>
  resource.platformType !== PlatformType.DockerSwarm &&
  (resource.status === StackReleaseStatus.Healthy || resource.status === StackReleaseStatus.Degraded);

export const deployAction: ToggleAction<StackView, any> = {
  key: 'deployToggle',
  type: 'toggle',
  predicate: (r: StackView) => r.status !== StackReleaseStatus.Created,
  primary: {
    title: 'Deploy',
    icon: Rocket,
    pendingHint: firstDeployHint,
    confirm: true,
    resourceType: 'Stack',
    requiredCapabilities: ['canRead', 'canApply'],
    useHandler: ({ resources }) => {
      const { open: openSheet } = useTaskSheet('Stack');
      const selected = Array.isArray(resources) ? resources[0] : resources;
      const multiSelect = Array.isArray(resources) && resources.length > 1;

      return {
        canExecute:
          !!selected && selected.status !== StackReleaseStatus.Applying && !isProcessing(selected) && !multiSelect,
        run: () => openSheet({ kind: 'stack', payload: { id: selected.id, name: selected.name } }),
      };
    },
  },
  secondary: {
    title: 'Redeploy',
    icon: Rocket,
    confirm: true,
    resourceType: 'Stack',
    requiredCapabilities: ['canRead', 'canApply'],
    useHandler: ({ resources }) => {
      const { open: openSheet } = useTaskSheet('Stack');
      const selected = Array.isArray(resources) ? resources[0] : resources;
      const multiSelect = Array.isArray(resources) && resources.length > 1;

      return {
        isPending: selected?.status === StackReleaseStatus.Applying,
        canExecute:
          !!selected && selected.status !== StackReleaseStatus.Applying && !isProcessing(selected) && !multiSelect,
        run: () =>
          openSheet({
            kind: 'stack',
            payload: {
              id: selected.id,
              name: selected.name,
              recreate: selected.platformType !== PlatformType.DockerSwarm,
            },
          }),
      };
    },
  },
};

export const startAction: ActionConfig<StackView, 'startStacks'> = {
  key: 'start',
  type: 'command',
  emphasized: true,
  icon: Play,
  isVisible: isStandaloneStack,
  mutateKey: 'startStacks',
  useVariables,
  canExecute: (r) => {
    return everyStack(r, (x) => canControl(x, StackReleaseStatus.Stopped));
  },
};

export const syncAction: ActionConfig<StackView, any> = {
  key: 'sync',
  title: 'Reconcile drift',
  type: 'command',
  icon: RefreshCw,
  isVisible: isStandaloneStack,
  requiredCapabilities: ['canWrite'],
  useHandler: ({ resources, title }) => {
    const queryClient = useQueryClient();
    const selected = Array.isArray(resources) ? resources[0] : resources;
    const multiSelect = Array.isArray(resources) && resources.length > 1;
    const canCheck = !!selected && !multiSelect && canCheckDrift(selected);
    // Observe the report loaded by the stack page without issuing extra checks per table row.
    const { data, error, isFetching, refetch } = useRead(
      'getStackDrift',
      { stackId: selected?.id ?? '' },
      { enabled: false },
    );
    const { mutateAsync, isPending } = useActionMutation('reconcileStack', { title, resources });
    const { hasCapability } = useLicenseEntitlements();
    const licensed = hasCapability(LicenseCapability.OperationalGuardrails);

    const canExecute =
      !!selected &&
      canCheck &&
      !isProcessing(selected) &&
      !isFetching &&
      !isPending &&
      !error &&
      licensed &&
      hasActionableStackDrift(selected, data?.data);

    return {
      canExecute,
      disabledReason: !licensed ? 'An active Operational Guardrails license is required.' : undefined,
      isPending: isPending || isFetching,
      run: async () => {
        if (!canExecute) return;

        const driftResult = await refetch();
        if (driftResult.error) {
          toast.error('Failed to check stack drift', { description: driftResult.error.message });
          return;
        }

        if (!hasActionableStackDrift(selected, driftResult.data?.data)) {
          toast.info('No actionable drift found');
          return;
        }

        const result = await mutateAsync({ stackId: selected.id });
        const message = getStackReconciliationToast(result.data);
        const findings = [
          ...new Set(
            result.data.actions.flatMap((action) =>
              (action.policyFindings ?? []).map((finding) => `${action.serviceName} — ${finding}`),
            ),
          ),
        ];
        if (findings.length) {
          const kind = message.kind === 'success' ? 'warning' : message.kind;
          showPolicyFindingsToast(
            kind,
            `${message.title} · ${findings.length} policy finding${findings.length === 1 ? '' : 's'}`,
            findings.map((item) => <li key={item}>{item}</li>),
          );
        } else {
          toast[message.kind](message.title, { description: message.description });
        }
        queryClient.invalidateQueries({ queryKey: ['getStack', { stackId: selected.id }] });
        queryClient.invalidateQueries({ queryKey: ['getStackConfig', { stackId: selected.id }] });
        queryClient.invalidateQueries({ queryKey: ['getStackDrift', { stackId: selected.id }] });
      },
    };
  },
};

export function useStackUpdateCheck(resources: StackView | StackView[]) {
  const queryClient = useQueryClient();
  const selected = Array.isArray(resources) ? resources[0] : resources;
  const multiSelect = Array.isArray(resources) && resources.length > 1;
  const { mutateAsync, isPending } = useActionMutation('checkStackUpdates', { title: 'Check for updates', resources });
  const disabledReason = multiSelect
    ? 'Select one stack to check for updates.'
    : getStackUpdateCheckDisabledReason(selected);
  const canExecute = disabledReason === undefined;

  return {
    canExecute,
    disabledReason,
    isPending,
    run: async () => {
      if (!selected || !canExecute) return;

      const result = await mutateAsync({ stackId: selected.id });
      const updated = result.data;

      const gitState = getStackGitUpdateState(updated);
      if (gitState?.remoteCommitSha && gitState.remoteCommitSha !== gitState.currentCommitSha) {
        if (gitState.change === StackGitChange.MissingConfiguration) {
          toast.warning('Git configuration file missing', { description: missingGitInputMessage });
        } else {
          toast.info('Git update available', {
            description: getStackImageUpdateStates(updated).some((state) => state.updateAvailable)
              ? 'A newer relevant commit and service images are available.'
              : 'A newer relevant commit is available.',
          });
        }
      } else if (gitState && getStackImageUpdateStates(updated).length === 0) {
        toast.success('Stack source is up to date', {
          description: 'No newer relevant commit was found. No supported service images were checked.',
        });
      } else {
        const message = getStackImageUpdateCheckMessage(updated);
        toast[message.kind](message.title, { description: message.description });
      }

      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ['getStack'] }),
        queryClient.invalidateQueries({ queryKey: ['getStackConfig'] }),
        queryClient.invalidateQueries({ queryKey: ['listStacks'] }),
      ]);
    },
  };
}

export const stopAction: ActionConfig<StackView, 'stopStacks'> = {
  key: 'stop',
  type: 'command',
  icon: Ban,
  isVisible: isStandaloneStack,
  mutateKey: 'stopStacks',
  useVariables,
  canExecute: (r) => {
    return everyStack(r, (x) => canControl(x, StackReleaseStatus.Healthy, StackReleaseStatus.Paused));
  },
};

export const pauseAction: ActionConfig<StackView, 'pauseStacks' | 'resumeStacks'> = {
  key: 'pauseToggle',
  type: 'toggle',
  isVisible: isStandaloneStack,
  primary: {
    title: 'Pause',
    icon: Pause,
    mutateKey: 'pauseStacks',
    useVariables,
    canExecute: (r) => {
      return everyStack(r, (x) => canControl(x, StackReleaseStatus.Healthy));
    },
  },
  secondary: {
    title: 'Resume',
    icon: StepForward,
    mutateKey: 'resumeStacks',
    useVariables,
    canExecute: (r) => {
      return everyStack(r, (x) => canControl(x, StackReleaseStatus.Paused));
    },
  },
};

const { dropdown, group } = createActionsBuilder<StackView>()
  .addAction(deployAction)
  .addAction(syncAction)
  .addAction(startAction)
  .addAction(stopAction)
  .addAction(pauseAction)
  .addAction({
    key: 'details',
    type: 'command',
    separatorBefore: true,
    icon: Eye,
    useHandler: ({ resources }) => {
      const navigate = useNavigate();
      const selected = Array.isArray(resources) ? resources[0] : resources;
      const multiSelect = Array.isArray(resources) && resources.length > 1;
      const canExecute = !!selected && !multiSelect;

      return {
        canExecute,
        isPending: false,
        run: () => {
          if (!canExecute || !selected) return;
          navigate(`/stacks/edit/${selected.id}/`);
        },
      };
    },
  })
  .addAction({
    key: 'delete',
    type: 'command',
    icon: Trash,
    mutateKey: 'deleteStacks',
    canExecute: () => true,
    separatorBefore: true,
    confirm: true,
    confirmationDescription:
      'Deletes the selected stacks. On offline platforms, containers, services and networks remain and must be removed manually.',
    destructive: true,
    resourceType: 'Stack',
    useVariables,
  })
  .build();

const canApplyStackDrift = (policy: StackDriftPolicy | null | undefined, drift: StackDrift): boolean => {
  if (!policy || policy.mode === StackDriftMode.Disabled) return false;

  switch (drift.$type) {
    case 'ContainerStopped':
    case 'ContainerPaused':
      return true;
    case 'ExtraContainer':
      return policy.removeExtraContainers;
    default:
      return false;
  }
};

export const hasActionableStackDrift = (
  stack: StackView | null | undefined,
  report: StackDriftReport | null | undefined,
): boolean =>
  !!stack &&
  !!report &&
  report.hasDrift &&
  !report.hasStructuralDrift &&
  report.drifts.some((drift) => canApplyStackDrift(stack.driftPolicy, drift));

export const getStackReconciliationToast = (
  result: StackReconciliationResult,
): { kind: 'success' | 'warning' | 'info' | 'error'; title: string; description?: string } => {
  if (result.status === StackReconciliationStatus.Reconciled) {
    return {
      kind: 'success',
      title: 'Stack drift reconciled',
    };
  }

  if (result.status === StackReconciliationStatus.NoDrift) {
    return {
      kind: 'info',
      title: 'No drift detected',
    };
  }

  if (result.status === StackReconciliationStatus.RequiresReapply) {
    return {
      kind: 'warning',
      title: 'Reapply required',
      description: 'This drift changes stack structure and cannot be safely reconciled.',
    };
  }

  if (result.actions.length === 0 && result.beforeReport.hasAutoFixableDrift) {
    return {
      kind: 'warning',
      title: 'No permitted repair is available',
      description: 'Extra-container removal requires explicit opt-in in Config.',
    };
  }

  if (result.status === StackReconciliationStatus.Failed) {
    return {
      kind: 'error',
      title: 'Stack drift reconciliation failed',
    };
  }

  return {
    kind: 'warning',
    title: 'Stack drift partially reconciled',
  };
};

const { details, delete: deleteDropdown, ...primaryDropdown } = dropdown;

export const StackDropdownActions: typeof dropdown = {
  ...primaryDropdown,
  duplicate: ({ resource }) => <DuplicateWorkloadAction resources={resource} kind={ResourceCopyKind.Stack} submenu />,
  details,
  delete: deleteDropdown,
};
export const StackGroupActions: typeof group = {
  duplicate: ({ resources }) => <DuplicateWorkloadAction resources={resources} kind={ResourceCopyKind.Stack} />,
  ...group,
};
