import { editAction, deleteAction } from '@/components/custom/resource-actions';
import { TeamView } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';

export const { dropdown: TeamDropdownActions, group: TeamGroupActions } = createActionsBuilder<TeamView>()
  .addAction(editAction((id) => `/access/teams/edit/${id}/`))
  .addAction({ ...deleteAction('Team'), separatorBefore: true, mutateKey: 'deleteTeams', invalidate: 'listTeams' })
  .build();
