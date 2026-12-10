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
        <label htmlFor={id} className="text-sm">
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
  className,
  max,
  error,
}: {
  metric: 'Cpu' | 'Memory';
  value: number | null | undefined;
  onChange: (value: number | null) => void;
  required?: boolean;
  className?: string;
  /** Upper bound in the input's unit (cores or MiB). */
  max?: number;
  error?: string;
}) {
  const id = useId();
  const scale = metric === 'Cpu' ? 1e9 : 1048576;
  return (
    <div className={cn('grid content-start gap-1 text-sm', className)}>
      <label htmlFor={id}>{metric === 'Cpu' ? 'Maximum CPU (cores)' : 'Maximum memory (MiB)'}</label>
      <Input
        id={id}
        type="number"
        min="0"
        max={max}
        step="any"
        required={required}
        placeholder={required ? undefined : 'No limit'}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? id + '-error' : undefined}
        value={value == null ? '' : value / scale}
        onChange={(event) => onChange(event.target.value ? Math.round(Number(event.target.value) * scale) : null)}
      />
      {error && (
        <p id={id + '-error'} className="text-xs text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}
