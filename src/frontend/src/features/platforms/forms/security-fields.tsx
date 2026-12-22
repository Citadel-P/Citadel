import type { PlatformWorkloadPolicy } from '@/api/generated/api.types';
import { useId, type ReactNode } from 'react';
import { FieldNumber } from '@/components/custom/form-controls';
import { cn } from '@/lib/utils';

export function SecurityRuleRow({
  label,
  description,
  className,
  readOnly,
  children,
}: {
  label: string;
  description?: string;
  className?: string;
  readOnly?: boolean;
  children: (id: string, descriptionId?: string) => ReactNode;
}) {
  const id = useId();
  return (
    <div className={cn('flex min-h-10 items-center justify-between gap-3 py-1.5', className)}>
      <div className="min-w-0">
        {readOnly ? (
          <span className="text-sm">{label}</span>
        ) : (
          <label htmlFor={id} className="text-sm">
            {label}
          </label>
        )}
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
      <label htmlFor={id}>
        {metric === 'Cpu' ? 'Maximum CPU' : 'Maximum memory'}
        <span className="sr-only">{metric === 'Cpu' ? ' (cores)' : ' (MiB)'}</span>
      </label>
      <FieldNumber
        id={id}
        unit={metric === 'Cpu' ? 'cores' : 'MiB'}
        min={0}
        max={max}
        step="any"
        required={required}
        placeholder={required ? undefined : 'No limit'}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? id + '-error' : undefined}
        value={value == null ? '' : value / scale}
        onChange={(value) => onChange(value != null ? Math.round(value * scale) : null)}
      />
      {error && (
        <p id={id + '-error'} className="text-xs text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}

export type HostCapacity = { cpuCores?: number; memoryBytes?: number };
const minimumNanoCpus = 10_000_000;
const minimumMemoryBytes = 6 * 1048576;

/**
 * Docker's smallest container limits, and the host's capacity on standalone Docker.
 * Saved ceilings are not rechecked, so a policy saved before a host shrank stays editable.
 */
export function limitCeilingErrors(
  policy: PlatformWorkloadPolicy,
  saved: PlatformWorkloadPolicy,
  capacity?: HostCapacity,
) {
  const changed = (value: number | null | undefined, previous: number | null | undefined) =>
    value != null && (!saved.restrictLimits || value !== previous) ? value : null;
  const cpu = changed(policy.maxNanoCpus, saved.maxNanoCpus);
  const memory = changed(policy.maxMemoryBytes, saved.maxMemoryBytes);
  return {
    missing:
      policy.maxNanoCpus == null && policy.maxMemoryBytes == null ? 'Set a CPU or memory ceiling to save.' : undefined,
    cpu:
      cpu == null
        ? undefined
        : cpu < minimumNanoCpus
          ? 'Use at least 0.01 cores.'
          : capacity?.cpuCores && cpu > capacity.cpuCores * 1e9
            ? `Use ${capacity.cpuCores} cores or less, this host's capacity.`
            : undefined,
    memory:
      memory == null
        ? undefined
        : memory < minimumMemoryBytes
          ? 'Use at least 6 MiB.'
          : capacity?.memoryBytes && memory > capacity.memoryBytes
            ? `Use ${Math.floor(capacity.memoryBytes / 1048576)} MiB or less, this host's capacity.`
            : undefined,
  };
}
