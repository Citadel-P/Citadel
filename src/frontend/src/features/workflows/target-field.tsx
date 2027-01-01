import { useState } from 'react';
import { useInfiniteQuery } from '@tanstack/react-query';
import { invokeResource, resourceQueryKey } from '@/api/dispatch';
import { useApiClientContext } from '@/api/api-client-context';
import { ResourceSelectorField } from '@/components/custom/common';
import { resolveStatus, type StatusStyle } from '@/components/custom/status-resolver';
import type { LookupTarget } from '@/api/generated/api.types';
import { fromNow } from '@/lib/dayjs.helper';
import { humanizeResourceLabel } from '@/lib/utils';
import { useDebounce } from '@/hooks/useDebounce';
import { CitadelIcons } from '@/lib/icons';
import { registry } from './nodes';
import { lookupKinds, targetLabel, type TargetCatalog } from './targets';

type Observation = Pick<LookupTarget, 'status' | 'statusAt'>;

export function targetStatus(catalog: TargetCatalog | 'policies', { status, statusAt }: Observation): StatusStyle {
  const run = { scripts: 'scriptRun', builds: 'buildRun', policies: 'backupRun' } as const;
  if (catalog === 'scripts' || catalog === 'builds' || catalog === 'policies') {
    if (!status) return { tone: 'neutral', tooltip: 'No previous runs' };
    const { tone, tooltip } = resolveStatus(status, false, run[catalog]);
    const name = catalog === 'scripts' ? 'Script' : catalog === 'builds' ? 'Build' : 'Backup';
    const latest = catalog === 'scripts' ? 'Last Script run' : 'Last ' + name.toLowerCase();
    const subject = tone === 'info' || tone === 'queued' ? name : latest;
    const time = statusAt ? ' · ' + fromNow(statusAt) : '';
    return { tone, tooltip: subject + ' ' + humanizeResourceLabel(tooltip).toLowerCase() + time };
  }
  if (catalog === 'gitRepositories') {
    if (!status) return { tone: 'neutral', tooltip: 'No previous sync' };
    const result = resolveStatus(status, false, 'gitSync');
    return statusAt && (status === 'Healthy' || status === 'Degraded')
      ? { ...result, tooltip: result.tooltip + ' · ' + fromNow(statusAt) }
      : result;
  }
  const kind = catalog === 'platforms' ? 'platform' : catalog === 'containers' ? 'container' : undefined;
  return resolveStatus(status ?? 'Unknown', false, kind);
}

type Props = {
  catalog: TargetCatalog;
  label: string;
  value: string;
  options: (Observation & { value: string; label: string; platformId?: string; fetchedAt?: number })[];
  onChange: (value: string) => void;
  platformId?: string;
  exclude?: string;
  disabled?: boolean;
};
export function TargetField({ catalog, label, value, options, onChange, platformId, exclude, disabled }: Props) {
  const { apiClient } = useApiClientContext();
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState('');
  const q = useDebounce(search.trim(), 275);
  const kind = lookupKinds[catalog];
  const query = { kind, platformId, q };
  const waiting = q !== search.trim();
  const read = useInfiniteQuery({
    queryKey: [...resourceQueryKey('lookupTargets', { query }), 'pages'],
    initialPageParam: 0,
    enabled: open && !waiting && !disabled && (kind !== 'ContainerAction' || !!platformId),
    staleTime: 15000,
    queryFn: async ({ pageParam, signal }) =>
      (await invokeResource(apiClient, 'lookupTargets', { query: { ...query, offset: pageParam } }, { signal })).data,
    getNextPageParam: (last, _pages, offset) => (last.hasMore ? offset + last.items.length : undefined),
  });
  const page = read.data?.pages.flatMap((p) => p.items) ?? [];
  // A new search may be fresher than a saved reference, or vice versa after a realtime update.
  const byId = new Map(page.map((r) => [r.id, r]));
  const current = options
    .filter((o) => o.value !== exclude && (!platformId || o.platformId === platformId))
    .map((o) => ({
      id: o.value,
      name: o.label,
      group: 'In this workflow',
      observation: read.dataUpdatedAt > (o.fetchedAt ?? 0) ? (byId.get(o.value) ?? o) : o,
    }));
  const seen = new Set<string>();
  const items =
    waiting || read.isError
      ? []
      : [
          ...current.filter((o) => o.name.toLowerCase().includes(q.toLowerCase())),
          ...page.map((r) => ({
            id: r.id,
            name: targetLabel(r),
            group: current.length ? 'Available' : '',
            observation: r,
          })),
        ].filter((o) => o.id !== exclude && !seen.has(o.id) && seen.add(o.id));
  return (
    <ResourceSelectorField
      aria-label={label}
      disabled={disabled}
      items={items}
      selected={current.find((o) => o.id === value)}
      getIcon={() => (kind === 'Platform' ? CitadelIcons.Platform : registry[kind].Icon)}
      getStatus={(o) => targetStatus(catalog, o.observation)}
      allowClear={false}
      onSelect={(o) => {
        if (o) onChange(o.id);
      }}
      onOpenChange={setOpen}
      onSearchChange={setSearch}
      placeholder={'Choose a ' + (label === 'Source Script' ? 'Script' : label)}
      searchPlaceholder={'Search ' + label + '…'}
      emptyMessage={
        read.isError ? 'Could not load targets.' : waiting || read.isPending ? 'Loading…' : 'No matching targets.'
      }
      remote={{
        busy: read.isFetching,
        more: read.hasNextPage && !waiting ? () => void read.fetchNextPage() : undefined,
      }}
    />
  );
}
