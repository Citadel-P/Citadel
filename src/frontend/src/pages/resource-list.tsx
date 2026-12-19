import { useState, type ReactNode } from 'react';
import { ResourceReadError, type ResourceReadState } from '@/components/custom/resource-read-error';
import { canShowCachedResource } from '@/lib/request-error';

export function useListSearch() {
  const [search, setSearch] = useState('');
  const [searchKey, setSearchKey] = useState(0);
  function clearSearch() {
    setSearch('');
    setSearchKey((key) => key + 1);
  }
  return { search, setSearch, searchKey, clearSearch };
}

export function ResourceListContent({
  items,
  children,
  ...read
}: ResourceReadState & { items?: unknown[] | { items?: unknown[] }; children: ReactNode }) {
  const rows = Array.isArray(items) ? items : items?.items;
  const stale = !!read.error && !!rows?.length && canShowCachedResource(read.error);
  return (
    <>
      {!!read.error && <ResourceReadError page {...read} stale={stale} />}
      {(!read.error || stale) && children}
    </>
  );
}
