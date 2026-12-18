import { useRegistryDeletionEffects } from '../queries';
import { deleteAction, selectedIds } from '@/components/custom/resource-actions';
import { useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { AuthorizedRegistryView } from '@/api/generated/api.types';

export const { info: RegistryActions } = createActionsBuilder<AuthorizedRegistryView>()
  .addAction({
    ...deleteAction('Registry'),
    mutateKey: 'deleteRegistries',
    useSuccessHandler: ({ resources }) => {
      const invalidate = useRegistryDeletionEffects(selectedIds(resources));
      const navigate = useNavigate();
      return async () => {
        await invalidate();
        navigate(`/registries`);
      };
    },
  })
  .build();
