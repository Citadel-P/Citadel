import { PlatformStatus } from '@/api/generated/api.types';
import { hasCapability } from './resource-capabilities';
import { canSuggestApply } from './workload-apply';

it.each([PlatformStatus.Maintenance, PlatformStatus.Disabled])(
  'keeps configuration accessible and prevents runtime actions during %s',
  (platformStatus) => {
    const workload = {
      platformStatus,
      capabilities: { canExecute: true, canApply: true, canInspect: true, canViewLogs: true },
    };
    expect(hasCapability(workload, 'canRead')).toBe(true);
    expect(hasCapability(workload, 'canWrite')).toBe(true);
    expect(hasCapability(workload, 'canExecute')).toBe(false);
    expect(hasCapability(workload, 'canInspect')).toBe(false);
    expect(hasCapability(workload, 'canViewLogs')).toBe(false);
    expect(hasCapability(workload, 'canApply')).toBe(false);
    expect(canSuggestApply(workload)).toBe(false);
    expect(canSuggestApply({ ...workload, platformStatus: PlatformStatus.Online })).toBe(true);
  },
);
