import { useState } from 'react';
import { Input } from '@/components/ui/input';
import { ItemSelector } from '@/components/custom/form-builder';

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
  const [editingCustom, setEditingCustom] = useState(false);
  const selected = editingCustom ? 'custom' : value;
  return (
    <div className="space-y-3">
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
        <div className="grid gap-3 sm:grid-cols-2">
          {(['cpuCores', 'memoryMiB'] as const).map((field) => (
            <label key={field} className="grid gap-1">
              {field === 'cpuCores' ? 'CPU limit (cores)' : 'Memory limit (MiB)'}
              <Input
                type="number"
                step={field === 'cpuCores' ? 'any' : 1}
                min={field === 'cpuCores' ? 0.000000001 : 1}
                disabled={disabled}
                value={limits[field] ?? ''}
                placeholder="Unlimited"
                onChange={(event) => {
                  const input = event.currentTarget;
                  if (input.validity.valid) {
                    setEditingCustom(true);
                    onLimitsChange({ ...limits, [field]: input.value === '' ? null : input.valueAsNumber });
                  }
                }}
              />
            </label>
          ))}
        </div>
      )}
    </div>
  );
}
