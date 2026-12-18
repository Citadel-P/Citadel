import type { ComponentType } from 'react';
import { FilterX, Plus } from 'lucide-react';
import { Button } from '@/components/ui/button';
import type { EmptyStateContent } from '@/components/ui/empty-state';

export type AddAction = { title: string; disabled: boolean; onAdd: () => void };

export function ResourceAddButton({ action, small }: { action: AddAction; small?: boolean }) {
  return (
    <Button type="button" size={small ? 'sm' : 'default'} onClick={action.onAdd} disabled={action.disabled}>
      <Plus className={small ? 'size-3.5' : 'size-3'} />
      {action.title}
    </Button>
  );
}

type ResourceEmptyStateOptions = {
  /** Plural label shown in the page title, e.g. "Platforms". */
  label: string;
  Icon?: ComponentType<{ className?: string }>;
  isFiltered: boolean;
  onClearFilters: () => void;
  /** The page's own Add action, when the page offers one. */
  add?: AddAction;
  /** Resource-specific wording for the unfiltered state, e.g. inventory reported by Docker. */
  unfiltered?: { title?: string; description?: string };
};

/** Lowercase a label for use mid-sentence while keeping acronyms such as "OIDC". */
export const inSentence = (label: string) =>
  label
    .split(' ')
    .map((word) => (word === 'Git' || (word.length > 1 && word === word.toUpperCase()) ? word : word.toLowerCase()))
    .join(' ');

/** Default empty state for a resource list: explain what is missing and offer the next step. */
export function resourceEmptyState({
  label,
  Icon,
  isFiltered,
  onClearFilters,
  add,
  unfiltered,
}: ResourceEmptyStateOptions): EmptyStateContent {
  const name = inSentence(label);
  if (isFiltered) {
    return {
      icon: <FilterX />,
      title: `No ${name} match your search or filters`,
      description: 'Try a different search term, or clear the filters to see everything.',
      action: (
        <Button type="button" variant="outline" size="sm" onClick={onClearFilters}>
          <FilterX className="size-3.5" />
          Clear filters
        </Button>
      ),
    };
  }
  return {
    icon: Icon ? <Icon /> : undefined,
    title: unfiltered?.title ?? `No ${name} yet`,
    description: unfiltered?.description
      ? unfiltered.description
      : add
        ? add.disabled
          ? `You need write access to add ${name}. Ask an administrator if you need one.`
          : 'Get started by adding the first one.'
        : undefined,
    action: add && !add.disabled ? <ResourceAddButton action={add} small /> : undefined,
  };
}
