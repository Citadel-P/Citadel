import { editAction, singleSelection } from '@/components/custom/resource-actions';
import { DuplicateWorkloadAction } from '@/components/custom/resource-copies/duplicate-actions';
import { ResourceCopyKind, StackSource } from '@/api/generated/api.types';
import { Eye, Trash } from 'lucide-react';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { Ban, Pause, Play, RefreshCw, Rocket, StepForward } from 'lucide-react';
import { useTaskSheet } from '@/lib/atoms';
import { firstDeployHint } from '@/lib/workload-apply';
import { ActionConfig, CommandAction, ToggleAction } from '@/components/custom/actions-builder';
import { useActionMutation, useRead } from '@/lib/hooks';
import { showPolicyFindingsToast } from '@/lib/policy-action-feedback';
import { useStackReconciliation } from '@/hooks/useWorkloadReconciliation';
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
  StackView,
  PlatformType,
  LicenseCapability,
} from '@/api/generated/api.types';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import {
  hasStackUpdateAvailable,
  getStackUpdateCheckDisabledReason,
  getStackGitUpdateState,
  getStackImageUpdateCheckMessage,
  getStackImageUpdateStates,
  getStackGitWarning,
} from './update-status';

export const useVariables = (resources: StackView | StackView[]) => ({
  data: Array.isArray(resources) ? resources.map((r) => r.id) : [resources.id],
});

export const isProcessing = (resource: StackView) => resource.controlState === ResourceControlState.Processing;

const everyStack = (resources: StackView | StackView[], predicate: (resource: StackView) => boolean) =>
  Array.isArray(resources) ? resources.every(predicate) : predicate(resources);

export const managedSource = (resources: StackView | StackView[]) =>
  everyStack(resources, (stack) => stack.stackSource !== StackSource.Host);

const hasStatus = (resource: StackView, ...statuses: StackReleaseStatus[]) => statuses.includes(resource.status);

const canControl = (resource: StackView, ...statuses: StackReleaseStatus[]) =>
  resource.platformType !== PlatformType.DockerSwarm && hasStatus(resource, ...statuses) && !isProcessing(resource);

const isStandaloneStack = (resources: StackView | StackView[]) =>
  everyStack(resources, (resource) => resource.platformType !== PlatformType.DockerSwarm);

const canCheckDrift = (resource: StackView) =>
  !resource.needsSopsCredential &&
  resource.hasApplied &&
  resource.platformType !== PlatformType.DockerSwarm &&
  (resource.status === StackReleaseStatus.Healthy || resource.status === StackReleaseStatus.Degraded);

// Docker can report Healthy or Failed before Citadel has deployed anything.
// Only a redeploy should request forced container recreation.
export const isFirstStackDeploy = (stack: StackView) =>
  stack.status === StackReleaseStatus.Created ||
  (stack.hasApplied === false && stack.status !== StackReleaseStatus.Applying);

export function firstStackDeployHint(stack: StackView) {
  if (stack.needsSopsCredential) return;
  if (
    stack.imported &&
    !stack.hasPendingDesiredChanges &&
    !(stack.spec?.$type === 'Host' && stack.spec.changedFiles?.length)
  )
    return;
  return firstDeployHint(stack);
}

export const deployAction: ToggleAction<StackView, any> = {
  key: 'deployToggle',
  isVisible: managedSource,
  type: 'toggle',
  predicate: (r: StackView) => !isFirstStackDeploy(r),
  primary: {
    title: 'Deploy',
    icon: Rocket,
    pendingHint: firstStackDeployHint,
    emphasized: (resource) => !resource.needsSopsCredential && resource.imported && hasStackUpdateAvailable(resource),
    confirm: true,
    resourceType: 'Stack',
    requiredCapabilities: ['canRead', 'canApply'],
    useHandler: ({ resources }) => {
      const { open: openSheet } = useTaskSheet('Stack');
      const { selected, multiSelect } = singleSelection(resources);

      return {
        canExecute:
          !!selected &&
          !selected.needsSopsCredential &&
          selected.status !== StackReleaseStatus.Applying &&
          !isProcessing(selected) &&
          !multiSelect,
        disabledReason: selected?.needsSopsCredential ? 'Connect a SOPS credential in Bindings first.' : undefined,
        run: () =>
          openSheet({
            kind: 'stack',
            payload: { id: selected.id, name: selected.name, platformName: selected.platformName },
          }),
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
      const { selected, multiSelect } = singleSelection(resources);

      return {
        isPending: selected?.status === StackReleaseStatus.Applying,
        canExecute:
          !!selected &&
          !selected.needsSopsCredential &&
          selected.status !== StackReleaseStatus.Applying &&
          !isProcessing(selected) &&
          !multiSelect,
        disabledReason: selected?.needsSopsCredential ? 'Connect a SOPS credential in Bindings first.' : undefined,
        run: () =>
          openSheet({
            kind: 'stack',
            payload: {
              id: selected.id,
              name: selected.name,
              platformName: selected.platformName,
              recreate: selected.platformType !== PlatformType.DockerSwarm,
            },
          }),
      };
    },
  },
};

function useStateReconciliation({ resources }: { resources: StackView | StackView[] }) {
  const reconcile = useStackReconciliation();
  const { data } = useVariables(resources);
  return () => reconcile(data);
}

export const startAction: ActionConfig<StackView, 'startStacks'> = {
  key: 'start',
  type: 'command',
  emphasized: true,
  icon: Play,
  isVisible: isStandaloneStack,
  requiredCapabilities: ['canExecute'],
  mutateKey: 'startStacks',
  useSettledHandler: useStateReconciliation,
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
  requiredCapabilities: ['canExecute'],
  useHandler: ({ resources, title }) => {
    const reconcile = useStackReconciliation();
    const { selected, multiSelect } = singleSelection(resources);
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
      disabledReason: selected?.needsSopsCredential
        ? 'Connect a SOPS credential in Bindings first.'
        : selected?.imported
          ? 'Deploy this stack before repairing drift.'
          : !licensed
            ? 'An active Operational Guardrails license is required.'
            : undefined,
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

        const result = await mutateAsync({ stackId: selected.id }).finally(() => reconcile([selected.id]));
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
      },
    };
  },
};

export function useStackUpdateCheck(resources: StackView | StackView[]) {
  const reconcile = useStackReconciliation();
  const { selected, multiSelect } = singleSelection(resources);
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

      const result = await mutateAsync({ stackId: selected.id }).finally(() => reconcile([selected.id], 'updates'));
      const updated = result.data;

      const gitState = getStackGitUpdateState(updated);
      if (gitState?.remoteCommitSha && gitState.remoteCommitSha !== gitState.currentCommitSha) {
        const warning = getStackGitWarning(gitState);
        if (warning) {
          toast.warning(warning.title, { description: warning.description });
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
    },
  };
}

export const stopAction: ActionConfig<StackView, 'stopStacks'> = {
  key: 'stop',
  type: 'command',
  icon: Ban,
  isVisible: isStandaloneStack,
  requiredCapabilities: ['canExecute'],
  mutateKey: 'stopStacks',
  useSettledHandler: useStateReconciliation,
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
    requiredCapabilities: ['canExecute'],
    mutateKey: 'pauseStacks',
    useSettledHandler: useStateReconciliation,
    useVariables,
    canExecute: (r) => {
      return everyStack(r, (x) => canControl(x, StackReleaseStatus.Healthy));
    },
  },
  secondary: {
    title: 'Resume',
    icon: StepForward,
    requiredCapabilities: ['canExecute'],
    mutateKey: 'resumeStacks',
    useSettledHandler: useStateReconciliation,
    useVariables,
    canExecute: (r) => {
      return everyStack(r, (x) => canControl(x, StackReleaseStatus.Paused));
    },
  },
};

export const removingBlocked = (stack: StackView) =>
  isProcessing(stack) || hasStatus(stack, StackReleaseStatus.Applying, StackReleaseStatus.Pending);

export const deleteAction: CommandAction<StackView, 'deleteStacks'> = {
  key: 'delete',
  type: 'command',
  icon: Trash,
  mutateKey: 'deleteStacks',
  useSettledHandler: useStackReconciliation,
  separatorBefore: true,
  confirm: true,
  confirmationDescription:
    'Deletes the selected Stacks and removes their containers or services and eligible networks. Volumes and host files are preserved. On offline platforms, Docker resources remain.',
  destructive: true,
  resourceType: 'Stack',
  canExecute: (resources) => everyStack(resources, (stack) => !removingBlocked(stack)),
  useVariables,
};

const { dropdown, group } = createActionsBuilder<StackView>()
  .addAction(deployAction)
  .addAction(syncAction)
  .addAction(startAction)
  .addAction(stopAction)
  .addAction(pauseAction)
  .addAction({ ...editAction((id) => `/stacks/edit/${id}/`), key: 'details', separatorBefore: true, icon: Eye })
  .addAction(deleteAction)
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
  !stack.needsSopsCredential &&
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
  duplicate: ({ resource }) =>
    managedSource(resource) ? (
      <DuplicateWorkloadAction resources={resource} kind={ResourceCopyKind.Stack} submenu />
    ) : null,
  details,
  delete: deleteDropdown,
};
export const StackGroupActions: typeof group = {
  duplicate: ({ resources }) =>
    managedSource(resources) ? <DuplicateWorkloadAction resources={resources} kind={ResourceCopyKind.Stack} /> : null,
  ...group,
};
