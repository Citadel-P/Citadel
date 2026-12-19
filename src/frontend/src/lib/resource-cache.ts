import type { QueryClient, QueryKey } from '@tanstack/react-query';

// A write can change membership in every filtered list. Detail reads belong to individual IDs.
export function resourceCache(lists: QueryKey, details: (id: string) => QueryKey[]) {
  async function invalidate(client: QueryClient, ids: readonly string[] = []) {
    await Promise.all([
      client.invalidateQueries({ queryKey: lists }),
      ...ids.flatMap(details).map((queryKey) => client.invalidateQueries({ queryKey, exact: true })),
    ]);
  }

  function remove(client: QueryClient, ids: readonly string[]) {
    for (const queryKey of ids.flatMap(details)) client.removeQueries({ queryKey, exact: true });
    return invalidate(client);
  }

  return { invalidate, remove };
}
