import { parseCitadelDate } from '@/lib/date-time';
import {
  AutoUpdateStatus,
  ImageUpdateState,
  RecreateStackOnNewCommitState,
  ResourceControlState,
  StackGitChange,
  StackReleaseStatus,
  StackSource,
  StackView,
} from '@/api/generated/api.types';

const appliedStatuses = [
  StackReleaseStatus.Healthy,
  StackReleaseStatus.Degraded,
  StackReleaseStatus.Stopped,
  StackReleaseStatus.Paused,
];

// Source is recorded before Docker runs and may describe an unsuccessful attempt.
export const getDeployedStackCommit = (stack: StackView) =>
  !stack.imported && appliedStatuses.includes(stack.status) ? stack.source?.resolvedCommitSha : undefined;

export const canCheckStackUpdates = (stack: StackView | null | undefined): boolean =>
  getStackUpdateCheckDisabledReason(stack) === undefined;

export const getStackUpdateCheckDisabledReason = (stack: StackView | null | undefined): string | undefined => {
  if (!stack) return 'Select a stack to check for updates.';
  if ((stack.hasApplied === false && !stack.imported) || stack.status === StackReleaseStatus.Created) {
    return 'Apply this stack before checking for updates.';
  }
  if (stack.controlState === ResourceControlState.Processing) {
    return 'Wait for the current stack operation to finish.';
  }

  if (!appliedStatuses.includes(stack.status)) {
    return 'The current stack state does not support update checks.';
  }

  if (stack.stackSource === StackSource.Git) {
    const spec = stack.spec?.$type === 'Git' ? stack.spec : null;
    const source = stack.source;
    if (stack.imported) {
      return stack.importedGitCommit
        ? undefined
        : 'This stack has no matching Git revision to compare. Deploy to establish one.';
    }
    const hasMatchingAppliedCommit =
      stack.catalogGit?.hasMatchingAppliedCommit ??
      (!!spec &&
        source?.sourceType === StackSource.Git &&
        source.gitRepositoryId === spec.gitRepoId &&
        source.branch === spec.branch &&
        !!source.resolvedCommitSha?.trim());

    if (!hasMatchingAppliedCommit) {
      return 'Redeploy this stack once so Citadel has an applied Git commit to compare.';
    }
  }

  return undefined;
};

export const getStackImageUpdateStates = (stack: StackView): ImageUpdateState[] =>
  stack.stackUpdateState?.recreateStackOnNewImageState?.autoUpdateStates ?? [];

export type StackImageUpdateCheckMessage = {
  kind: 'info' | 'success';
  title: string;
  description: string;
};

export const getStackImageUpdateCheckMessage = (stack: StackView): StackImageUpdateCheckMessage => {
  const states = getStackImageUpdateStates(stack);
  const updateCount = states.filter((state) => state.updateAvailable).length;
  if (states.length === 0) {
    return {
      kind: 'info',
      title: 'No service images checked',
      description: 'There are no supported tagged service images to check.',
    };
  }

  if (updateCount > 0) {
    return {
      kind: 'info',
      title: 'Updates available',
      description: `${
        updateCount === 1 ? '1 service image has a newer digest.' : `${updateCount} service images have newer digests.`
      } ${stack.imported ? 'Deploy' : 'Redeploy'} the stack to apply the ${updateCount === 1 ? 'change' : 'changes'}.`,
    };
  }

  return {
    kind: 'success',
    title: 'Stack images are up to date',
    description: 'No newer service image digest was found.',
  };
};

export const getStackGitWarning = (state: RecreateStackOnNewCommitState | null) => {
  switch (state?.change) {
    case StackGitChange.MissingConfiguration:
      return {
        title: 'Git configuration file missing',
        description:
          'A required Compose or environment file is missing. Restore it in Git or update the file path before redeploying.',
      };
    case StackGitChange.UnsupportedSource:
      return {
        title: 'Unsupported Git source',
        description:
          'Citadel deploys the entire Git tree. Remove symlinks and submodules and keep the tree within 512 files and 12 MiB before redeploying.',
      };
  }
};

const isPinned = (stack: StackView) =>
  stack.spec?.$type === 'Git' ? !!stack.spec.commitSha?.trim() : !!stack.catalogGit?.isPinned;

export const getStackGitUpdateState = (stack: StackView): RecreateStackOnNewCommitState | null => {
  if (isPinned(stack)) return null;
  const state = stack.stackUpdateState;
  if (!state || !('recreateStackOnNewCommitState' in state)) return null;

  const gitState = state.recreateStackOnNewCommitState;
  const currentCommitSha = stack.imported
    ? stack.importedGitCommit
    : getDeployedStackCommit(stack) || gitState?.currentCommitSha;
  if (!gitState || !currentCommitSha) return null;
  if (!gitState.remoteCommitSha && !parseCitadelDate(gitState.lastCheckedAt)) return null;
  // A file comparison only describes the revision it was made against.
  return currentCommitSha === gitState.currentCommitSha
    ? gitState
    : { ...gitState, currentCommitSha, change: undefined };
};

export const getStackUpdateStatus = (stack: StackView): AutoUpdateStatus => {
  const gitState = getStackGitUpdateState(stack);
  if (gitState?.remoteCommitSha && gitState.remoteCommitSha !== gitState.currentCommitSha) {
    return AutoUpdateStatus.UpdateAvailable;
  }

  const states = getStackImageUpdateStates(stack);
  if (states.some((state) => state.updateAvailable)) return AutoUpdateStatus.UpdateAvailable;
  // A cached image result cannot confirm the branch after the watch scope changes.
  if (!gitState && (states.length === 0 || (stack.stackSource === StackSource.Git && !isPinned(stack)))) {
    return AutoUpdateStatus.Unknown;
  }
  return AutoUpdateStatus.UpToDate;
};

export const hasStackUpdateAvailable = (stack: StackView | null | undefined): boolean =>
  !!stack && getStackUpdateStatus(stack) === AutoUpdateStatus.UpdateAvailable;

export const getLatestStackUpdateCheckTime = (stack: StackView): number | undefined => {
  const candidates = [
    getStackGitUpdateState(stack)?.lastCheckedAt,
    ...getStackImageUpdateStates(stack).map((state) => state.lastCheckedAt),
  ];

  return candidates
    .map((value) => parseCitadelDate(value)?.getTime() ?? Number.NaN)
    .filter((value) => !Number.isNaN(value))
    .sort((a, b) => b - a)[0];
};
