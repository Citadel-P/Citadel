import { editAction, removeEachAction, singleSelection } from '@/components/custom/resource-actions';
import { useActionMutation } from '@/lib/hooks';
import { OidcProviderView } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { useQueryClient } from '@tanstack/react-query';
import { RefreshCw } from 'lucide-react';
import { toast } from 'sonner';

export const invalidateOidcProviderQueries = async (queryClient: ReturnType<typeof useQueryClient>) => {
  await queryClient.invalidateQueries({ queryKey: ['listOidcProviders'] });
  await queryClient.invalidateQueries({ queryKey: ['listOidcLoginProviders'] });
};

const { dropdown, group, info } = createActionsBuilder<OidcProviderView>()
  .addAction({ ...editAction((id) => `/oidc-providers/edit/${id}`), requiredCapabilities: ['canWrite'] })
  .addAction({
    key: 'test',
    type: 'command',
    icon: RefreshCw,
    requiredCapabilities: ['canRead'],
    useHandler: ({ resources, title }) => {
      const { selected, multiSelect } = singleSelection(resources);
      const testDiscovery = useActionMutation('testOidcProviderDiscovery', { title, resources });

      return {
        canExecute: !!selected && !multiSelect,
        isPending: testDiscovery.isPending,
        run: async () => {
          if (!selected || multiSelect) return;

          const result = await testDiscovery.mutateAsync({ id: selected.id } as any);
          toast.success(`Discovery OK: ${result.data.issuer}`);
        },
      };
    },
  })
  .addAction(
    removeEachAction({
      type: 'OidcProvider',
      mutateKey: 'deleteOidcProvider',
      listPath: '/oidc-providers',
      variables: (item) => ({ id: item.id }),
      useOnRemoved: () => {
        const queryClient = useQueryClient();
        return () => invalidateOidcProviderQueries(queryClient);
      },
      message: (count) => `${count} ${count === 1 ? 'provider' : 'providers'} deleted`,
      rejectOnFailure: true,
    }),
  )
  .build();

export const OidcProviderDropdownActions = dropdown;
export const OidcProviderGroupActions = group;
export const OidcProviderInfoActions = info;
