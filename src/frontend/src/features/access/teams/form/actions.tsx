import { deleteAction } from '@/components/custom/resource-actions';
import { useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { TeamView } from '@/api/generated/api.types';

export const { info: TeamActions } = createActionsBuilder<TeamView>()
  .addAction({
    ...deleteAction('Team'),
    mutateKey: 'deleteTeams',
    useSuccessHandler: () => {
      const navigate = useNavigate();
      return () => {
        navigate(`/access/teams`);
      };
    },
  })
  .build();
