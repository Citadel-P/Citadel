import { TagPicker, useResolvedTagFilter } from '@/features/tags/components';
import { useRead } from '@/lib/hooks';
import type { TagView } from '@/api/generated/api.types';
import type { ComponentType } from 'react';
import { Clock } from 'lucide-react';
import { StatsRangePicker } from '@/components/custom/stats-range-picker';
import { Select, SelectTrigger, SelectValue, SelectContent, SelectItem } from '@/components/ui/select';
export const chartPalette = {
  Blue: 'var(--color-blue-500)',
  Green: 'var(--color-emerald-500)',
  Amber: 'var(--color-amber-500)',
  Violet: 'var(--color-violet-500)',
  Cyan: 'var(--color-cyan-500)',
};
export function Choice<T extends string>({
  label,
  value,
  options,
  icons,
  labels,
  change,
}: {
  label: string;
  value: T;
  options: readonly T[];
  icons?: Partial<Record<T, ComponentType<{ className?: string }>>>;
  labels?: Partial<Record<T, string>>;
  change: (v: T) => void;
}) {
  return (
    <div className="grid gap-1 text-sm">
      {label}
      <Select value={value} onValueChange={(v) => change(v as T)}>
        <SelectTrigger aria-label={label} className="w-full">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {options.map((v) => {
            const Icon: ComponentType<{ className?: string }> | undefined = icons?.[v];
            return (
              <SelectItem key={v} value={v}>
                {Icon && <Icon className="size-4 text-muted-foreground" />}
                {labels?.[v] ?? v}
              </SelectItem>
            );
          })}
        </SelectContent>
      </Select>
    </div>
  );
}
export function RangeField({ value, change }: { value: number; change: (v: number) => void }) {
  return (
    <div className="flex items-center gap-2">
      <span aria-hidden="true" className="text-xs font-medium text-muted-foreground">
        Chart range:
      </span>
      <StatsRangePicker
        showLabel={false}
        includeCalendarDays={false}
        label="Chart range"
        icon={<Clock className="size-4 text-muted-foreground" />}
        triggerClassName="h-(--control-height) w-auto gap-2 rounded-sm px-3 text-sm font-medium shadow-xs hover:bg-accent"
        range={{
          selection: { kind: 'relative', minutes: value },
          setSelection: (next) => {
            if (next.kind === 'relative') change(next.minutes);
          },
        }}
      />
    </div>
  );
}

const NO_TAGS: TagView[] = [];

export function ScopeField({
  value,
  change,
  label,
}: {
  value: string[];
  change: (tags: string[]) => void;
  label?: string;
}) {
  const { selection } = useResolvedTagFilter(value);
  const { data, isLoading } = useRead('listTags');
  const tags = data?.data.tags ?? NO_TAGS;
  const selected = [...selection].map(([key, name]) => {
    const tag = tags.find((item) => item.normalizedName === key);
    return { key, name: tag?.name ?? (name || 'Empty tag'), color: tag?.color };
  });
  return (
    <TagPicker
      label={label}
      selected={selected}
      available={tags.filter((tag) => !selection.has(tag.normalizedName))}
      onAdd={(tag) => change([...selection.values(), tag.name])}
      onRemove={(key) => change([...selection].filter(([k]) => k !== key).map(([, name]) => name))}
      addDisabled={isLoading}
      busy={isLoading}
      addLabel="Add tag filter"
      removeLabel={(name) => `Remove ${name} tag filter`}
    />
  );
}
