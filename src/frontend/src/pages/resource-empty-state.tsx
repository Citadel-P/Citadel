import type { ComponentType } from 'react';
import { FilterX, Plus } from 'lucide-react';
import { Button } from '@/components/ui/button';
import type { EmptyStateContent } from '@/components/ui/empty-state';

type ResourceEmptyStateOptions = {
  /** Plural label shown in the page title, e.g. "Platforms". */
  label: string;
  Icon?: ComponentType<{ className?: string }>;
  isFiltered: boolean;
  onClearFilters: () => void;
  /** The page's own Add action, when the page offers one. */
  add?: { title: string; disabled: boolean; onAdd: () => void };
  /** Resource-specific wording for the unfiltered state, e.g. inventory reported by Docker. */
  unfiltered?: { title?: string; description?: string };
};

/** Readable form of a route-style plural such as "BackupPolicies" → "Backup Policies". */
export const humanizeResourceLabel = (label: string) => label.replace(/([a-z])([A-Z])/g, '$1 $2');

/** Lowercase a label for use mid-sentence while keeping acronyms such as "OIDC". */
export const inSentence = (label: string) =>
  label
    .split(' ')
    .map((word) => (word.length > 1 && word === word.toUpperCase() ? word : word.toLowerCase()))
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
    action:
      add && !add.disabled ? (
        <Button type="button" size="sm" onClick={add.onAdd}>
          <Plus className="size-3.5" />
          {add.title}
        </Button>
      ) : undefined,
  };
}
