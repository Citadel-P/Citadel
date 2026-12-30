import { useMemo } from 'react';
import { useSearchParams } from 'react-router';
import { Layers } from 'lucide-react';
import type { AuthorizedCredentialView } from '@/api/generated/api.types';
import { ResourceMultiFilter } from '@/components/custom/resource-filter';
import { CitadelIcons } from '@/lib/icons';
import { methodIcons, methodLabels, usageOption, usageOptions } from './methods';

const options = {
  usage: usageOptions.map(({ value, label, icon: Icon }) => ({ value, label, icon: <Icon className="size-3.5" /> })),
  method: (Object.keys(methodLabels) as (keyof typeof methodLabels)[]).map((value) => {
    const Icon = methodIcons[value];
    return { value, label: methodLabels[value], icon: <Icon aria-hidden className="size-3.5" /> };
  }),
};

function selected(params: URLSearchParams, key: keyof typeof options): string[] {
  return options[key].filter(({ value }) => params.getAll(key).includes(value)).map(({ value }) => value);
}

export function useCredentialFilters(items: AuthorizedCredentialView[]) {
  const [params] = useSearchParams();
  return useMemo(() => {
    const usages = selected(params, 'usage');
    const methods = selected(params, 'method');
    if (!usages.length && !methods.length) return items;
    return items.filter(
      (item) =>
        (!usages.length || usages.includes(usageOption(item.usage)?.value ?? item.usage)) &&
        (!methods.length || methods.includes(item.method)),
    );
  }, [items, params]);
}

export function CredentialFilters() {
  const [params, setParams] = useSearchParams();
  const filter = (key: keyof typeof options) => ({
    options: options[key],
    selected: selected(params, key),
    onChange: (values: string[]) =>
      setParams((current) => {
        const next = new URLSearchParams(current);
        next.delete(key);
        next.delete('page');
        next.delete('cursor');
        values.forEach((value) => next.append(key, value));
        return next;
      }),
  });
  return (
    <>
      <ResourceMultiFilter label="Resource type" icon={Layers} {...filter('usage')} />
      <ResourceMultiFilter label="Method" icon={CitadelIcons.Credential} {...filter('method')} />
    </>
  );
}
