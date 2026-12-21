import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useRegistryList } from './queries';

export function useRegistriesGroup(tags: string[], enabled: boolean) {
  const { groupName, readArgs } = useCollectionScope('registries', tags, { includeDisabled: true });
  const read = useRegistryList(readArgs ?? {}, enabled);
  const registries = useCollectionSubscription({
    groupName,
    eventName: 'RegistryInfoUpdated',
    field: 'registries',
    read,
  });
  return { registries, capabilities: read.query.data?.data.capabilities, ...read.query };
}
