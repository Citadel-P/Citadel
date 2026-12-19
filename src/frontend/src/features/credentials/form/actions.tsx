import { useCredentialDeletionEffects } from '../queries';
import { deleteAction, selectedIds } from '@/components/custom/resource-actions';
import { useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { AuthorizedCredentialView } from '@/api/generated/api.types';

export const { info: CredentialActions } = createActionsBuilder<AuthorizedCredentialView>()
  .addAction({
    ...deleteAction('Credential'),
    mutateKey: 'deleteCredentials',
    useSuccessHandler: ({ resources }) => {
      const invalidate = useCredentialDeletionEffects(selectedIds(resources));
      const navigate = useNavigate();
      return async () => {
        await invalidate();
        navigate(`/credentials`);
      };
    },
  })
  .build();
