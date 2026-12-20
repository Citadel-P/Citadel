import { ChevronDown, ChevronRight, Link2 } from 'lucide-react';
import { Link } from 'react-router';
import type { BindingUseView, ResourceBindingView } from '@/api/generated/api.types';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import type { BindingTableRow } from '@/components/custom/resource-bindings-table';
import { globalSearchResourceMetadata } from '@/features/search/global-search-metadata';
import { humanizeResourceLabel } from '@/lib/utils';

function UsageResource({ resource }: { resource: BindingUseView }) {
  const { resourceType, resourceId, name } = resource;
  const meta = globalSearchResourceMetadata[resourceType as keyof typeof globalSearchResourceMetadata];
  if (!meta?.getDetailsPath)
    return (
      <p className="px-3 py-2 text-sm wrap-anywhere">
        {name} · {humanizeResourceLabel(resourceType)}
      </p>
    );
  const Icon = meta.icon;
  return (
    <Link
      to={meta.getDetailsPath(resourceId)}
      aria-label={`${name} (${meta.singularLabel})`}
      className="group flex items-center gap-3 rounded-md p-2 hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring">
      <span className="grid size-8 shrink-0 place-items-center rounded-md border bg-muted/50">
        <Icon aria-hidden className="size-4 text-muted-foreground" />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block text-sm font-medium wrap-anywhere">{name}</span>
        <span className="block text-xs text-muted-foreground">{meta.singularLabel}</span>
      </span>
      <ChevronRight aria-hidden className="size-3.5 shrink-0 text-muted-foreground group-hover:text-foreground" />
    </Link>
  );
}

export function bindingUsage(entries: ResourceBindingView[], uses: BindingUseView[]) {
  const aliases = new Map<string, string[]>();
  const consumers = new Map<string, Map<string, BindingUseView>>();
  for (const entry of entries) {
    if (!entry.secretId) continue;
    const names = aliases.get(entry.secretId) ?? [];
    names.push(entry.name);
    aliases.set(entry.secretId, names);
  }
  for (const use of uses) {
    const id = use.secretId ?? use.bindingId;
    if (!id) continue;
    const resources = consumers.get(id) ?? new Map<string, BindingUseView>();
    resources.set(use.resourceType + use.resourceId, use);
    consumers.set(id, resources);
  }
  return function renderUsage(row: BindingTableRow) {
    const names = row.secretId ? aliases.get(row.secretId) : undefined;
    const resources = consumers.get(row.secretId ?? row.id);
    const shared = names && names.length > 1;
    const count = resources?.size ?? 0;
    const label = count ? `${count} resource${count === 1 ? '' : 's'}` : 'None visible';
    return (
      <Popover>
        <PopoverTrigger asChild>
          <Button
            size="xs"
            variant="outline"
            aria-label={`View usage for ${row.name}`}
            aria-description={shared ? `${label}, shared secret` : label}
            className="group gap-1.5 tabular-nums data-[state=open]:bg-accent">
            <Link2 aria-hidden className="size-3.5 text-muted-foreground" />
            {label}
            {shared && <span className="text-muted-foreground">· Shared</span>}
            <ChevronDown aria-hidden className="text-muted-foreground group-data-[state=open]:rotate-180" />
          </Button>
        </PopoverTrigger>
        <PopoverContent
          align="end"
          collisionPadding={12}
          aria-label={`Usage for ${row.name}`}
          className="w-80 max-w-[calc(100vw-1.5rem)] max-h-[min(24rem,var(--radix-popover-content-available-height))] overflow-y-auto p-0">
          <div className="space-y-1.5 border-b px-4 py-3">
            <div className="flex items-center justify-between gap-2">
              <h3 className="text-sm font-semibold">{row.secretId ? 'Secret usage' : 'Binding usage'}</h3>
              <Badge variant="secondary">{count} visible</Badge>
            </div>
            {shared && <p className="text-xs text-muted-foreground wrap-anywhere">Shared by {names.join(', ')}</p>}
          </div>
          {resources ? (
            <ul className="p-1">
              {Array.from(resources, ([key, resource]) => (
                <li key={key}>
                  <UsageResource resource={resource} />
                </li>
              ))}
            </ul>
          ) : (
            <p className="px-4 py-3 text-sm text-muted-foreground">No linked resources are visible to you.</p>
          )}
          <p className="border-t bg-muted/30 px-4 py-2.5 text-xs text-muted-foreground">
            Shows direct references and last applied bindings on resources you can inspect.
          </p>
        </PopoverContent>
      </Popover>
    );
  };
}
