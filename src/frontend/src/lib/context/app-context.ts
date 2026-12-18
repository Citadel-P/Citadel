import type { ResourceReadState } from '@/components/custom/resource-read-error';
import { createContext, useContext } from 'react';
import { useRequiredContext } from '../../hooks/useRequiredContext';
import type { AlertEventView, ApplicationInfoView, PlatformView } from '../../api/generated/api.types';

type CurrentPlatform = Pick<PlatformView, 'id' | 'name' | 'type' | 'status' | 'capabilities' | 'cpuCount' | 'memTotal'>;

interface PlatformState {
  isLoading: boolean;
  platformRead?: ResourceReadState;
  currentPlatform: CurrentPlatform | undefined;
}

interface PlatformInventory {
  isLoading: boolean;
  platforms: PlatformView[] | undefined;
  platformsLive: boolean;
  retryPlatformsJoin?: () => void;
}

interface AlertFeed {
  alertFeedConnected?: boolean;
  unresolvedAlertCount: number;
  liveAlertEvents: Record<string, AlertEventView>;
  receivedAlertEventIds: string[];
}

export const PlatformContext = createContext<PlatformState | undefined>(undefined);
export const PlatformInventoryContext = createContext<PlatformInventory | undefined>(undefined);
export const AlertFeedContext = createContext<AlertFeed | undefined>(undefined);
export const ApplicationInfoContext = createContext<ApplicationInfoView | undefined>(undefined);

PlatformContext.displayName = 'PlatformContext';
PlatformInventoryContext.displayName = 'PlatformInventoryContext';
AlertFeedContext.displayName = 'AlertFeedContext';

export const usePlatformContext = () => useRequiredContext(PlatformContext);
export const usePlatformInventory = () => useRequiredContext(PlatformInventoryContext);
export const useAlertFeed = () => useRequiredContext(AlertFeedContext);
export const useApplicationInfo = () => useContext(ApplicationInfoContext);
