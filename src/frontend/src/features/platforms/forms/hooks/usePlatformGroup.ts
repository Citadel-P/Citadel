import { mergePlatformIoSample } from '../../platform-io';
import { useRead } from '@/lib/hooks';
import { RealtimeConnection } from '@/lib/realtime-connection';
import { useCallback, useMemo, useState } from 'react';
import { normalizePlatform } from '../../hooks/usePlatformsGroup';
import { PlatformView } from '@/api/generated/api.types';
import { PlatformStatsBatchView } from '@/api/types';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';

export const usePlatformGroup = (id: string, refetchOnMount = true) => {
  const args = useMemo(() => ({ id }), [id]);
  const { data, isLoading, error, refetch, isFetching } = useRead('getPlatfom', args, {
    enabled: Boolean(id),
    refetchOnMount,
  });
  const snapshot = data?.data;
  const [lastSnapshot, setLastSnapshot] = useState(snapshot);
  const [platform, setPlatform] = useState(() => (snapshot ? normalizePlatform(snapshot) : undefined));

  // Apply the HTTP snapshot before the form renders with the completed query status.
  if (snapshot && snapshot !== lastSnapshot) {
    setLastSnapshot(snapshot);
    setPlatform(normalizePlatform(snapshot));
  }

  const handlePlatformUpdated = useCallback(
    (updated: PlatformView) => {
      const normalized = normalizePlatform(updated);
      if (normalized.id !== id) return;

      setPlatform(normalized);
    },
    [id],
  );

  const handlePlatformStatsUpdated = useCallback(
    (stats: PlatformStatsBatchView) => {
      if (stats.platformId !== id) return;

      setPlatform((current) => {
        if (!current || current.id !== stats.platformId) return current;

        const next = { ...current };
        const previous = next.stats?.[0];
        const merged = mergePlatformIoSample(previous, stats.stat, stats.ioOnly ? stats.ioNodeId : undefined);
        if (merged === previous) return current;
        next.stats = [merged];
        if (stats.ioOnly) return next;
        next.networkCount = stats.networkCount;
        next.volumeCount = stats.volumeCount;
        next.imageCount = stats.imageCount;
        next.memTotal = stats.memTotal;

        if (next.platformDescriptor?.$type === 'Docker') {
          const descriptor = {
            ...next.platformDescriptor,
            $type: 'Docker' as const,
          };

          descriptor.containerCount = stats.containerCount;
          descriptor.containersRunning = stats.containersRunning;
          descriptor.containersPaused = stats.containersPaused;
          descriptor.containersStopped = stats.containersStopped;
          descriptor.imageUsedBytes = stats.imageUsedBytes;
          descriptor.volumeUsedBytes = stats.volumeUsedBytes;

          next.platformDescriptor = descriptor;
        }

        return next;
      });
    },
    [id],
  );

  const setupEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      hubConnection.on('PlatformUpdated', handlePlatformUpdated);
      hubConnection.on('PlatformStatsUpdated', handlePlatformStatsUpdated);
    },
    [handlePlatformUpdated, handlePlatformStatsUpdated],
  );

  const removeEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      hubConnection.off('PlatformUpdated', handlePlatformUpdated);
      hubConnection.off('PlatformStatsUpdated', handlePlatformStatsUpdated);
    },
    [handlePlatformUpdated, handlePlatformStatsUpdated],
  );

  useRealtimeGroup({
    groupName: 'platforms',
    skip: !id,
    setupEventListeners,
    removeEventListeners,
  });

  return { error, refetch, isFetching, platform, isLoading };
};
