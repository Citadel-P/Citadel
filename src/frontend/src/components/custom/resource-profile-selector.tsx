import { useId, useState } from 'react';
import { FieldNumber, ItemSelector } from '@/components/custom/form-builder';

export const resourceProfiles = {
  automatic: {
    label: 'Automatic',
    description: 'Resources will be allocated automatically by the platform',
    cpuCores: null,
    memoryMiB: null,
  },
  custom: {
    label: 'Custom',
    description: 'Set CPU and memory limits independently',
    cpuCores: null,
    memoryMiB: null,
  },
  xsmall: {
    label: 'X-Small',
    description: '0.25 CPU - 256 MB RAM',
    cpuCores: 0.25,
    memoryMiB: 256,
  },
  small: {
    label: 'Small',
    description: '0.5 CPU - 512 MB RAM',
    cpuCores: 0.5,
    memoryMiB: 512,
  },
  medium: {
    label: 'Medium',
    description: '0.5 CPU - 1 GB RAM',
    cpuCores: 0.5,
    memoryMiB: 1024,
  },
  large: {
    label: 'Large',
    description: '1.0 CPU - 2 GB RAM',
    cpuCores: 1,
    memoryMiB: 2048,
  },
  xlarge: {
    label: 'X-Large',
    description: '2.0 CPU - 4 GB RAM',
    cpuCores: 2,
    memoryMiB: 4096,
  },
} as const;

export type ResourceProfile = keyof typeof resourceProfiles;

export const findResourceProfile = (
  cpuCores: number | null | undefined,
  memoryMiB: number | null | undefined,
): ResourceProfile => {
  if (cpuCores == null && memoryMiB == null) return 'automatic';

  const match = Object.entries(resourceProfiles).find(
    ([key, profile]) => key !== 'automatic' && profile.cpuCores === cpuCores && profile.memoryMiB === memoryMiB,
  );
  return (match?.[0] as ResourceProfile | undefined) ?? 'custom';
};

// FormShell saves via a button, so native number input constraints alone do not gate a save.
export function validateResourceLimits(cpuCores?: number | null, memoryMiB?: number | null) {
  if (cpuCores != null && (!Number.isFinite(cpuCores) || cpuCores < 0.000000001))
    return 'Enter a positive CPU limit or leave it blank.';
  if (memoryMiB != null && (!Number.isInteger(memoryMiB) || memoryMiB < 1))
    return 'Use a whole number of MiB or leave the memory limit blank.';
  return null;
}

export function ResourceProfileSelector({
  value,
  onChange,
  limits,
  onLimitsChange,
  disabled,
}: {
  value: ResourceProfile;
  onChange: (profile: ResourceProfile) => void;
  limits: { cpuCores: number | null; memoryMiB: number | null };
  onLimitsChange: (limits: { cpuCores: number | null; memoryMiB: number | null }) => void;
  disabled?: boolean;
}) {
  const id = useId();
  const [editingCustom, setEditingCustom] = useState(false);
  const selected = editingCustom ? 'custom' : value;
  return (
    <div className="@container/limits space-y-3">
      <ItemSelector
        collection={resourceProfiles}
        value={selected}
        disabled={disabled}
        onChange={(profile) => {
          setEditingCustom(profile === 'custom');
          if (profile !== 'custom') onChange(profile);
        }}
      />
      {selected === 'custom' && (
        <div className="grid gap-3 @sm/limits:grid-cols-2">
          {(['cpuCores', 'memoryMiB'] as const).map((field) => {
            const cpu = field === 'cpuCores';
            const name = cpu ? 'CPU limit' : 'Memory limit';
            return (
              <div key={field} className="grid min-w-0 gap-1 text-xs text-muted-foreground">
                <label htmlFor={id + field}>{name}</label>
                <FieldNumber
                  id={id + field}
                  aria-label={name}
                  unit={cpu ? 'cores' : 'MiB'}
                  alternateUnit={cpu ? undefined : { label: 'GiB', factor: 1024 }}
                  step={cpu ? 'any' : 1}
                  min={cpu ? 0.000000001 : 1}
                  disabled={disabled}
                  value={limits[field]}
                  placeholder="Unlimited"
                  onChange={(next) => {
                    setEditingCustom(true);
                    onLimitsChange({ ...limits, [field]: next ?? null });
                  }}
                />
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
