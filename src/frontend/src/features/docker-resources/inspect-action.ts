import { SearchCode } from 'lucide-react';
import { useNavigate } from 'react-router';
import { singleSelection } from '@/components/custom/resource-actions';
import { usePlatformContext } from '@/lib/context/app-context';
import type { CommandAction } from '@/components/custom/actions-builder';
import type { KnownResourceName } from '@/api/types';

export function inspectAction<T extends { dockerNodeId?: string | null }>(
  collection: 'networks' | 'volumes' | 'images',
  getId: (item: T) => string | undefined,
) {
  return {
    key: 'inspect',
    type: 'command',
    icon: SearchCode,
    requiredCapabilities: ['canInspect'],
    useHandler: ({ resources }) => {
      const navigate = useNavigate();
      const { currentPlatform } = usePlatformContext();
      const { selected, multiSelect } = singleSelection(resources);
      const id = selected && !multiSelect ? getId(selected) : undefined;
      return {
        canExecute: !!id && !!currentPlatform,
        run: () => {
          if (!id || !currentPlatform) return;
          const nodeQuery = selected.dockerNodeId ? `?dockerNodeId=${encodeURIComponent(selected.dockerNodeId)}` : '';
          navigate(`/platforms/${currentPlatform.id}/${collection}/${id}/${nodeQuery}`);
        },
      };
    },
  } satisfies CommandAction<T, KnownResourceName>;
}
