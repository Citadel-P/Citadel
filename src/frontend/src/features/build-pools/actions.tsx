import { editAction, removeEachAction, singleSelection } from '@/components/custom/resource-actions';
import { useActionMutation } from '@/lib/hooks';
import {
  BuildAgentPoolProvider,
  BuildAgentPoolValidationStatus,
  AuthorizedPool,
  ResourceControlState,
} from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { useQueryClient } from '@tanstack/react-query';
import { RefreshCw } from 'lucide-react';
import { toast } from 'sonner';

export const invalidateBuildPoolQueries = async (queryClient: ReturnType<typeof useQueryClient>, id?: string) => {
  await queryClient.invalidateQueries({ queryKey: ['listBuildAgentPools'] });
  if (id) {
    await queryClient.invalidateQueries({ queryKey: ['getBuildAgentPool', { id }] });
  } else {
    await queryClient.invalidateQueries({ queryKey: ['getBuildAgentPool'] });
  }
};

const { dropdown, group, info } = createActionsBuilder<AuthorizedPool>()
  .addAction({ ...editAction((id) => `/build-pools/edit/${id}`), requiredCapabilities: ['canRead'] })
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
  .addAction(
    removeEachAction({
      type: 'BuildAgentPool',
      listPath: '/build-pools',
      mutateKey: 'archiveBuildAgentPool',
      variables: (pool) => ({ id: pool.id }),
      useOnRemoved: () => {
        const queryClient = useQueryClient();
        return () => queryClient.invalidateQueries({ queryKey: ['listBuildAgentPools'] });
      },
      message: (count) => `${count} ${count === 1 ? 'build pool' : 'build pools'} archived`,
    }),
  )
  .build();

export const BuildPoolDropdownActions = dropdown;
export const BuildPoolGroupActions = group;
export const BuildPoolInfoActions = info;
