import { Pencil, Trash } from 'lucide-react';
import { useNavigate } from 'react-router';
import type { ResourceType } from '@/api/types';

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
