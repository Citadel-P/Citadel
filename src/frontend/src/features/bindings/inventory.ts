import { useQuery } from '@tanstack/react-query';
import { useApiClientContext } from '@/api/api-client-context';
import { invokeResource } from '@/api/dispatch';
import { canShowCachedResource } from '@/lib/request-error';

export function useBindingInventory() {
  const { apiClient } = useApiClientContext();
  const { data, error, refetch, isLoading, isFetching, isSuccess } = useQuery({
    queryKey: ['getGlobalResourceBindings', 'inventory'],
    queryFn: async ({ signal }) => {
      const [bindings, definitions] = await Promise.all([
        invokeResource(apiClient, 'getGlobalResourceBindings', {}, { signal }),
        invokeResource(apiClient, 'listSecretDefinitions', { query: { includeUnassigned: true } }, { signal }),
      ]);
      return { ...bindings.data, secrets: definitions.data.secrets };
    },
  });
  return {
    data: error && !canShowCachedResource(error) ? undefined : data,
    canWrite: isSuccess && data.capabilities.canWrite,
    error,
    refetch,
    isLoading,
    isFetching,
  };
}
