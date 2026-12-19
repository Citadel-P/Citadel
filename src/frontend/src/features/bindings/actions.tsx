import { editInPlaceAction, removeEachAction } from '@/components/custom/resource-actions';
import { ResourceBindingView } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { useQueryClient } from '@tanstack/react-query';

export type BindingPageAction =
  { type: 'add-variable' } | { type: 'add-secret-key' } | { type: 'edit-entry'; entry: ResourceBindingView };

const bindingActions = new EventTarget();

export const dispatchBindingPageAction = (action: BindingPageAction) => {
  bindingActions.dispatchEvent(new CustomEvent<BindingPageAction>('bindings-action', { detail: action }));
};

export const subscribeBindingPageActions = (listener: (action: BindingPageAction) => void) => {
  const wrapped = (event: Event) => listener((event as CustomEvent<BindingPageAction>).detail);
  bindingActions.addEventListener('bindings-action', wrapped);
  return () => bindingActions.removeEventListener('bindings-action', wrapped);
};

export const invalidateBindingQueries = async (queryClient: ReturnType<typeof useQueryClient>, secretChange = true) => {
  await queryClient.invalidateQueries({ queryKey: ['getGlobalResourceBindings'] });
  await queryClient.invalidateQueries({ queryKey: ['getResourceBindings'] });
  await queryClient.invalidateQueries({ queryKey: ['listSecretDefinitions'] });
  if (!secretChange) return;
  await queryClient.invalidateQueries({ queryKey: ['listCredentials'] });
  await queryClient.invalidateQueries({ queryKey: ['getCredentialUsage'] });
};

const { dropdown, group } = createActionsBuilder<ResourceBindingView>()
  .addAction({
    ...editInPlaceAction<ResourceBindingView>((entry) => dispatchBindingPageAction({ type: 'edit-entry', entry })),
    title: 'Edit binding',
  })
  .addAction({
    ...removeEachAction({
      type: 'Binding',
      mutateKey: 'deleteGlobalResourceBinding',
      variables: (item: ResourceBindingView) => ({ id: item.id, data: { expected: item.revision } }),
      useOnRemoved: () => {
        const queryClient = useQueryClient();
        return () => invalidateBindingQueries(queryClient);
      },
      message: (count) => `${count} ${count === 1 ? 'entry' : 'entries'} deleted`,
      rejectOnFailure: true,
    }),
    title: 'Delete binding',
    separatorBefore: true,
  })
  .build();

export const BindingDropdownActions = dropdown;
export const BindingGroupActions = group;
