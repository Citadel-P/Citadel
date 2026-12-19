type SearchValue = string | null | undefined;

export function filterByText<T>(items: T[], search: string, fields: (item: T) => readonly SearchValue[]): T[] {
  if (!search.trim()) return items;
  const term = search.toLowerCase();
  return items.filter((item) => fields(item).some((value) => value?.toLowerCase().includes(term)));
}

export function filterByNameAndId<T extends { name?: SearchValue; id?: SearchValue }>(items: T[], search: string) {
  return filterByText(items, search, (item) => [item.name, item.id]);
}
