import { useMutationState } from '@tanstack/react-query';
import type { UseMutateVariables } from '@/api/types';
import { useMemo } from 'react';
import { useParams } from 'react-router';
import { AppContext } from './app-context';
import { RealtimeProvider } from './realtime-provider';
import { useRead } from '../hooks';
import { usePlatformsGroup } from '@/features/platforms/hooks/usePlatformsGroup';
import { useAlertEventsGroup } from '@/features/alerters/alert-events/hooks/useAlertEventsGroup';
import { ApplicationInfoView } from '@/api/generated/api.types';

const AppProviderContent: React.FC<{
  children?: React.ReactNode;
  applicationInfo: ApplicationInfoView | undefined;
}> = ({ children, applicationInfo }) => {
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
  } = usePlatformsGroup({ useTagFilter: false });
  const alertEventsGroup = useAlertEventsGroup();

  const currentPlatform = useMemo(() => {
    if (!selectedPlatformId) return platformData?.data;

    const livePlatform = platformsMessage?.find((platform) => platform.id === selectedPlatformId);
    if (livePlatform) return livePlatform;

    return platformData?.data;
  }, [selectedPlatformId, platformsMessage, platformData]);

  const contextValue = useMemo(
    () => ({
      isLoading: platformIsLoading || platformsIsLoading,
      platformRead: { error, refetch, isFetching },
      currentPlatform,
      platforms: platformsMessage,
      platformsLive,
      applicationInfo,
      ...alertEventsGroup,
    }),
    [
      platformIsLoading,
      platformsIsLoading,
      currentPlatform,
      platformsMessage,
      platformsLive,
      applicationInfo,
      alertEventsGroup,
      error,
      refetch,
      isFetching,
    ],
  );
  return <AppContext.Provider value={contextValue}>{children}</AppContext.Provider>;
};

export const AppProvider: React.FC<{ children?: React.ReactNode }> = ({ children }) => {
  const { data: applicationInfo } = useRead('getApplicationInfo', undefined, { staleTime: Infinity });

  return (
    <RealtimeProvider realtimeTransport={applicationInfo?.data.realtimeTransport}>
      <AppProviderContent applicationInfo={applicationInfo?.data}>{children}</AppProviderContent>
    </RealtimeProvider>
  );
};
