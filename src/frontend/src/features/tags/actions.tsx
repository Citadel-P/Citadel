import { useRemoveResourceAction } from '@/components/custom/useSettledResourceAction';
import { TagView } from '@/api/generated/api.types';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { useQueryClient } from '@tanstack/react-query';
import { Pencil, Trash } from 'lucide-react';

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
  .addAction({
    key: 'edit',
    type: 'command',
    icon: Pencil,
    requiredCapabilities: ['canWrite'],
    useHandler: ({ resources }) => {
      const selected = Array.isArray(resources) ? resources[0] : resources;
      const multiSelect = Array.isArray(resources) && resources.length > 1;

      return {
        canExecute: !!selected && !multiSelect,
        run: () => {
          if (!selected || multiSelect) return;
          dispatchTagPageAction({ type: 'edit-tag', tag: selected });
        },
      };
    },
  })
  .addAction({
    key: 'delete',
    type: 'command',
    icon: Trash,
    confirm: true,
    destructive: true,
    resourceType: 'Tag',
    requiredCapabilities: ['canWrite'],
    useHandler: ({ resources, title }) => {
      const selected = Array.isArray(resources) ? resources : [resources];
      const queryClient = useQueryClient();
      return useRemoveResourceAction(selected, {
        type: 'Tag',
        title,
        mutateKey: 'deleteTag',
        variables: (item) => ({ id: item.id }),
        onRemoved: () => invalidateTagQueries(queryClient),
        message: (count) => `${count} ${count === 1 ? 'tag' : 'tags'} deleted`,
        rejectOnFailure: true,
      });
    },
  })
  .build();

export const TagDropdownActions = dropdown;
export const TagGroupActions = group;
