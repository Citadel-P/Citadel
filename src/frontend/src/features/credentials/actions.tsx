import { editAction, deleteAction, selectedIds } from '@/components/custom/resource-actions';
import { useCredentialDeletionEffects } from './queries';
import { AuthorizedCredentialView } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';

export const { dropdown: CredentialDropdownActions, group: CredentialGroupActions } =
  createActionsBuilder<AuthorizedCredentialView>()
    .addAction(editAction((id) => `/credentials/edit/${id}/`))
    .addAction({
      ...deleteAction('Credential'),
      separatorBefore: true,
      mutateKey: 'deleteCredentials',
      useSuccessHandler: ({ resources }) => useCredentialDeletionEffects(selectedIds(resources)),
    })
    .build();
