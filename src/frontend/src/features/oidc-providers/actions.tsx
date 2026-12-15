import { useActionMutation } from '@/lib/hooks';
import { useRemoveResourceAction } from '@/components/custom/useSettledResourceAction';
import { OidcProviderView } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { useQueryClient } from '@tanstack/react-query';
import { Pencil, RefreshCw, Trash2 } from 'lucide-react';
import { useNavigate } from 'react-router';
import { toast } from 'sonner';

export const invalidateOidcProviderQueries = async (queryClient: ReturnType<typeof useQueryClient>) => {
  await queryClient.invalidateQueries({ queryKey: ['listOidcProviders'] });
  await queryClient.invalidateQueries({ queryKey: ['listOidcLoginProviders'] });
};

const { dropdown, group, info } = createActionsBuilder<OidcProviderView>()
  .addAction({
    key: 'edit',
    type: 'command',
    icon: Pencil,
    requiredCapabilities: ['canWrite'],
    useHandler: ({ resources }) => {
      const selected = Array.isArray(resources) ? resources[0] : resources;
      const multiSelect = Array.isArray(resources) && resources.length > 1;
      const navigate = useNavigate();

      return {
        canExecute: !!selected && !multiSelect,
        run: () => {
          if (!selected || multiSelect) return;
          navigate(`/oidc-providers/edit/${selected.id}`);
        },
      };
    },
  })
  .addAction({
    key: 'test',
    type: 'command',
    icon: RefreshCw,
    requiredCapabilities: ['canRead'],
    useHandler: ({ resources, title }) => {
      const selected = Array.isArray(resources) ? resources[0] : resources;
      const multiSelect = Array.isArray(resources) && resources.length > 1;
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
  .addAction({
    key: 'delete',
    type: 'command',
    icon: Trash2,
    confirm: true,
    destructive: true,
    resourceType: 'OidcProvider',
    requiredCapabilities: ['canWrite'],
    useHandler: ({ resources, title }) => {
      const selected = Array.isArray(resources) ? resources : [resources];
      const queryClient = useQueryClient();
      return useRemoveResourceAction(selected, {
        type: 'OidcProvider',
        title,
        mutateKey: 'deleteOidcProvider',
        listPath: '/oidc-providers',
        variables: (item) => ({ id: item.id }),
        onRemoved: () => invalidateOidcProviderQueries(queryClient),
        message: (count) => `${count} ${count === 1 ? 'provider' : 'providers'} deleted`,
        rejectOnFailure: true,
      });
    },
  })
  .build();

export const OidcProviderDropdownActions = dropdown;
export const OidcProviderGroupActions = group;
export const OidcProviderInfoActions = info;
