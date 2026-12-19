import { Copy, Pencil, Trash, Trash2, type LucideIcon } from 'lucide-react';
import { useNavigate } from 'react-router';
import type { KnownResourceName, ResourceType } from '@/api/types';
import { useRemoveResourceAction, type RemoveOptions } from './useSettledResourceAction';

type Identified = { id: string };

export function singleSelection<T>(resources: T | T[]) {
  const selected = Array.isArray(resources) ? resources[0] : resources;
  const multiSelect = Array.isArray(resources) && resources.length > 1;
  return { selected, multiSelect };
}

export function selectedIds(resources: Identified | Identified[]) {
  return (Array.isArray(resources) ? resources : [resources]).map((resource) => resource.id);
}

export function editAction(path: (id: string) => string) {
  return {
    key: 'edit',
    type: 'command' as const,
    icon: Pencil,
    useHandler: ({ resources }: { resources: Identified | Identified[] }) => {
      const navigate = useNavigate();
      const { selected, multiSelect } = singleSelection(resources);
      return {
        canExecute: !!selected && !multiSelect,
        run: () => {
          if (selected && !multiSelect) navigate(path(selected.id));
        },
      };
    },
  };
}

export function deleteAction(resourceType: ResourceType) {
  return {
    key: 'delete',
    type: 'command' as const,
    icon: Trash,
    resourceType,
    confirm: true,
    destructive: true,
    useVariables: (resources: Identified | Identified[]) => ({ data: { ids: selectedIds(resources) } }),
  };
}

export function editInPlaceAction<T>(onEdit: (item: T) => void, disabled = false) {
  return {
    key: 'edit',
    type: 'command' as const,
    icon: Pencil,
    requiredCapabilities: ['canWrite' as const],
    useHandler: ({ resources }: { resources: T | T[] }) => {
      const { selected, multiSelect } = singleSelection(resources);
      const canExecute = !disabled && !!selected && !multiSelect;
      return {
        canExecute,
        run: () => {
          if (canExecute) onEdit(selected);
        },
      };
    },
  };
}

export function duplicateAction({ path, useCanCreate }: { path: string; useCanCreate: () => boolean }) {
  return {
    key: 'duplicate',
    type: 'command' as const,
    icon: Copy,
    requiredCapabilities: ['canRead' as const],
    useHandler: ({ resources }: { resources: Identified | Identified[] }) => {
      const navigate = useNavigate();
      const { selected, multiSelect } = singleSelection(resources);
      const canCreate = useCanCreate();
      const canExecute = !!selected && !multiSelect && canCreate;
      return {
        canExecute,
        disabledReason: !canCreate ? 'Create permission is required to duplicate this resource.' : undefined,
        run: () => {
          if (canExecute) navigate(`${path}?duplicateFrom=${selected.id}`);
        },
      };
    },
  };
}

type RemoveEachOptions<K extends KnownResourceName, T extends Identified> = Omit<
  RemoveOptions<T, K>,
  'title' | 'onRemoved'
> & {
  icon?: LucideIcon;
  separatorBefore?: boolean;
  disabled?: boolean;
  useOnRemoved: () => () => void | Promise<unknown>;
};

export function removeEachAction<K extends KnownResourceName, T extends Identified = Identified>({
  icon = Trash2,
  separatorBefore,
  disabled,
  useOnRemoved,
  ...options
}: RemoveEachOptions<K, T>) {
  return {
    key: 'delete',
    type: 'command' as const,
    icon,
    separatorBefore,
    confirm: true,
    destructive: true,
    resourceType: options.type,
    requiredCapabilities: ['canWrite' as const],
    useHandler: ({ resources, title }: { resources: T | T[]; title: string }) => {
      const selected = Array.isArray(resources) ? resources : [resources];
      const onRemoved = useOnRemoved();
      return useRemoveResourceAction(disabled ? [] : selected, { ...options, title, onRemoved });
    },
  };
}
