import { editInPlaceAction, removeEachAction } from '@/components/custom/resource-actions';
import { TagView } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { useQueryClient } from '@tanstack/react-query';
import { Trash } from 'lucide-react';

export type TagPageAction = { type: 'edit-tag'; tag: TagView };

const tagActions = new EventTarget();

export const dispatchTagPageAction = (action: TagPageAction) => {
  tagActions.dispatchEvent(new CustomEvent<TagPageAction>('tags-action', { detail: action }));
};

export const subscribeTagPageActions = (listener: (action: TagPageAction) => void) => {
  const wrapped = (event: Event) => listener((event as CustomEvent<TagPageAction>).detail);
  tagActions.addEventListener('tags-action', wrapped);
  return () => tagActions.removeEventListener('tags-action', wrapped);
};

export const invalidateTagQueries = async (queryClient: ReturnType<typeof useQueryClient>) => {
  await queryClient.invalidateQueries({ queryKey: ['listTags'] });
};

const { dropdown, group } = createActionsBuilder<TagView>()
  .addAction(editInPlaceAction<TagView>((tag) => dispatchTagPageAction({ type: 'edit-tag', tag })))
  .addAction(
    removeEachAction({
      icon: Trash,
      type: 'Tag',
      mutateKey: 'deleteTag',
      variables: (item) => ({ id: item.id }),
      useOnRemoved: () => {
        const queryClient = useQueryClient();
        return () => invalidateTagQueries(queryClient);
      },
      message: (count) => `${count} ${count === 1 ? 'tag' : 'tags'} deleted`,
      rejectOnFailure: true,
    }),
  )
  .build();

export const TagDropdownActions = dropdown;
export const TagGroupActions = group;
