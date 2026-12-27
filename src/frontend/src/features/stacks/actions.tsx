import { editAction, singleSelection } from '@/components/custom/resource-actions';
import { DuplicateWorkloadAction } from '@/components/custom/resource-copies/duplicate-actions';
import { ResourceCopyKind } from '@/api/generated/api.types';
import { Eye, Trash, RotateCw, type LucideIcon } from 'lucide-react';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { Ban, Pause, Play, RefreshCw, Rocket, StepForward } from 'lucide-react';
import { useTaskSheet } from '@/lib/atoms';
import { firstDeployHint } from '@/lib/workload-apply';
import { ActionConfig, type CommandAction, ToggleAction } from '@/components/custom/actions-builder';
import { useActionMutation, useRead } from '@/lib/hooks';
import { showPolicyFindingsToast } from '@/lib/policy-action-feedback';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import {
  StackSource,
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

const hasStatus = (resource: StackView, ...statuses: StackReleaseStatus[]) => statuses.includes(resource.status);

const managedStack = (resources: StackView | StackView[]) =>
  everyStack(resources, (stack) => stack.stackSource !== StackSource.Host);
const isStandaloneStack = (resources: StackView | StackView[]) =>
  everyStack(resources, (stack) => stack.platformType !== PlatformType.DockerSwarm);

// A linked project can contain both stopped and running members even on
// its Created revision. Core checks every approved ID for a single Stack.
const approvedMembers = (resources: StackView | StackView[]) =>
  !Array.isArray(resources) &&
  resources.stackSource === StackSource.Host &&
  resources.capabilities?.canExecute === true &&
  isStandaloneStack(resources);
const stateActionsVisible = (resources: StackView | StackView[]) =>
  approvedMembers(resources) || (managedStack(resources) && isStandaloneStack(resources));

type StateMutation = 'startStacks' | 'stopStacks' | 'pauseStacks' | 'resumeStacks' | 'restartStacks';

function stateAction(
  key: string,
  icon: LucideIcon,
  mutateKey: StateMutation,
  ...statuses: StackReleaseStatus[]
): CommandAction<StackView, StateMutation> {
  return {
    key,
    icon,
    mutateKey,
    type: 'command',
    isVisible: stateActionsVisible,
    useVariables,
    requiredCapabilities: ['canExecute'],
    confirm: approvedMembers,
    confirmationDescription:
      'Citadel checks the approved container IDs and installed mounts before each action. Pending source changes stay on disk. A failure may leave some containers changed.',
    canExecute: (resources) =>
      everyStack(
        resources,
        (stack) =>
          !isProcessing(stack) &&
          (approvedMembers(resources) || (stack.stackSource !== StackSource.Host && hasStatus(stack, ...statuses))),
      ),
  };
}

const canCheckDrift = (resource: StackView) =>
  resource.platformType !== PlatformType.DockerSwarm &&
  (resource.status === StackReleaseStatus.Healthy || resource.status === StackReleaseStatus.Degraded);

export const deployAction: ToggleAction<StackView, any> = {
  key: 'deployToggle',
  isVisible: managedStack,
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
      const { selected, multiSelect } = singleSelection(resources);

      return {
        canExecute:
          !!selected &&
          selected.stackSource !== StackSource.Host &&
          selected.status !== StackReleaseStatus.Applying &&
          !isProcessing(selected) &&
          !multiSelect,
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
      const { selected, multiSelect } = singleSelection(resources);

      return {
        isPending: selected?.status === StackReleaseStatus.Applying,
        canExecute:
          !!selected &&
          selected.stackSource !== StackSource.Host &&
          selected.status !== StackReleaseStatus.Applying &&
          !isProcessing(selected) &&
          !multiSelect,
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

export const startAction = {
  ...stateAction('start', Play, 'startStacks', StackReleaseStatus.Stopped),
  emphasized: managedStack,
};

export const syncAction: ActionConfig<StackView, any> = {
  key: 'sync',
  title: 'Reconcile drift',
  type: 'command',
  icon: RefreshCw,
  isVisible: (r) => managedStack(r) && isStandaloneStack(r),
  requiredCapabilities: ['canWrite'],
  useHandler: ({ resources, title }) => {
    const queryClient = useQueryClient();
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

      const result = await mutateAsync({ stackId: selected.id });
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

      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ['getStack'] }),
        queryClient.invalidateQueries({ queryKey: ['getStackConfig'] }),
        queryClient.invalidateQueries({ queryKey: ['listStacks'] }),
      ]);
    },
  };
}

export const stopAction = stateAction('stop', Ban, 'stopStacks', StackReleaseStatus.Healthy, StackReleaseStatus.Paused);
const pause = stateAction('pause', Pause, 'pauseStacks', StackReleaseStatus.Healthy);
const resume = stateAction('resume', StepForward, 'resumeStacks', StackReleaseStatus.Paused);
export const pauseAction: ToggleAction<StackView, StateMutation> = {
  key: 'pauseToggle',
  type: 'toggle',
  isVisible: stateActionsVisible,
  predicate: (stack) => stack.stackSource !== StackSource.Host && stack.status === StackReleaseStatus.Paused,
  primary: { ...pause, title: 'Pause' },
  secondary: { ...resume, title: 'Resume' },
};

// A mixed project needs both commands. The release status cannot toggle them.
export const resumeAction = { ...resume, isVisible: approvedMembers };
export const restartAction = { ...stateAction('restart', RotateCw, 'restartStacks'), isVisible: approvedMembers };

export function stackActionBuilder(deploy = deployAction) {
  return createActionsBuilder<StackView>()
    .addAction(deploy)
    .addAction(syncAction)
    .addAction(startAction)
    .addAction(stopAction)
    .addAction(pauseAction)
    .addAction(resumeAction)
    .addAction(restartAction);
}

export const deleteAction: CommandAction<StackView, 'deleteStacks'> = {
  key: 'delete',
  type: 'command',
  icon: Trash,
  mutateKey: 'deleteStacks',
  isVisible: managedStack,
  requiredCapabilities: ['canDelete'],
  separatorBefore: true,
  confirm: true,
  confirmationDescription:
    'Deletes the selected stacks. On offline platforms, containers, services and networks remain and must be removed manually.',
  destructive: true,
  resourceType: 'Stack',
  useVariables,
};

const { dropdown, group } = stackActionBuilder()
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
    managedStack(resource) ? (
      <DuplicateWorkloadAction resources={resource} kind={ResourceCopyKind.Stack} submenu />
    ) : null,
  details,
  delete: deleteDropdown,
};
export const StackGroupActions: typeof group = {
  duplicate: ({ resources }) =>
    managedStack(resources) ? <DuplicateWorkloadAction resources={resources} kind={ResourceCopyKind.Stack} /> : null,
  ...group,
};
