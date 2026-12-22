import type { ComponentProps, ReactNode } from 'react';
import * as RadioGroupPrimitive from '@radix-ui/react-radio-group';
import { cn } from '@/lib/utils';

type SegmentedControlProps = ComponentProps<typeof RadioGroupPrimitive.Root> & {
  size?: 'compact' | 'form';
  options: readonly { value: string; label: ReactNode; disabled?: boolean; title?: string; describedBy?: string }[];
};

export function SegmentedControl({ options, className, size = 'compact', ...props }: SegmentedControlProps) {
  return (
    <RadioGroupPrimitive.Root
      data-slot="segmented-control"
      orientation="horizontal"
      className={cn(
        'inline-flex h-7 w-fit items-center gap-0.5 rounded-md border bg-muted/40 p-px',
        size === 'form' && 'h-(--control-height) bg-muted/60 p-0.5',
        className,
      )}
      {...props}>
      {options.map(({ value, label, disabled, title, describedBy }) => (
        <RadioGroupPrimitive.Item
          key={value}
          value={value}
          disabled={disabled}
          title={title}
          aria-describedby={describedBy}
          className={cn(
            'inline-flex h-full items-center justify-center rounded-sm px-2 text-2xs font-medium leading-none whitespace-nowrap text-muted-foreground outline-none transition-colors hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-50 data-[state=checked]:bg-secondary data-[state=checked]:text-secondary-foreground motion-reduce:transition-none',
            size === 'form' &&
              'gap-1.5 px-3 text-sm font-normal text-foreground/70 data-[state=checked]:bg-background data-[state=checked]:text-foreground data-[state=checked]:shadow-xs',
          )}>
          {label}
        </RadioGroupPrimitive.Item>
      ))}
    </RadioGroupPrimitive.Root>
  );
}
