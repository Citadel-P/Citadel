import { deleteAction } from '@/components/custom/resource-actions';
import { useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { UserView } from '@/api/generated/api.types';

export const { info: UserActions } = createActionsBuilder<UserView>()
  .addAction({
    ...deleteAction('User'),
    mutateKey: 'deleteUsers',
    useSuccessHandler: () => {
      const navigate = useNavigate();
      return () => {
        navigate(`/access/users`);
      };
    },
  })
  .build();
