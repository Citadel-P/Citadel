import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useRegistryList } from './queries';

export function useRegistriesGroup(tags: string[], enabled: boolean) {
  const { groupName, readArgs } = useCollectionScope('registries', tags, { includeDisabled: true });
  const query = useRegistryList(readArgs ?? {}, enabled);
  const registries = useCollectionSubscription({
    groupName,
    eventName: 'RegistryInfoUpdated',
    enabled,
    field: 'registries',
    query,
  });
  return { registries, capabilities: query.data?.data.capabilities, ...query };
}
