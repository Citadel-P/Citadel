import { useQuery, useQueryClient, type QueryClient } from '@tanstack/react-query';
import { useApiClientContext } from '@/api/api-client-context';
import { resourceQueryKey } from '@/api/dispatch';
import { resourceReadOptions } from '@/api/read-options';
import type { Api } from '@/api/generated/api.types';
import type { ResourceArgs } from '@/api/types';
import { useRead } from '@/lib/hooks';

type CredentialListArgs = ResourceArgs<'listCredentials'>;

export const credentialKeys = {
  lists: ['listCredentials'] as const,
  list: (args: CredentialListArgs = {}) => resourceQueryKey('listCredentials', args),
  usage: (id: string) => resourceQueryKey('getCredentialUsage', { id }),
  config: (id?: string) => resourceQueryKey('getCredentialConfig', { id }),
};

export const credentialQueries = {
  list: (client: Api<unknown>, args: CredentialListArgs = {}) => resourceReadOptions(client, 'listCredentials', args),
  config: (client: Api<unknown>, id?: string) => resourceReadOptions(client, 'getCredentialConfig', { id }),
};

export function useCredentialList(args: CredentialListArgs, enabled = true) {
  const { apiClient } = useApiClientContext();
  const options = credentialQueries.list(apiClient, args);
  return useQuery({ ...options, enabled: enabled && options.enabled });
}

export function useCredentialConfig(id?: string) {
  return useRead('getCredentialConfig', { id });
}

// Every filtered list may change membership. Only affected configuration reads are stale.
export async function invalidateCredentials(client: QueryClient, ids: readonly string[] = []) {
  await Promise.all([
    client.invalidateQueries({ queryKey: credentialKeys.lists }),
    ...ids.flatMap((id) =>
      [credentialKeys.config(id), credentialKeys.usage(id)].map((queryKey) =>
        client.invalidateQueries({ queryKey, exact: true }),
      ),
    ),
  ]);
}

export function useCredentialDeletionEffects(ids: readonly string[]) {
  const client = useQueryClient();
  return () => {
    for (const id of ids) {
      client.removeQueries({ queryKey: credentialKeys.config(id), exact: true });
      client.removeQueries({ queryKey: credentialKeys.usage(id), exact: true });
    }
    return invalidateCredentials(client);
  };
}
