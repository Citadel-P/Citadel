import { inspectAction } from '../inspect-action';
import { canDeleteNetwork } from './network-presentation';
import { NetworkView } from '@/api/generated/api.types';
import { usePlatformContext } from '@/lib/context/app-context';
import { Trash } from 'lucide-react';
import { createActionsBuilder } from '@/components/custom/actions-builder';

export const { dropdown: NetworkDropdownActions, group: NetworkGroupActions } = createActionsBuilder<NetworkView>()
  .addAction(inspectAction<NetworkView>('networks', (item) => item.id))
  .addAction({
    key: 'delete',
    type: 'command',
    icon: Trash,
    mutateKey: 'deleteNetworks',
    canExecute: (r) => {
      return Array.isArray(r) ? r.every(canDeleteNetwork) : canDeleteNetwork(r);
    },
    separatorBefore: true,
    confirm: true,
    destructive: true,
    resourceType: 'Network',
    useVariables: (resources) => {
      const { currentPlatform } = usePlatformContext();
      const selected = Array.isArray(resources) ? resources : [resources];
      return {
        data: {
          platformId: currentPlatform?.id ?? '',
          ids: selected.map((x) => x.id!),
        },
      };
    },
  })
  .build();
