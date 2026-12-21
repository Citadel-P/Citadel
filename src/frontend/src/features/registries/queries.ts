import { useCollectionQuery } from '@/hooks/useQueryReconciliation';
import { useQueryClient } from '@tanstack/react-query';
import { resourceCache } from '@/lib/resource-cache';
import { resourceQueryKey } from '@/api/dispatch';
import type { ResourceArgs } from '@/api/types';
import { useMutate, useRead } from '@/lib/hooks';

type RegistryListArgs = ResourceArgs<'listRegistries'>;

export const registryKeys = {
  lists: ['listRegistries'] as const,
  list: (args: RegistryListArgs = {}) => resourceQueryKey('listRegistries', args),
  config: (id?: string) => resourceQueryKey('getRegistryConfig', { id }),
};

const cache = resourceCache(registryKeys.lists, (id) => [registryKeys.config(id)]);
export const invalidateRegistries = cache.invalidate;

export function useRegistryList(args: RegistryListArgs, enabled = true) {
  return useCollectionQuery('listRegistries', args, { enabled });
}

export function useRegistryConfig(id?: string) {
  return useRead('getRegistryConfig', { id });
}

export function useCreateRegistry() {
  const client = useQueryClient();
  return useMutate('createRegistry', { onSuccess: () => invalidateRegistries(client) });
}

export function useUpdateRegistry() {
  const client = useQueryClient();
  return useMutate('updateRegistry', { onSuccess: (_response, { id }) => invalidateRegistries(client, [id]) });
}

export function useRegistryDeletionEffects(ids: readonly string[]) {
  const client = useQueryClient();
  return () => cache.remove(client, ids);
}
