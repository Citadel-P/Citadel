import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import type { ComponentType } from 'react';

export const ToggleFilter = ({
  icon: Icon,
  label,
  pressed,
  onChange,
  className,
}: {
  icon: ComponentType<{ className?: string }>;
  label: string;
  pressed: boolean;
  onChange: (pressed: boolean) => void;
  className?: string;
}) => (
  <Button
    type="button"
    variant="outline"
    aria-pressed={pressed}
    className={cn(
      'h-(--control-height) shrink-0 rounded-sm px-2.5',
      pressed && 'border-primary/40 bg-primary/10 text-primary hover:bg-primary/15',
      className,
    )}
    onClick={() => onChange(!pressed)}>
    <Icon className="size-3.5" />
    {label}
  </Button>
);
