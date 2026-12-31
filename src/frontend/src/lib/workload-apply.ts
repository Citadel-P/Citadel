import { PlatformStatus } from '@/api/generated/api.types';
import { hasCapabilities, isPlatformPaused } from './resource-capabilities';

type Workload = { platformStatus: PlatformStatus; bindingStatus?: string | null; needsSopsCredential?: boolean };

// Keep pending changes intact while the user resolves a prerequisite.
export const canSuggestApply = (resource: Workload) =>
  !isPlatformPaused(resource.platformStatus) &&
  resource.platformStatus !== PlatformStatus.Offline &&
  resource.bindingStatus !== 'Missing' &&
  !resource.needsSopsCredential;

export const updateActionLabel = (resource: Workload, label: string) =>
  canSuggestApply(resource) && hasCapabilities(resource, ['canRead', 'canApply']) ? label : undefined;

export const firstDeployHint = (resource: Workload) =>
  canSuggestApply(resource) ? 'Deploy to apply the saved configuration.' : undefined;
