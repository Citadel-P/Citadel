import type { StackView } from '@/api/generated/api.types';
import { useRead } from '@/lib/hooks';
import { hasCapability } from '@/lib/resource-capabilities';

export function canRevealStackFiles(stack?: StackView) {
  return !!(stack?.capabilities?.canViewResourceBindings && stack.capabilities.canRevealPrivateEnvFiles);
}

// Both Config and Bindings need the same personal account and Host grant.
// The file editor checks canWriteFiles separately for changes to file contents.
export function useStackFileAccess({
  platformId,
  isHost,
  existing,
  writable,
  enabled = true,
}: {
  platformId?: string | null;
  isHost: boolean;
  existing: boolean;
  writable: boolean;
  enabled?: boolean;
}) {
  const { data: profile } = useRead('getCurrentProfile', undefined, { enabled });
  const personalAccount = enabled && profile?.data?.authentication?.isSharedAccount === false;
  const admin = profile?.data?.authorization?.isAdministrator === true;
  const canCreateHost = !!profile?.data?.authorization?.canCreateHostStack;
  const { data: platform } = useRead(
    'getPlatfom',
    { id: platformId ?? '' },
    {
      enabled: existing && isHost && !!platformId && personalAccount && !admin && writable,
    },
  );
  const hostWrite = personalAccount && (admin || (existing && !!platform?.data?.capabilities?.canManageHostStackFiles));
  const canManageSops = personalAccount && writable && (existing ? !isHost || hostWrite : canCreateHost);
  return {
    admin,
    personalAccount,
    canCreateHost,
    hostWrite,
    canManageSops,
    actor: canManageSops ? profile?.data.id : undefined,
  };
}

export function useSopsActor(stack: StackView) {
  const writable = hasCapability(stack, 'canWrite') && canRevealStackFiles(stack);
  return useStackFileAccess({
    platformId: stack.platformId,
    isHost: stack.stackSource === 'Host' || stack.spec?.$type === 'Host',
    existing: true,
    writable,
    enabled: !!(writable && stack.platformId),
  }).actor;
}
