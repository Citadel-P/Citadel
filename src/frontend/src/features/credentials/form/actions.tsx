import { useCredentialDeletionEffects } from '../queries';
import { Trash } from 'lucide-react';
import { useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { AuthorizedCredentialView } from '@/api/generated/api.types';

export const { info: CredentialActions } = createActionsBuilder<AuthorizedCredentialView>()
  .addAction({
    key: 'delete',
    type: 'command',
    icon: Trash,
    mutateKey: 'deleteCredentials',
    confirm: true,
    destructive: true,
    resourceType: 'Credential',
    canExecute: () => true,
    useVariables: (resource) => {
      return {
        data: {
          ids: [(resource as AuthorizedCredentialView).id],
        },
      };
    },
    useSuccessHandler: ({ resources }) => {
      const invalidate = useCredentialDeletionEffects(
        (Array.isArray(resources) ? resources : [resources]).map((resource) => resource.id),
      );
      const navigate = useNavigate();
      return async () => {
        await invalidate();
        navigate(`/credentials`);
      };
    },
  })
  .build();
