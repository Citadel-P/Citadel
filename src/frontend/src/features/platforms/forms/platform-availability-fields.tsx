import { defineField, FieldInput, FieldSegmentedControl, FieldSwitch } from '@/components/custom/form-builder';
import { formatDateTime, getBrowserTimezone, parseCitadelDate } from '@/lib/date-time';
import type { PlatformFormInput } from './hooks/usePlatformForm';

const resumeOptions = [
  { value: 'manual', label: 'Manually' },
  { value: '30', label: '30 min' },
  { value: '60', label: '1 hour' },
  { value: '240', label: '4 hours' },
  { value: '1440', label: '24 hours' },
  { value: 'custom', label: 'Custom' },
] as const;

const validateResumeTime = (time?: string | null) =>
  time != null && !(Date.parse(time) > Date.now()) ? 'Choose a future date and time.' : null;

const localMinute = (date: Date) =>
  new Date(date.getTime() - date.getTimezoneOffset() * 60000).toISOString().slice(0, 16);

function ResumeTime({
  value,
  preset,
  onChange,
  disabled,
}: {
  value?: string | null;
  preset?: string;
  onChange: (time: string | null, preset?: string) => void;
  disabled?: boolean;
}) {
  // Presets are shortcuts. Restored deadlines are absolute and never restart a timer.
  const choice = value == null ? 'manual' : (preset ?? 'custom');
  const zone = getBrowserTimezone();
  const date = parseCitadelDate(value);
  return (
    <div className="min-w-0 space-y-2">
      <FieldSegmentedControl
        value={choice}
        options={resumeOptions}
        disabled={disabled}
        onChange={(next) => {
          if (next === 'manual' || next === 'custom') {
            onChange(next === 'manual' ? null : (value ?? ''));
            return;
          }
          onChange(new Date(Date.now() + Number(next) * 60000).toISOString(), next);
        }}
      />
      {choice === 'custom' && (
        <FieldInput
          type="datetime-local"
          aria-label="Resume date and time"
          disabled={disabled}
          value={date ? localMinute(date) : ''}
          onChange={(time) => onChange(time ? new Date(time).toISOString() : '')}
        />
      )}
      <p className="text-sm text-muted-foreground" aria-live="polite">
        {choice === 'manual'
          ? 'Monitoring stays paused until you enable this Platform.'
          : choice === 'custom'
            ? `Local time (${zone})`
            : `Manual pause ends ${formatDateTime(value, zone, undefined)} (${zone}).`}
      </p>
    </div>
  );
}

export function platformAvailabilityFields({
  disabled,
  manualPause,
  resumePreset,
  verifyConnection,
}: {
  disabled?: boolean;
  manualPause: boolean;
  resumePreset?: string;
  verifyConnection: boolean;
}) {
  return [
    defineField<PlatformFormInput, 'enabled'>({
      key: 'enabled',
      label: 'Enabled',
      description:
        verifyConnection && manualPause
          ? 'Citadel checks Docker once during registration, then pauses monitoring, connectivity alerts and management operations.'
          : 'Turning this off pauses monitoring, connectivity alerts and management operations. Running workloads stay in place.',
      render: (value, set) => (
        <FieldSwitch
          id="platform-enabled"
          checked={value !== false}
          disabled={disabled}
          onChange={(enabled) => set({ enabled, resumeAt: null, resumePreset: undefined, reason: null })}
        />
      ),
    }),
    ...(manualPause
      ? [
          defineField<PlatformFormInput, 'resumeAt'>({
            key: 'resumeAt',
            label: 'Resume',
            validate: validateResumeTime,
            render: (value, set) => (
              <ResumeTime
                value={value}
                preset={resumePreset}
                disabled={disabled}
                onChange={(resumeAt, preset) => set({ resumeAt, resumePreset: preset })}
              />
            ),
          }),
          defineField<PlatformFormInput, 'reason'>({
            key: 'reason',
            label: 'Reason',
            render: (value, set) => (
              <FieldInput
                disabled={disabled}
                value={value ?? ''}
                placeholder="Optional, visible to Platform readers"
                onChange={(reason) => set({ reason: reason || null })}
              />
            ),
          }),
        ]
      : []),
  ];
}
