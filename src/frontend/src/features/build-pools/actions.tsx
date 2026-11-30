import { useActionMutation } from '@/lib/hooks';
import { useRemoveResourceAction } from '@/components/custom/useSettledResourceAction';
import {
  BuildAgentPoolProvider,
  BuildAgentPoolValidationStatus,
  AuthorizedPool,
  ResourceControlState,
} from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { useQueryClient } from '@tanstack/react-query';
import { Pencil, RefreshCw, Trash2 } from 'lucide-react';
import { useNavigate } from 'react-router';
import { toast } from 'sonner';

export const invalidateBuildPoolQueries = async (queryClient: ReturnType<typeof useQueryClient>, id?: string) => {
  await queryClient.invalidateQueries({ queryKey: ['listBuildAgentPools'] });
  if (id) {
    await queryClient.invalidateQueries({ queryKey: ['getBuildAgentPool', { id }] });
  } else {
    await queryClient.invalidateQueries({ queryKey: ['getBuildAgentPool'] });
  }
};

const singleSelection = (resources: AuthorizedPool | AuthorizedPool[]) => {
  const selected = Array.isArray(resources) ? resources[0] : resources;
  const multiSelect = Array.isArray(resources) && resources.length > 1;
  return { selected, multiSelect };
};

const { dropdown, group, info } = createActionsBuilder<AuthorizedPool>()
  .addAction({
    key: 'edit',
    type: 'command',
    icon: Pencil,
    requiredCapabilities: ['canRead'],
    useHandler: ({ resources }) => {
      const { selected, multiSelect } = singleSelection(resources);
      const navigate = useNavigate();

      return {
        canExecute: !!selected && !multiSelect,
        run: () => {
          if (!selected || multiSelect) return;
          navigate(`/build-pools/edit/${selected.id}`);
        },
      };
    },
  })
  .addAction({
    key: 'test',
    type: 'command',
    icon: RefreshCw,
    requiredCapabilities: ['canWrite'],
    useHandler: ({ resources, title }) => {
      const { selected, multiSelect } = singleSelection(resources);
      const queryClient = useQueryClient();
      const testPool = useActionMutation('testBuildAgentPool', { title, resources });
      const isProcessing = selected?.controlState === ResourceControlState.Processing;

      return {
        canExecute:
          !!selected && !multiSelect && !isProcessing && selected.provider === BuildAgentPoolProvider.SelfManagedVm,
        isPending: testPool.isPending || isProcessing,
        run: async () => {
          if (!selected || multiSelect || isProcessing || selected.provider !== BuildAgentPoolProvider.SelfManagedVm)
            return;

          const result = await testPool.mutateAsync({ id: selected.id });
          await invalidateBuildPoolQueries(queryClient, selected.id);
          const message = result.data.lastValidationMessage ?? 'Build pool test completed';
          if (result.data.lastValidationStatus === BuildAgentPoolValidationStatus.Ready) {
            toast.success(message);
          } else {
            toast.error(message);
          }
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
    resourceType: 'BuildAgentPool',
    requiredCapabilities: ['canWrite'],
    useHandler: ({ resources, title }) => {
      const selected = Array.isArray(resources) ? resources : [resources];
      const queryClient = useQueryClient();
      return useRemoveResourceAction(selected, {
        type: 'BuildAgentPool',
        listPath: '/build-pools',
        title,
        mutateKey: 'archiveBuildAgentPool',
        variables: (pool) => ({ id: pool.id }),
        onRemoved: () => queryClient.invalidateQueries({ queryKey: ['listBuildAgentPools'] }),
        message: (count) => `${count} ${count === 1 ? 'build pool' : 'build pools'} archived`,
      });
    },
  })
  .build();

export const BuildPoolDropdownActions = dropdown;
export const BuildPoolGroupActions = group;
export const BuildPoolInfoActions = info;
