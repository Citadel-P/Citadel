import { PlatformStatus } from '@/api/generated/api.types';

type Workload = { platformStatus: PlatformStatus; bindingStatus?: string | null };

// Keep pending changes intact while the user resolves a prerequisite.
export const canSuggestApply = (resource: Workload) =>
  resource.platformStatus !== PlatformStatus.Offline && resource.bindingStatus !== 'Missing';

export const firstDeployHint = (resource: Workload) =>
  canSuggestApply(resource) ? 'Deploy to apply the saved configuration.' : undefined;
