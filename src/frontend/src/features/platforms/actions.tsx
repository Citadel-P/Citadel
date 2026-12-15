import { useQueryClient } from '@tanstack/react-query';
import { PlatformView } from '@/api/generated/api.types';
import { SearchCode, Trash } from 'lucide-react';
import { useMatch, useNavigate } from 'react-router';
import { createActionsBuilder } from '@/components/custom/actions-builder';

export const { dropdown: PlatformDropdownActions, info: PlatformInfoActions } = createActionsBuilder<PlatformView>()
  .addAction({
    key: 'inspect',
    type: 'command',
    icon: SearchCode,
    useHandler: ({ resources }) => {
      const navigate = useNavigate();
      const selected = Array.isArray(resources) ? resources[0] : resources;
      return {
        canExecute: true,
        isPending: false,
        run: () => {
          if (!selected) return;
          navigate(`/platforms/edit/${selected?.id}`);
        },
      };
    },
  })
  .addAction({
    key: 'delete',
    type: 'command',
    icon: Trash,
    mutateKey: 'deletePlatforms',
    invalidate: 'listPlatforms',
    useSuccessHandler: ({ resources }) => {
      const navigate = useNavigate();
      const client = useQueryClient();
      const editRoute = useMatch('/platforms/edit/:id');
      const inventoryRoute = useMatch('/platforms/:platformId/:type');
      const viewedId = editRoute?.params.id ?? inventoryRoute?.params.platformId;
      const selected = Array.isArray(resources) ? resources : [resources];
      return () => {
        for (const { id } of selected) client.removeQueries({ queryKey: ['getPlatfom', { id }], exact: true });
        if (viewedId && selected.some((platform) => platform.id === viewedId)) {
          navigate('/platforms', { replace: true });
        }
      };
    },
    canExecute: () => true,
    separatorBefore: true,
    confirm: true,
    destructive: true,
    resourceType: 'Platform',
    useVariables: (resources) => {
      const selected = Array.isArray(resources) ? resources : [resources];
      return {
        data: {
          ids: selected.map((x) => x.id!),
        },
      };
    },
  })
  .build();
