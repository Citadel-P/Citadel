import { useId, type ReactNode } from 'react';
import { Input } from '@/components/ui/input';
import { cn } from '@/lib/utils';

export function SecurityRuleRow({
  label,
  description,
  className,
  children,
}: {
  label: string;
  description?: string;
  className?: string;
  children: (id: string, descriptionId?: string) => ReactNode;
}) {
  const id = useId();
  return (
    <div className={cn('flex min-h-10 items-center justify-between gap-3 py-1.5', className)}>
      <div className="min-w-0">
        <label htmlFor={id} className="text-sm font-medium">
          {label}
        </label>
        {description && (
          <p id={id + '-description'} className="break-words text-xs text-muted-foreground">
            {description}
          </p>
        )}
      </div>
      {children(id, description ? id + '-description' : undefined)}
    </div>
  );
}

export function ResourceLimitInput({
  metric,
  value,
  onChange,
  required,
}: {
  metric: 'Cpu' | 'Memory';
  value: number | null | undefined;
  onChange: (value: number | null) => void;
  required?: boolean;
}) {
  const scale = metric === 'Cpu' ? 1e9 : 1048576;
  return (
    <label className="grid gap-1 text-sm">
      {metric === 'Cpu' ? 'Maximum CPU (cores)' : 'Maximum memory (MiB)'}
      <Input
        type="number"
        min="0"
        step="any"
        required={required}
        value={value == null ? '' : value / scale}
        onChange={(event) => onChange(event.target.value ? Math.round(Number(event.target.value) * scale) : null)}
      />
    </label>
  );
}
