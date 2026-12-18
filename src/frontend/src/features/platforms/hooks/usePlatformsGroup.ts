import { resourceQueryKey } from '@/api/dispatch';
import { hashKey, useQueryClient } from '@tanstack/react-query';
import { useCollectionStructuralSharing } from '@/hooks/useQueryReconciliation';
import { useCollectionScope } from '@/hooks/useCollectionScope';
import { applyPlatformStats } from '../platform-stats';
import { useCollectionRows } from '@/hooks/useCollectionRows';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { use, useCallback, useEffect } from 'react';
import { PlatformView } from '@/api/generated/api.types';
import { RealtimeConnection } from '@/lib/realtime-connection';
import { PlatformStatsBatchView } from '@/api/types';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { useRead } from '@/lib/hooks';
import { useResourceTagFilter } from '@/features/tags/components';

const inventoryKey = hashKey(resourceQueryKey('listPlatforms'));

type UsePlatformsGroupOptions = {
  useTagFilter?: boolean;
};

export const usePlatformsGroup = ({ useTagFilter = true }: UsePlatformsGroupOptions = {}) => {
  const { selectedTagNames, filterReady } = useResourceTagFilter(useTagFilter);
  const shell = useTagFilter && !selectedTagNames.length ? use(PlatformInventoryContext) : undefined;
  const retryJoin = shell?.retryPlatformsJoin;
  useEffect(() => {
    if (filterReady) retryJoin?.();
  }, [filterReady, retryJoin]);
  const collection = usePlatformCollection(selectedTagNames, filterReady, shell?.platformsLive);
  return shell ? { ...collection, platformsMessage: shell.platforms, isConnected: shell.platformsLive } : collection;
};

const usePlatformCollection = (selectedTagNames: string[], enabled: boolean, shellLive?: boolean) => {
  const { groupName, readArgs } = useCollectionScope('platforms', selectedTagNames);
  const structuralSharing = useCollectionStructuralSharing(groupName);
  const { data, isSuccess, dataUpdatedAt, isLoading, error, refetch, isFetching } = useRead('listPlatforms', readArgs, {
    enabled,
    // A route switching back from a tag filter also changes its query key.
    staleTime: shellLive ? Infinity : 0,
    structuralSharing,
  });
  // Other screens can start or supersede the same list request between renders.
  const client = useQueryClient();
  const currentRead = useCallback(() => client.getQueryCache().get(inventoryKey)?.promise, [client]);
  const capabilities = data?.data.capabilities;
  const snapshot = data?.data.platforms;
  const reload = useCallback(async () => {
    const result = await refetch();
    return result.isSuccess ? result.data.data.platforms : undefined;
  }, [refetch]);
  const {
    rows: platforms,
    onEvent: update,
    onDelete: handlePlatformDeleted,
    onJoinedGroup,
    onCollectionSnapshot,
    transformRows: setPlatforms,
  } = useCollectionRows(snapshot, groupName, reload, isSuccess ? dataUpdatedAt : undefined, {
    currentRead: groupName === 'platforms' && shellLive === undefined ? currentRead : undefined,
  });
  const handlePlatformsUpdated = useCallback(
    (rows: PlatformView[]) => {
      setPlatforms(() => rows);
    },
    [setPlatforms],
  );

  const handlePlatformUpdated = useCallback(
    (platform: PlatformView) => {
      update(platform, 'create');
    },
    [update],
  );

  const handlePlatformStatsUpdated = useCallback(
    (stats: PlatformStatsBatchView) => {
      setPlatforms((current) => {
        if (!current) return current;
        const index = current.findIndex((platform) => platform.id === stats.platformId);
        if (index < 0) return current;
        const updated = applyPlatformStats(current[index], stats);
        if (updated === current[index]) return current;
        const rows = [...current];
        rows[index] = updated;
        return rows;
      });
    },
    [setPlatforms],
  );

  const setupEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      hubConnection.on('PlatformsUpdated', handlePlatformsUpdated);
      hubConnection.on('PlatformUpdated', handlePlatformUpdated);
      hubConnection.on('PlatformsDeleted', handlePlatformDeleted);
      hubConnection.on('PlatformStatsUpdated', handlePlatformStatsUpdated);
    },
    [handlePlatformsUpdated, handlePlatformUpdated, handlePlatformDeleted, handlePlatformStatsUpdated],
  );

  const removeEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      hubConnection.off('PlatformsUpdated', handlePlatformsUpdated);
      hubConnection.off('PlatformUpdated', handlePlatformUpdated);
      hubConnection.off('PlatformsDeleted', handlePlatformDeleted);
      hubConnection.off('PlatformStatsUpdated', handlePlatformStatsUpdated);
    },
    [handlePlatformsUpdated, handlePlatformUpdated, handlePlatformDeleted, handlePlatformStatsUpdated],
  );

  const { isConnected, retryJoin } = useRealtimeGroup({
    enabled: enabled && shellLive === undefined,
    retryJoinOnce: groupName === 'platforms',
    onJoinedGroup,
    onCollectionSnapshot,
    groupName,
    setupEventListeners,
    removeEventListeners,
  });

  return {
    isConnected,
    retryJoin,
    groupName,
    error,
    refetch,
    isFetching,
    platformsMessage: platforms,
    capabilities,
    isLoading,
    selectedTagNames,
  };
};
