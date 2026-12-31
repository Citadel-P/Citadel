import {
  PlatformStatus,
  ResourceType,
  type CurrentProfileAuthorizationView,
  type AlertEventView,
} from '@/api/generated/api.types';

export function canManageAlertEvents(auth?: CurrentProfileAuthorizationView | null, event?: AlertEventView) {
  return !!(
    auth?.isAdministrator ||
    (auth?.writableResourceTypes?.includes(ResourceType.Alert) && event?.resourceType !== 'Updates')
  );
}

export type CapabilityKey =
  | 'canRead'
  | 'canWrite'
  | 'canExecute'
  | 'canApply'
  | 'canInspect'
  | 'canBrowse'
  | 'canViewLogs'
  | 'canOpenTerminal'
  | 'canPull'
  | 'canViewResourceBindings'
  | 'canViewReleases';

export const isPlatformPaused = (status?: PlatformStatus) =>
  status === PlatformStatus.Disabled || status === PlatformStatus.Maintenance;

type ResourceWithCapabilities = {
  platformStatus?: PlatformStatus;
  capabilities?: null | Partial<Record<CapabilityKey, boolean>>;
};

const IMPLIED_CAPABILITIES: Partial<Record<CapabilityKey, CapabilityKey[]>> = {
  canRead: ['canWrite', 'canExecute'],
  canWrite: ['canExecute'],
};

export const hasCapability = (resource: unknown, key: CapabilityKey): boolean => {
  const item = resource as ResourceWithCapabilities | null | undefined;
  if (
    isPlatformPaused(item?.platformStatus) &&
    ['canExecute', 'canApply', 'canInspect', 'canBrowse', 'canViewLogs', 'canOpenTerminal', 'canPull'].includes(key)
  )
    return false;
  const capabilities = item?.capabilities;

  if (capabilities == null) return true;

  if (capabilities[key] === true) return true;

  return IMPLIED_CAPABILITIES[key]?.some((impliedBy) => capabilities[impliedBy] === true) ?? false;
};

export const hasCapabilities = (resources: unknown | unknown[], keys: CapabilityKey[] = []): boolean => {
  if (keys.length === 0) return true;

  const items = Array.isArray(resources) ? resources : [resources];

  return items.every((resource) => keys.every((key) => hasCapability(resource, key)));
};
