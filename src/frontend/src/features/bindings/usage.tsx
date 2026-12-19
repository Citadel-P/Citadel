import type { BindingUseView, ResourceBindingView } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import type { BindingTableRow } from '@/components/custom/resource-bindings-table';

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
    return (
      <Popover>
        <PopoverTrigger asChild>
          <Button size="sm" variant="link" className="h-auto p-0" aria-label={'View usage for ' + row.name}>
            {resources?.size ?? 0} visible{shared && ' · shared'}
          </Button>
        </PopoverTrigger>
        <PopoverContent align="start" className="max-h-80 overflow-y-auto space-y-2 text-xs">
          <h3 className="font-semibold">{row.secretId ? 'Secret usage' : 'Binding usage'}</h3>
          {shared && <p className="break-all">Shared by {names.join(', ')}</p>}
          <p className="text-muted-foreground">
            Includes direct references and last applied bindings on resources you can inspect.
          </p>
          {resources ? (
            Array.from(resources, ([key, use]) => (
              <div className="flex items-start justify-between gap-2" key={key}>
                <span className="break-all">{use.name}</span>
                <span className="shrink-0 text-muted-foreground">
                  {use.resourceType.replace(/([a-z])([A-Z])/g, '$1 $2')}
                </span>
              </div>
            ))
          ) : (
            <p>No visible uses.</p>
          )}
        </PopoverContent>
      </Popover>
    );
  };
}
