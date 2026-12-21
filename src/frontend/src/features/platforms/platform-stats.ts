import { PlatformStatus, type DockerPlatformDescriptor, type PlatformView } from '@/api/generated/api.types';
import type { PlatformStatsBatchView } from '@/api/types';
import { toFixedNumber } from '@/lib/utils';
import { mergePlatformIoSample } from './platform-io';

export function platformUsage(platform: PlatformView, metric: 'cpuUsage' | 'memoryUsage') {
  const value = platform.stats?.[0]?.[metric];
  if (platform.status !== PlatformStatus.Online || value == null || !Number.isFinite(value) || value < 0) return null;
  return Number(toFixedNumber(value));
}

export function applyPlatformStats(platform: PlatformView, batch: PlatformStatsBatchView): PlatformView {
  if (platform.id !== batch.platformId) return platform;
  const previous = platform.stats?.[0];
  const sample = mergePlatformIoSample(previous, batch.stat, batch.ioNodeId);
  if (sample === previous) return platform;
  const next = { ...platform, stats: [sample] };
  return batch.ioOnly ? next : withCounters(next, batch, batch);
}

export function mergePlatformStats(incoming: PlatformView, previous: PlatformView): PlatformView {
  const latest = previous.stats?.[0];
  if (!latest || latest.created <= (incoming.stats?.[0]?.created ?? 0)) return incoming;
  const docker = previous.platformDescriptor?.$type === 'Docker' ? previous.platformDescriptor : undefined;
  return withCounters({ ...incoming, stats: previous.stats }, previous, docker);
}

function withCounters(
  platform: PlatformView,
  counters: Pick<PlatformView, 'networkCount' | 'volumeCount' | 'imageCount' | 'memTotal'>,
  docker?: DockerPlatformDescriptor,
): PlatformView {
  const { networkCount, volumeCount, imageCount, memTotal } = counters;
  const next = { ...platform, networkCount, volumeCount, imageCount, memTotal };
  if (docker && platform.platformDescriptor?.$type === 'Docker') {
    next.platformDescriptor = {
      ...platform.platformDescriptor,
      containerCount: docker.containerCount,
      containersRunning: docker.containersRunning,
      containersPaused: docker.containersPaused,
      containersStopped: docker.containersStopped,
    };
    if (docker.imageUsedBytes !== undefined) next.platformDescriptor.imageUsedBytes = docker.imageUsedBytes;
    if (docker.volumeUsedBytes !== undefined) next.platformDescriptor.volumeUsedBytes = docker.volumeUsedBytes;
  }
  return next;
}
