import { editAction, deleteAction, selectedIds } from '@/components/custom/resource-actions';
import { useRegistryDeletionEffects } from './queries';
import { AuthorizedRegistryView } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';

export const { dropdown: RegistryDropdownActions, group: RegistryGroupActions } =
  createActionsBuilder<AuthorizedRegistryView>()
    .addAction(editAction((id) => `/registries/edit/${id}/`))
    .addAction({
      ...deleteAction('Registry'),
      separatorBefore: true,
      mutateKey: 'deleteRegistries',
      useSuccessHandler: ({ resources }) => useRegistryDeletionEffects(selectedIds(resources)),
    })
    .build();
