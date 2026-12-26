import { applyPlatformStats } from '../../platform-stats';
import { useRead } from '@/lib/hooks';
import { RealtimeConnection } from '@/lib/realtime-connection';
import { useCallback, useMemo, useState } from 'react';
import { PlatformView } from '@/api/generated/api.types';
import { PlatformStatsBatchView } from '@/api/types';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { useQueryClient } from '@tanstack/react-query';

export const usePlatformGroup = (id: string, refetchOnMount = true) => {
  const client = useQueryClient();
  const args = useMemo(() => ({ id }), [id]);
  const { data, isLoading, error, refetch, isFetching } = useRead('getPlatfom', args, {
    enabled: Boolean(id),
    refetchOnMount,
  });
  const snapshot = data?.data;
  const [lastSnapshot, setLastSnapshot] = useState(snapshot);
  const [platform, setPlatform] = useState(snapshot);

  // Apply the HTTP snapshot before the form renders with the completed query status.
  if (snapshot && snapshot !== lastSnapshot) {
    setLastSnapshot(snapshot);
    setPlatform(snapshot);
  }

  const handlePlatformUpdated = useCallback(
    (updated: PlatformView) => {
      if (updated.id !== id) return;
      // PlatformUpdated carries the full authorized detail. A pending HTTP
      // read must not overwrite the report or reintroduce an earlier count.
      const queryKey = ['getPlatfom', args];
      void client.cancelQueries({ queryKey, exact: true });
      client.setQueryData(queryKey, { data: updated });
      setPlatform(updated);
    },
    [args, client, id],
  );

  const handlePlatformStatsUpdated = useCallback(
    (stats: PlatformStatsBatchView) => {
      if (stats.platformId !== id) return;

      setPlatform((current) => current && applyPlatformStats(current, stats));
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
