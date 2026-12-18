import { useMutationState } from '@tanstack/react-query';
import type { UseMutateVariables } from '@/api/types';
import { useMemo } from 'react';
import { useParams } from 'react-router';
import { AlertFeedContext, ApplicationInfoContext, PlatformContext, PlatformInventoryContext } from './app-context';
import { RealtimeProvider } from './realtime-provider';
import { useRead } from '../hooks';
import { usePlatformsGroup } from '@/features/platforms/hooks/usePlatformsGroup';
import { useAlertEventsGroup } from '@/features/alerters/alert-events/hooks/useAlertEventsGroup';

const PlatformProvider: React.FC<React.PropsWithChildren> = ({ children }) => {
  const { platformId, type, id } = useParams();
  const selectedPlatformId = platformId ?? (type === 'platforms' ? id : undefined);
  // The app shell also observes the selected Platform outside the detail page.
  const deletingPlatforms = useMutationState({
    filters: {
      mutationKey: ['deletePlatforms'],
      predicate: ({ state }) => state.status === 'pending' || state.status === 'success',
    },
    select: ({ state }) => (state.variables as UseMutateVariables<'deletePlatforms'>).data.ids,
  });
  const deleting = !!selectedPlatformId && deletingPlatforms.some((ids) => ids.includes(selectedPlatformId));
  const {
    data: platformData,
    isLoading: platformIsLoading,
    error,
    refetch,
    isFetching,
  } = useRead('getPlatfom', { id: selectedPlatformId }, { subscribed: !deleting });
  const {
    platformsMessage,
    isLoading: platformsIsLoading,
    isConnected: platformsLive,
    retryJoin: retryPlatformsJoin,
  } = usePlatformsGroup({ useTagFilter: false });
  const inventory = useMemo(
    () => ({ platforms: platformsMessage, platformsLive, retryPlatformsJoin, isLoading: platformsIsLoading }),
    [platformsMessage, platformsLive, retryPlatformsJoin, platformsIsLoading],
  );
  const selected =
    (selectedPlatformId ? platformsMessage?.find((platform) => platform.id === selectedPlatformId) : undefined) ??
    platformData?.data;
  const currentPlatform = useMemo(
    () =>
      selected?.id === undefined
        ? undefined
        : {
            id: selected?.id,
            name: selected?.name,
            type: selected?.type,
            status: selected?.status,
            capabilities: selected?.capabilities,
            cpuCount: selected?.cpuCount,
            memTotal: selected?.memTotal,
          },
    [
      selected?.id,
      selected?.name,
      selected?.type,
      selected?.status,
      selected?.capabilities,
      selected?.cpuCount,
      selected?.memTotal,
    ],
  );
  const platformState = useMemo(
    () => ({
      isLoading: platformIsLoading || platformsIsLoading,
      platformRead: { error, refetch, isFetching },
      currentPlatform,
    }),
    [platformIsLoading, platformsIsLoading, currentPlatform, error, refetch, isFetching],
  );

  return (
    <PlatformInventoryContext value={inventory}>
      <PlatformContext value={platformState}>{children}</PlatformContext>
    </PlatformInventoryContext>
  );
};

const AlertFeedProvider: React.FC<React.PropsWithChildren> = ({ children }) => {
  const feed = useAlertEventsGroup();
  return <AlertFeedContext value={feed}>{children}</AlertFeedContext>;
};

export const AppProvider: React.FC<React.PropsWithChildren> = ({ children }) => {
  const { data: applicationInfo } = useRead('getApplicationInfo', undefined, { staleTime: Infinity });

  return (
    <RealtimeProvider realtimeTransport={applicationInfo?.data.realtimeTransport}>
      <ApplicationInfoContext value={applicationInfo?.data}>
        <AlertFeedProvider>
          <PlatformProvider>{children}</PlatformProvider>
        </AlertFeedProvider>
      </ApplicationInfoContext>
    </RealtimeProvider>
  );
};
