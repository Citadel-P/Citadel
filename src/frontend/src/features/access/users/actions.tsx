import { editAction, deleteAction } from '@/components/custom/resource-actions';
import { UserView } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';

export const { dropdown: UserDropdownActions, group: UserGroupActions } = createActionsBuilder<UserView>()
  .addAction(editAction((id) => `/access/users/edit/${id}/`))
  .addAction({ ...deleteAction('User'), separatorBefore: true, mutateKey: 'deleteUsers', invalidate: 'listUsers' })
  .build();
