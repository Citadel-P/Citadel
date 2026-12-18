import { deleteAction } from '@/components/custom/resource-actions';
import { useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { AuthorizedGitRepositoryView } from '@/api/generated/api.types';
import { syncGitRepositoryAction } from '../actions';

export const { info: GitRepoActions } = createActionsBuilder<AuthorizedGitRepositoryView>()
  .addAction(syncGitRepositoryAction)
  .addAction({
    ...deleteAction('GitRepository'),
    mutateKey: 'deleteGitRepositories',
    useSuccessHandler: () => {
      const navigate = useNavigate();
      return () => {
        navigate(`/git-repos`);
      };
    },
  })
  .build();
