import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { collectionGroup } from '@/lib/collection-scope';
import { useCredentialList } from './queries';

export function useCredentialsGroup(tags: string[], enabled: boolean) {
  const query = useCredentialList({}, enabled);
  const scope = collectionGroup('credentials', []);
  const credentials = useCollectionSubscription({
    groupName: scope,
    eventName: 'CredentialInfoUpdated',
    enabled,
    field: 'credentials',
    query,
  });
  return {
    credentials: tags.length
      ? credentials?.filter((item) => tags.every((name) => item.tags?.some((tag) => tag.name === name)))
      : credentials,
    capabilities: query.data?.data.capabilities,
    ...query,
  };
}
