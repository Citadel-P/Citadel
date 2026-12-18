import { useMemo } from 'react';
import { collectionGroup } from '@/lib/collection-scope';

type CollectionOptions = {
  platformId?: string;
  includeDisabled?: boolean;
  catalog?: boolean;
};

export function useCollectionScope(
  group: string,
  tags: string[],
  { platformId, includeDisabled, catalog }: CollectionOptions = {},
) {
  return useMemo(() => {
    // Catalog changes the HTTP projection only. All membership filters also scope realtime events.
    const query = {
      ...(tags.length ? { tags } : {}),
      ...(platformId ? { platformId } : {}),
      ...(includeDisabled ? { includeDisabled } : {}),
      ...(catalog ? { catalog } : {}),
    };
    return {
      groupName: collectionGroup(group, tags, platformId, includeDisabled),
      readArgs: Object.keys(query).length ? { query } : undefined,
    };
  }, [group, tags, platformId, includeDisabled, catalog]);
}
