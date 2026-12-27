import {
  PlatformType,
  ResourceControlState,
  StackReleaseStatus,
  StackSource,
  StackView,
} from '@/api/generated/api.types';
import { deployAction, pauseAction, startAction, stopAction, syncAction, restartAction, resumeAction } from './actions';

const stack = (platformType: PlatformType) =>
  ({
    name: 'demo',
    platformType,
  }) as StackView;

describe('Stack action visibility', () => {
  it.each([
    ['Start', startAction],
    ['Stop', stopAction],
    ['Pause or resume', pauseAction],
    ['Reconcile drift', syncAction],
  ])('hides the %s action for Swarm Stacks', (_, action) => {
    expect(action.isVisible?.(stack(PlatformType.DockerSwarm))).toBe(false);
  });

  it.each([
    ['Start', startAction],
    ['Stop', stopAction],
    ['Pause or resume', pauseAction],
    ['Reconcile drift', syncAction],
  ])('keeps the %s action for Standalone Stacks', (_, action) => {
    expect(action.isVisible?.(stack(PlatformType.Docker))).toBe(true);
  });
});

describe('Standalone Stack controls', () => {
  const host = {
    ...stack(PlatformType.Docker),
    stackSource: StackSource.Host,
    status: StackReleaseStatus.Created,
    capabilities: { canExecute: true },
  } as StackView;
  const managed = { ...host, stackSource: StackSource.Git, status: StackReleaseStatus.Stopped };
  it('only offers approved actions on one linked project', () => {
    for (const action of [startAction, stopAction, pauseAction, resumeAction, restartAction]) {
      expect(action.isVisible?.(host)).toBe(true);
      expect(action.isVisible?.([managed, host])).toBe(false);
      expect(action.isVisible?.([{ ...host }])).toBe(false);
      expect(action.isVisible?.({ ...host, capabilities: { ...host.capabilities!, canExecute: false } })).toBe(false);
    }
    expect(deployAction.isVisible?.(host)).toBe(false);
    expect(syncAction.isVisible?.(host)).toBe(false);
    expect(startAction.canExecute?.(host)).toBe(true);
    expect(startAction.canExecute?.({ ...host, controlState: ResourceControlState.Processing })).toBe(false);
    expect(pauseAction.predicate?.({ ...host, status: StackReleaseStatus.Paused })).toBe(false);
  });

  it('keeps state restrictions and the pause toggle for Git and Web Editor', () => {
    for (const stackSource of [StackSource.Git, StackSource.WebEditor]) {
      const current = { ...managed, stackSource };
      expect(startAction.canExecute?.(current)).toBe(true);
      expect(stopAction.canExecute?.(current)).toBe(false);
      expect(pauseAction.predicate?.({ ...current, status: StackReleaseStatus.Paused })).toBe(true);
      expect(resumeAction.isVisible?.(current)).toBe(false);
      expect(restartAction.isVisible?.(current)).toBe(false);
    }
  });
});
