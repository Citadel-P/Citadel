import { useCollectionQuery } from '@/hooks/useQueryReconciliation';
import { useResourceSnapshot } from '@/hooks/useResourceSnapshot';
import { useQueryClient } from '@tanstack/react-query';
import { resourceCache } from '@/lib/resource-cache';
import { resourceQueryKey } from '@/api/dispatch';
import type { ResourceArgs } from '@/api/types';
import { useRead } from '@/lib/hooks';

type CredentialListArgs = ResourceArgs<'listCredentials'>;

export const credentialKeys = {
  lists: ['listCredentials'] as const,
  list: (args: CredentialListArgs = {}) => resourceQueryKey('listCredentials', args),
  usage: (id: string) => resourceQueryKey('getCredentialUsage', { id }),
  config: (id?: string) => resourceQueryKey('getCredentialConfig', { id }),
};

const cache = resourceCache(credentialKeys.lists, (id) => [credentialKeys.config(id), credentialKeys.usage(id)]);
export const invalidateCredentials = cache.invalidate;

export function useCredentialList(args: CredentialListArgs, enabled = true) {
  return useCollectionQuery('listCredentials', args, { enabled });
}

export function useCredentialConfig(id?: string) {
  const operation = 'getCredentialConfig';
  const query = useRead(operation, { id });
  useResourceSnapshot(id, {
    operation,
    groupName: 'credentials',
    eventName: 'CredentialInfoUpdated',
    onDelete: 'clear',
    relatedQuery: credentialKeys.usage,
  });
  return query;
}

export function useCredentialDeletionEffects(ids: readonly string[]) {
  const client = useQueryClient();
  return () => cache.remove(client, ids);
}
