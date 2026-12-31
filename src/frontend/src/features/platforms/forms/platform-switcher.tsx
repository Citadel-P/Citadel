import { Check, ChevronsUpDown } from 'lucide-react';
import { Link, useLocation, useParams } from 'react-router';
import { PlatformType } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { usePlatformInventory } from '@/lib/context/app-context';
import { platformInventoryGroup, platformInventoryPath } from '../platform-inventory';

export function PlatformSwitcher({ platformId }: { platformId: string }) {
  const { platforms } = usePlatformInventory();
  const { type = '' } = useParams();
  const { hash } = useLocation();
  if (!platforms?.some((platform) => platform.id !== platformId)) return null;

  const group = platformInventoryGroup(type);
  const section = hash === '#stats' || hash === '#activity' || hash === '#history' ? hash : '#config';
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          aria-label="Switch platform"
          className="text-muted-foreground">
          <ChevronsUpDown aria-hidden="true" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-56">
        {platforms.map((platform) => {
          const current = platform.id === platformId;
          const canKeepSection =
            group === 'docker' || (group === 'swarm' && platform.type === PlatformType.DockerSwarm);
          const href = canKeepSection
            ? platformInventoryPath(platform.id, type)
            : `/platforms/edit/${platform.id}${section}`;
          return (
            <DropdownMenuItem key={platform.id} asChild disabled={current}>
              <Link
                to={href}
                aria-current={current ? 'true' : undefined}
                onClick={current ? (event) => event.preventDefault() : undefined}>
                <span className="min-w-0 flex-1 truncate">{platform.name}</span>
                {current && <Check aria-hidden="true" />}
              </Link>
            </DropdownMenuItem>
          );
        })}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
