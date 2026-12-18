import type { PlatformView } from '@/api/generated/api.types';
import type { PlatformStatsBatchView } from '@/api/types';
import { mergePlatformIoSample } from './platform-io';

export function applyPlatformStats(platform: PlatformView, batch: PlatformStatsBatchView): PlatformView {
  if (platform.id !== batch.platformId) return platform;
  const previous = platform.stats?.[0];
  const sample = mergePlatformIoSample(previous, batch.stat, batch.ioNodeId);
  if (sample === previous) return platform;
  const next = { ...platform, stats: [sample] };
  if (batch.ioOnly) return next;

  next.networkCount = batch.networkCount;
  next.volumeCount = batch.volumeCount;
  next.imageCount = batch.imageCount;
  next.memTotal = batch.memTotal;
  if (platform.platformDescriptor?.$type === 'Docker') {
    next.platformDescriptor = {
      ...platform.platformDescriptor,
      containerCount: batch.containerCount,
      containersRunning: batch.containersRunning,
      containersPaused: batch.containersPaused,
      containersStopped: batch.containersStopped,
    };
    if (batch.imageUsedBytes !== undefined) next.platformDescriptor.imageUsedBytes = batch.imageUsedBytes;
    if (batch.volumeUsedBytes !== undefined) next.platformDescriptor.volumeUsedBytes = batch.volumeUsedBytes;
  }
  return next;
}
