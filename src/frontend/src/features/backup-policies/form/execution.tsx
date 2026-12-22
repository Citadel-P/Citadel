import { CalendarClock, Settings2 } from 'lucide-react';
import { LookupResourceType } from '@/api/generated/api.types';
import { ResourceSelectorField } from '@/components/custom/common';
import {
  FieldNumber,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  FieldSwitch,
} from '@/components/custom/form-builder';
import { TimezoneSelectField } from '@/components/custom/timezone-select';
import { runWebhookGroup } from '@/components/custom/run-webhook';
import type { BackupPolicyFormValue } from './form';

export function executionSection({ disabled }: { disabled?: boolean }) {
  return defineSection<BackupPolicyFormValue>({
    title: 'Execution',
    items: [
      defineGroupField<BackupPolicyFormValue>({
        id: 'runtime',
        navigation: { icon: Settings2 },
        label: 'Runtime',
        items: [
          defineField<BackupPolicyFormValue, 'enabled'>({
            key: 'enabled',
            label: 'Enabled',
            inlineDescription: true,
            description: 'Disabled policies can be saved but cannot run on schedule.',
            render: (value, set) => (
              <FieldSwitch
                checked={value ?? true}
                id="backup-policy-enabled"
                disabled={disabled}
                onChange={(enabled) => set({ enabled })}
              />
            ),
          }),
          defineField<BackupPolicyFormValue, 'runAsActorId'>({
            key: 'runAsActorId',
            label: 'Run as',
            inlineDescription: true,
            description: 'Permissions are evaluated at run time for this identity.',
            render: (value, set) => (
              <ResourceSelectorField
                targetType={LookupResourceType.RunAsActor}
                selected={value ?? undefined}
                placeholder="Current user"
                disabled={disabled}
                onSelect={(actor) => set({ runAsActorId: actor?.id ?? null })}
              />
            ),
          }),
          defineField<BackupPolicyFormValue, 'timeoutSeconds'>({
            key: 'timeoutSeconds',
            label: 'Timeout',
            required: true,
            inlineDescription: true,
            description: 'Maximum backup duration in seconds.',
            validate: (value) => {
              const n = Number(value);
              if (!Number.isInteger(n) || n < 60 || n > 86400) {
                return 'Timeout must be a whole number between 60 and 86,400 seconds';
              }
              return null;
            },
            render: (value, set) => (
              <FieldNumber
                unit="s"
                min={60}
                max={86400}
                step={1}
                value={value ?? ''}
                disabled={disabled}
                onChange={(timeoutSeconds) => set({ timeoutSeconds })}
              />
            ),
          }),
          defineField<BackupPolicyFormValue, 'alertOnFailure'>({
            key: 'alertOnFailure',
            label: 'Alert On Failure',
            description:
              'Alert when a scheduled or webhook backup fails, times out, is interrupted, or is rejected. Manual runs do not send failure alerts.',
            render: (value, set) => (
              <FieldSwitch
                checked={value ?? true}
                id="backup-policy-alert-on-failure"
                disabled={disabled}
                onChange={(alertOnFailure) => set({ alertOnFailure })}
              />
            ),
          }),
        ],
      }),
    ],
  });
}

export function scheduleSection({
  id,
  disabled,
  automatedOperationsEnabled,
  currentScheduleEnabled,
}: {
  disabled?: boolean;
  id?: string;
  automatedOperationsEnabled: boolean;
  currentScheduleEnabled: boolean;
}) {
  return defineSection<BackupPolicyFormValue>({
    title: 'Schedule',
    items: [
      defineGroupField<BackupPolicyFormValue>({
        id: 'schedule',
        navigation: { icon: CalendarClock },
        label: 'Schedule',
        description: 'Run this policy automatically from a cron expression.',
        requiredLicense: automatedOperationsEnabled ? undefined : 'Team',
        items: [
          defineField<BackupPolicyFormValue, 'scheduleEnabled'>({
            key: 'scheduleEnabled',
            label: 'Enabled',
            render: (value, set) => (
              <FieldSwitch
                checked={value ?? false}
                id="backup-policy-schedule-enabled"
                disabled={disabled || (!value && !automatedOperationsEnabled)}
                onChange={(scheduleEnabled) => set({ scheduleEnabled })}
              />
            ),
          }),
          defineField<BackupPolicyFormValue, 'cron'>({
            key: 'cron',
            label: 'Cron',
            required: currentScheduleEnabled,
            disabled: !currentScheduleEnabled,
            validate: (value) =>
              currentScheduleEnabled && !String(value ?? '').trim()
                ? 'Cron is required when schedule is enabled'
                : null,
            render: (value, set) => (
              <FieldInput
                value={value ?? ''}
                placeholder="0 2 * * *"
                disabled={disabled || !currentScheduleEnabled || !automatedOperationsEnabled}
                onChange={(cron) => set({ cron })}
              />
            ),
          }),
          defineField<BackupPolicyFormValue, 'timeZone'>({
            key: 'timeZone',
            label: 'Time Zone',
            required: currentScheduleEnabled,
            disabled: !currentScheduleEnabled,
            render: (value, set) => (
              <TimezoneSelectField
                value={value ?? 'UTC'}
                disabled={disabled || !currentScheduleEnabled || !automatedOperationsEnabled}
                onChange={(timeZone) => set({ timeZone })}
                className="w-full max-w-lg"
              />
            ),
          }),
        ],
      }),
      runWebhookGroup({
        resourceType: 'backup-policy',
        resourceId: id,
        description: 'Allow a webhook to queue this backup policy through the shared listener.',
        automatedOperationsEnabled,
        disabled,
      }),
    ],
  });
}
