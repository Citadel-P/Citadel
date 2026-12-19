import { editAction, deleteAction, singleSelection } from '@/components/custom/resource-actions';
import { useActionMutation } from '@/lib/hooks';
import { AuthorizedGitRepositoryView } from '@/api/generated/api.types';
import { RefreshCw } from 'lucide-react';
import { ActionConfig, createActionsBuilder } from '@/components/custom/actions-builder';
import { ResourceControlState } from '@/api/generated/api.types';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';

const isProcessing = (resource: AuthorizedGitRepositoryView) =>
  resource.controlState === ResourceControlState.Processing;

export const syncGitRepositoryAction: ActionConfig<AuthorizedGitRepositoryView, 'syncGitRepository'> = {
  key: 'sync',
  type: 'command',
  emphasized: true,
  icon: RefreshCw,
  requiredCapabilities: ['canExecute'],
  useHandler: ({ resources, title }) => {
    const queryClient = useQueryClient();
    const { mutateAsync, isPending } = useActionMutation('syncGitRepository', { title, resources });
    const { selected, multiSelect } = singleSelection(resources);
    const canExecute = !!selected && !multiSelect && !isProcessing(selected);

    return {
      canExecute,
      isPending,
      run: async () => {
        if (!canExecute || !selected) return;

        await mutateAsync({
          id: selected.id,
        });

        toast.success(`Sync queued for ${selected.name}`);
        queryClient.invalidateQueries({ queryKey: ['listGitRepositories'] });
        queryClient.invalidateQueries({ queryKey: ['getGitRepository', { id: selected.id }] });
        queryClient.invalidateQueries({ queryKey: ['getGitRepositoryConfig', { id: selected.id }] });
      },
    };
  },
};

export const { dropdown: GitRepoDropdownActions, group: GitRepoGroupActions } =
  createActionsBuilder<AuthorizedGitRepositoryView>()
    .addAction(syncGitRepositoryAction)
    .addAction(editAction((id) => `/git-repos/edit/${id}/`))
    .addAction({
      ...deleteAction('GitRepository'),
      separatorBefore: true,
      mutateKey: 'deleteGitRepositories',
      invalidate: 'listGitRepositories',
    })
    .build();
