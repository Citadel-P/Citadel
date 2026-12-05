import { Fragment, useId, type ComponentType, type ReactNode } from 'react';
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectSeparator,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { cn } from '@/lib/utils';

export type DescribedOption<T extends string> = {
  value: T;
  label: ReactNode;
  description?: ReactNode;
  icon?: ComponentType<{ className?: string }>;
  group?: string;
  disabled?: boolean;
  trailing?: ReactNode;
  selectedLabel?: ReactNode;
};

export function DescribedSelect<T extends string>({
  value,
  onValueChange,
  options,
  placeholder,
  disabled,
  className,
  contentClassName,
  align,
  showDescriptions = true,
  ...trigger
}: {
  value: T | undefined;
  onValueChange: (value: T) => void;
  options: readonly DescribedOption<T>[];
  placeholder?: string;
  disabled?: boolean;
  className?: string;
  contentClassName?: string;
  align?: 'start' | 'center' | 'end';
  showDescriptions?: boolean;
  id?: string;
  'aria-label'?: string;
  'aria-describedby'?: string;
  'aria-invalid'?: boolean;
}) {
  const baseId = useId();
  const selected = options.find((option) => option.value === value);
  const SelectedIcon = selected?.icon;
  const groups = new Map<string, DescribedOption<T>[]>();
  for (const option of options) {
    const group = option.group ?? '';
    groups.set(group, [...(groups.get(group) ?? []), option]);
  }
  const grouped = [...groups.keys()].some(Boolean);
  return (
    <Select
      value={selected ? selected.value : ''}
      onValueChange={(next) => onValueChange(next as T)}
      disabled={disabled}>
      <SelectTrigger
        className={cn(
          grouped &&
            'hover:border-muted-foreground/40 focus-visible:ring-2 focus-visible:ring-ring/20 data-[state=open]:border-ring/50',
          className,
        )}
        {...trigger}>
        <SelectValue placeholder={placeholder}>
          {selected && (
            <span className="flex min-w-0 items-center gap-2">
              {SelectedIcon && <SelectedIcon className="size-4 shrink-0" aria-hidden="true" />}
              {selected.selectedLabel ?? selected.label}
            </span>
          )}
        </SelectValue>
      </SelectTrigger>
      <SelectContent
        align={align}
        className={cn(
          grouped && 'w-(--radix-select-trigger-width) max-w-[calc(100vw-2rem)] rounded-lg shadow-lg',
          contentClassName,
        )}>
        {[...groups].map(([group, items], index) => (
          <Fragment key={group}>
            {grouped && index > 0 && <SelectSeparator className="mx-2 my-1" />}
            <SelectGroup className={grouped ? 'px-1 py-1' : undefined}>
              {group && (
                <SelectLabel className="px-2 pb-1.5 pt-1 text-2xs font-medium tracking-wide text-muted-foreground">
                  {group}
                </SelectLabel>
              )}
              {items.map(({ value: option, label, description, icon: Icon, disabled: unavailable, trailing }) => {
                const id = `${baseId}-${options.findIndex((candidate) => candidate.value === option)}`;
                const described = showDescriptions && description;
                return (
                  <SelectItem
                    key={option}
                    value={option}
                    disabled={unavailable}
                    textValue={typeof label === 'string' ? label : undefined}
                    aria-labelledby={trailing ? `${id}-label ${id}-trailing` : `${id}-label`}
                    aria-describedby={described ? `${id}-description` : undefined}
                    className={cn(
                      grouped &&
                        'my-0.5 rounded-md py-2 pr-9 data-[state=checked]:bg-accent/60 data-[state=checked]:font-medium',
                    )}>
                    <span className="flex min-w-0 flex-1 items-start gap-2.5">
                      {Icon && <Icon className="mt-0.5 size-4 shrink-0" aria-hidden="true" />}
                      <span className="flex min-w-0 flex-1 flex-col whitespace-normal">
                        <span id={`${id}-label`} className={described ? 'font-medium' : undefined}>
                          {label}
                        </span>
                        {described && (
                          <span id={`${id}-description`} className="text-xs text-muted-foreground">
                            {description}
                          </span>
                        )}
                      </span>
                      {trailing && (
                        <span id={`${id}-trailing`} className="shrink-0 self-center">
                          {trailing}
                        </span>
                      )}
                    </span>
                  </SelectItem>
                );
              })}
            </SelectGroup>
          </Fragment>
        ))}
      </SelectContent>
    </Select>
  );
}
