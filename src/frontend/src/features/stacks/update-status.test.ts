import {
  AutoUpdateStatus,
  ResourceControlState,
  StackReleaseStatus,
  StackSource,
  StackUpdateBehavior,
  StackView,
} from '@/api/generated/api.types';
import {
  canCheckStackUpdates,
  getDeployedStackCommit,
  getStackGitUpdateState,
  getStackUpdateCheckDisabledReason,
  getStackImageUpdateCheckMessage,
  getStackUpdateStatus,
  hasStackUpdateAvailable,
} from './update-status';

describe('Stack update status', () => {
  it.each([StackReleaseStatus.Applying, StackReleaseStatus.Failed, StackReleaseStatus.TimedOut])(
    'does not treat an attempted revision as deployed when the release is %s',
    (status) => {
      const stack = createGitStack('new-commit');
      stack.status = status;
      stack.stackSource = StackSource.Git;
      stack.source = { sourceType: StackSource.Git, resolvedCommitSha: 'new-commit' };
      expect(getDeployedStackCommit(stack)).toBeUndefined();
      expect(getStackGitUpdateState(stack)?.currentCommitSha).toBe('current-commit');
      expect(hasStackUpdateAvailable(stack)).toBe(true);
    },
  );

  it('does not allow update checks before the stack is applied', () => {
    expect(canCheckStackUpdates({ status: StackReleaseStatus.Created } as StackView)).toBe(false);
    expect(canCheckStackUpdates({ status: StackReleaseStatus.Healthy, hasApplied: false } as StackView)).toBe(false);
    expect(
      canCheckStackUpdates({
        status: StackReleaseStatus.Healthy,
        stackSource: StackSource.WebEditor,
      } as StackView),
    ).toBe(true);
    expect(
      canCheckStackUpdates({
        status: StackReleaseStatus.Healthy,
        controlState: ResourceControlState.Processing,
      } as StackView),
    ).toBe(false);
  });

  it.each([StackSource.Host, StackSource.WebEditor])('allows checks on an idle %s import', (stackSource) => {
    const stack = { status: StackReleaseStatus.Healthy, stackSource, hasApplied: false, imported: true } as StackView;
    expect(canCheckStackUpdates(stack)).toBe(true);
    expect(canCheckStackUpdates({ ...stack, controlState: ResourceControlState.Processing })).toBe(false);
  });

  it('uses the reviewed revision for Git imports without presenting a deployed commit', () => {
    const stack = {
      ...createGitStack('new-commit'),
      stackSource: StackSource.Git,
      status: StackReleaseStatus.Healthy,
      hasApplied: false,
      imported: true,
      importedGitCommit: 'current-commit',
    };
    expect(canCheckStackUpdates(stack)).toBe(true);
    expect(getDeployedStackCommit(stack)).toBeUndefined();
    expect(hasStackUpdateAvailable(stack)).toBe(true);
    expect(getStackGitUpdateState({ ...stack, importedGitCommit: null })).toBeNull();
  });

  it('requires a matching commit for a Git stack without an import reference', () => {
    const imported = {
      status: StackReleaseStatus.Healthy,
      controlState: ResourceControlState.Idle,
      stackSource: StackSource.Git,
      spec: {
        $type: 'Git',
        gitRepoId: 'repo-1',
        branch: 'main',
      },
      source: null,
    } as StackView;

    expect(canCheckStackUpdates(imported)).toBe(false);
    expect(getStackUpdateCheckDisabledReason(imported)).toBe(
      'Redeploy this stack once so Citadel has an applied Git commit to compare.',
    );

    expect(
      canCheckStackUpdates({
        ...imported,
        source: {
          sourceType: StackSource.Git,
          gitRepositoryId: 'repo-1',
          branch: 'main',
          resolvedCommitSha: 'abc123',
        },
      } as StackView),
    ).toBe(true);
  });

  it('reports an available service-image update', () => {
    const stack = createStack({
      $type: 'WebEditor',
      recreateStackOnNewImageState: {
        autoUpdateStates: [
          {
            serviceName: 'api',
            imageName: 'example/api:latest',
            currentDigest: 'sha256:old',
            remoteDigest: 'sha256:new',
            lastCheckedAt: '2026-07-26T12:00:00Z',
            updateAvailable: true,
          },
        ],
      },
    });

    expect(getStackUpdateStatus(stack)).toBe(AutoUpdateStatus.UpdateAvailable);
    expect(hasStackUpdateAvailable(stack)).toBe(true);
  });

  it('reports only a relevant newer Git commit as available', () => {
    const current = createGitStack(null);
    const relevant = createGitStack('new-commit');

    expect(getStackUpdateStatus(current)).toBe(AutoUpdateStatus.UpToDate);
    expect(hasStackUpdateAvailable(current)).toBe(false);
    expect(getStackUpdateStatus(relevant)).toBe(AutoUpdateStatus.UpdateAvailable);
    expect(hasStackUpdateAvailable(relevant)).toBe(true);
  });

  it('reports Git stack image updates even when the applied commit is current', () => {
    const stack = createGitStack(null);
    stack.stackUpdateState!.recreateStackOnNewImageState.autoUpdateStates = [createImageState('web', true)];
    expect(getStackUpdateStatus(stack)).toBe(AutoUpdateStatus.UpdateAvailable);
    expect(getStackImageUpdateCheckMessage(stack).kind).toBe('info');
    stack.stackUpdateState!.recreateStackOnNewImageState.autoUpdateStates = [createImageState('web', false)];
    expect(getStackUpdateStatus(stack)).toBe(AutoUpdateStatus.UpToDate);
  });

  it('treats a cleared comparison as unchecked and keeps independent image updates on pinned stacks', () => {
    const stack = createGitStack(null);
    const state = stack.stackUpdateState;
    if (state?.$type !== 'Git') throw new Error('Expected Git fixture');
    state.recreateStackOnNewCommitState.lastCheckedAt = '-262143-01-01T00:00:00Z';
    expect(getStackUpdateStatus(stack)).toBe(AutoUpdateStatus.Unknown);
    stack.spec = {
      $type: 'Git',
      gitRepoId: 'repo',
      branch: 'main',
      commitSha: 'current-commit',
      updateBehavior: StackUpdateBehavior.Disabled,
    };
    state.recreateStackOnNewImageState.autoUpdateStates = [createImageState('web', true)];
    expect(hasStackUpdateAvailable(stack)).toBe(true);
  });

  it('does not use a previous image check as evidence for new watch paths', () => {
    const stack = createGitStack(null);
    stack.stackSource = StackSource.Git;
    stack.catalogGit = { hasMatchingAppliedCommit: true, isPinned: false };
    const state = stack.stackUpdateState;
    if (state?.$type !== 'Git') throw new Error('Expected Git fixture');
    state.recreateStackOnNewCommitState.lastCheckedAt = '-262143-01-01T00:00:00Z';
    state.recreateStackOnNewImageState.autoUpdateStates = [createImageState('web', false)];
    expect(getStackUpdateStatus(stack)).toBe(AutoUpdateStatus.Unknown);
    state.recreateStackOnNewImageState.autoUpdateStates = [createImageState('web', true)];
    expect(getStackUpdateStatus(stack)).toBe(AutoUpdateStatus.UpdateAvailable);
  });

  it('ignores a cached branch update for pinned catalog rows and keeps their image status', () => {
    const stack = createGitStack('old-branch-head');
    stack.stackSource = StackSource.Git;
    stack.catalogGit = { hasMatchingAppliedCommit: true, isPinned: true };
    expect(getStackUpdateStatus(stack)).toBe(AutoUpdateStatus.Unknown);
    stack.stackUpdateState!.recreateStackOnNewImageState.autoUpdateStates = [createImageState('web', false)];
    expect(getStackUpdateStatus(stack)).toBe(AutoUpdateStatus.UpToDate);
    stack.stackUpdateState!.recreateStackOnNewImageState.autoUpdateStates = [createImageState('web', true)];
    expect(hasStackUpdateAvailable(stack)).toBe(true);
  });

  it('excludes an uninitialized state', () => {
    const stack = createStack({
      $type: 'WebEditor',
      recreateStackOnNewImageState: { autoUpdateStates: [] },
    });

    expect(getStackUpdateStatus(stack)).toBe(AutoUpdateStatus.Unknown);
    expect(hasStackUpdateAvailable(stack)).toBe(false);
  });

  it('reports that stack images are current when no update is available', () => {
    const stack = createStack({
      $type: 'WebEditor',
      recreateStackOnNewImageState: {
        autoUpdateStates: [createImageState('api', false), createImageState('worker', false)],
      },
    });

    expect(getStackImageUpdateCheckMessage(stack)).toEqual({
      kind: 'success',
      title: 'Stack images are up to date',
      description: 'No newer service image digest was found.',
    });
  });

  it('reports available updates with redeploy guidance', () => {
    const stack = createStack({
      $type: 'WebEditor',
      recreateStackOnNewImageState: {
        autoUpdateStates: [createImageState('api', true), createImageState('worker', true)],
      },
    });

    expect(getStackImageUpdateCheckMessage(stack)).toEqual({
      kind: 'info',
      title: 'Updates available',
      description: '2 service images have newer digests. Redeploy the stack to apply the changes.',
    });
    expect(getStackImageUpdateCheckMessage({ ...stack, imported: true }).description).toContain('Deploy the stack');
  });
});

const createStack = (stackUpdateState: StackView['stackUpdateState']): StackView => ({ stackUpdateState }) as StackView;

const createGitStack = (remoteCommitSha: string | null): StackView =>
  createStack({
    $type: 'Git',
    recreateStackOnNewImageState: { autoUpdateStates: [] },
    recreateStackOnNewCommitState: {
      currentCommitSha: 'current-commit',
      remoteCommitSha,
      lastCheckedAt: '2026-07-26T12:00:00Z',
    },
  });

const createImageState = (serviceName: string, updateAvailable: boolean) => ({
  serviceName,
  imageName: `example/${serviceName}:latest`,
  currentDigest: 'sha256:current',
  remoteDigest: updateAvailable ? 'sha256:new' : 'sha256:current',
  lastCheckedAt: '2026-07-26T12:00:00Z',
  updateAvailable,
});
