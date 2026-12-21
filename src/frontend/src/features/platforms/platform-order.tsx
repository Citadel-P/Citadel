import { createContext, useContext, useMemo, type ReactNode } from 'react';
import { ArrowDownWideNarrow, ArrowDownAZ, Pin, PinOff } from 'lucide-react';
import type { PlatformView } from '@/api/generated/api.types';
import { DropdownActionButton } from '@/components/custom/dropdown-with-dialog';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { useLocalStorage } from '@/hooks/useLocalStorage';
import { useRequiredContext } from '@/hooks/useRequiredContext';
import { PreferencesUserContext } from '@/lib/appearance/appearance-context';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { usePlatformsGroup } from './hooks/usePlatformsGroup';
import { platformUsage } from './platform-stats';

const labels = { name: 'Name', cpuUsage: 'CPU', memoryUsage: 'RAM' };
type Sort = keyof typeof labels;
type Order = { sort: Sort; pinned: string[] };
const defaults: Order = { sort: 'name', pinned: [] };

function normalizeOrder(value: unknown): Order {
  if (!value || typeof value !== 'object') return defaults;
  return {
    sort: 'sort' in value && (value.sort === 'cpuUsage' || value.sort === 'memoryUsage') ? value.sort : 'name',
    pinned: 'pinned' in value && Array.isArray(value.pinned) ? value.pinned.filter((id) => typeof id === 'string') : [],
  };
}

function usePlatformOrder() {
  const group = usePlatformsGroup();
  const inventory = useContext(PlatformInventoryContext);
  const user = useContext(PreferencesUserContext);
  const [order, setOrder] = useLocalStorage(
    user ? `citadel:platform-order:${user}:v1` : undefined,
    defaults,
    normalizeOrder,
  );
  const pinned = useMemo(() => new Set(order.pinned), [order.pinned]);
  return {
    group,
    // A search or tag filter can leave one match in a larger inventory.
    canOrder: (inventory?.platforms?.length ?? group.platformsMessage?.length ?? 0) > 1,
    sort: order.sort,
    pinned,
    setSort: (sort: Sort) => setOrder((current) => ({ ...current, sort })),
    togglePin: (id: string) =>
      setOrder((current) => ({
        ...current,
        pinned: current.pinned.includes(id) ? current.pinned.filter((item) => item !== id) : [...current.pinned, id],
      })),
  };
}

const PlatformOrderContext = createContext<ReturnType<typeof usePlatformOrder> | undefined>(undefined);

export function PlatformOrderProvider({ children }: { children: ReactNode }) {
  const value = usePlatformOrder();
  return <PlatformOrderContext.Provider value={value}>{children}</PlatformOrderContext.Provider>;
}

export function useOrderedPlatforms() {
  const { group, sort, pinned } = useRequiredContext(PlatformOrderContext);
  const { platformsMessage } = group;
  const items = useMemo(() => {
    if (!platformsMessage) return [];
    // Keep the shared inventory in its original order for pickers and other pages.
    return [...platformsMessage].sort((a, b) => {
      const priority = Number(pinned.has(b.id)) - Number(pinned.has(a.id));
      if (priority) return priority;
      if (sort !== 'name') {
        const usage = (platformUsage(b, sort) ?? -1) - (platformUsage(a, sort) ?? -1);
        if (usage) return usage;
      }
      return a.name.localeCompare(b.name) || a.id.localeCompare(b.id);
    });
  }, [platformsMessage, sort, pinned]);
  const { capabilities, isLoading, error, refetch, isFetching, groupName } = group;
  return { items, capabilities, isLoading, error, refetch, isFetching, realtimeGroup: groupName };
}

export function PlatformSortButton() {
  const { sort, setSort, canOrder } = useRequiredContext(PlatformOrderContext);
  const Icon = sort === 'name' ? ArrowDownAZ : ArrowDownWideNarrow;
  const button = (
    <Button type="button" variant="outline" className="shrink-0 rounded-sm px-2.5" disabled={!canOrder}>
      <Icon className="size-3.5" />
      Sort by {labels[sort]}
    </Button>
  );
  // A live deletion can remove the second platform while the menu is open.
  if (!canOrder) return button;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>{button}</DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        <DropdownMenuRadioGroup value={sort} onValueChange={(value) => setSort(value as Sort)}>
          <DropdownMenuRadioItem value="name">Name (A–Z)</DropdownMenuRadioItem>
          <DropdownMenuRadioItem value="cpuUsage">CPU (highest first)</DropdownMenuRadioItem>
          <DropdownMenuRadioItem value="memoryUsage">RAM (highest first)</DropdownMenuRadioItem>
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

export function PlatformPinAction({ resource }: { resource: PlatformView }) {
  const { pinned, togglePin, canOrder } = useRequiredContext(PlatformOrderContext);
  const active = pinned.has(resource.id);
  return (
    <DropdownActionButton
      title={active ? 'Unpin' : 'Pin to top'}
      icon={active ? <PinOff /> : <Pin />}
      disabled={!active && !canOrder}
      onClick={() => togglePin(resource.id)}
    />
  );
}

export function PlatformPin({ id }: { id: string }) {
  const order = useContext(PlatformOrderContext);
  return order?.pinned.has(id) ? (
    <Pin
      role="img"
      aria-label="Pinned"
      className="size-3.5 shrink-0 fill-current text-primary 2xl:absolute 2xl:top-2"
    />
  ) : null;
}
