import { CitadelIcons } from '@/lib/icons';
import type { WebhookConfig } from '@/api/generated/api.types';
import type { GroupFieldConfig } from './form-builder';
import { WebhookConfigField } from './webhook-config-field';

type WebhookFields = { webhook?: WebhookConfig | null };

export function runWebhookGroup({
  resourceType,
  resourceId,
  description,
  automatedOperationsEnabled,
  disabled,
  duplicating,
  defaultBranch,
}: {
  resourceType: 'build' | 'script' | 'backup-policy';
  resourceId?: string;
  description: string;
  automatedOperationsEnabled: boolean;
  disabled?: boolean;
  duplicating?: boolean;
  defaultBranch?: string | null;
}) {
  return {
    kind: 'group',
    direction: 'vertical',
    id: 'webhook',
    navigation: { icon: CitadelIcons.Webhook },
    label: 'Webhook',
    items: [
      {
        kind: 'field',
        field: {
          key: 'webhook',
          label: 'Webhook',
          description,
          requiredLicense: automatedOperationsEnabled ? undefined : 'Team',
          render: (value: WebhookFields['webhook'], set: (patch: WebhookFields) => void) => (
            <WebhookConfigField
              resourceType={resourceType}
              resourceId={resourceId}
              execution="run"
              value={value ?? { enabled: false }}
              defaultBranch={defaultBranch}
              disabled={disabled}
              enableDisabled={duplicating || !automatedOperationsEnabled}
              onChange={(webhook) => set({ webhook })}
            />
          ),
        },
      },
    ],
  } satisfies GroupFieldConfig<WebhookFields>;
}

export function normalizeRunWebhook(webhook: WebhookConfig | null | undefined): WebhookConfig | null {
  if (!webhook) return null;
  return {
    ...webhook,
    ...(webhook.secret === undefined ? {} : { secret: webhook.secret?.trim() || null }),
    branchFilter: webhook.branchFilter?.trim() || null,
  };
}
