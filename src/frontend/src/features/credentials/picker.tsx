import { useQueryClient } from '@tanstack/react-query';
import type { ResourceResponse } from '@/api/types';
import { credentialKeys } from './queries';
import { FormFieldAccessibilityContext } from '@/components/custom/form-field-accessibility';
import { useState } from 'react';
import { containsCredential } from '@/lib/form-drafts';
import { toast } from 'sonner';
import { Authentication, CredentialMethod as Method, RegistryKind } from '@/api/generated/api.types';
import { useCredentialsGroup } from './useCredentialsGroup';
import { Button } from '@/components/ui/button';
import { Dialog, DialogTrigger, DialogTitle, DialogDescription, DialogContent } from '@/components/ui/dialog';
import { ResourceSelectorField } from '@/components/custom/common';
import { CredentialForm, Usage } from './form/form';

export function gitDestination(target: string) {
  try {
    const scp = /^[\w.-]+@([^/:]+):[^/]/.exec(target);
    const url = new URL(scp ? 'ssh://' + scp[1] : target);
    if (!['https:', 'http:', 'ssh:'].includes(url.protocol)) return '';
    if (url.protocol === 'ssh:' && url.port === '22') url.port = '';
    return url.protocol + '//' + url.host.toLowerCase();
  } catch {
    return '';
  }
}

type Props = {
  usage: Usage;
  target: string;
  provider?: RegistryKind;
  existing?: { authenticated: boolean; credentialId?: string | null };
  value?: Authentication | null;
  disabled?: boolean;
  onChange: (value: Authentication) => void;
};
export function CredentialPicker({ usage, target, provider, existing, value, disabled, onChange }: Props) {
  const [open, setOpen] = useState(false);
  const client = useQueryClient();
  const { data, credentials, isError } = useCredentialsGroup([], true);
  if (containsCredential(target, usage === 'Git' ? 'url' : 'registryHost')) {
    return <p role="alert">Remove the embedded login before choosing authentication.</p>;
  }
  const destination = usage === 'Git' ? gitDestination(target) : target.trim().toLowerCase();
  const method = provider ? Method[provider] : destination.startsWith('ssh:') ? Method.SshKey : undefined;
  const compatible = (item: NonNullable<typeof credentials>[number]) =>
    item.canUse &&
    item.usage === usage &&
    (!method || item.method === method) &&
    (!destination || item.destination === destination);
  const items = (credentials ?? []).filter(compatible);
  const linked = credentials?.find((item) => item.id === existing?.credentialId);
  const selected = value?.kind === 'Credential' ? items.find((item) => item.id === value.credentialId) : undefined;
  const canCreate = !!data?.data.capabilities.canWrite && !disabled;
  const anonymous =
    provider !== RegistryKind.DockerHub && (usage !== 'Git' || (!!destination && !destination.startsWith('ssh:')));
  const current =
    value?.kind === 'Anonymous'
      ? 'Anonymous'
      : value
        ? 'Choose a credential'
        : existing?.authenticated
          ? (linked?.name ?? 'Existing credential')
          : existing
            ? 'Anonymous'
            : 'Choose authentication';
  return (
    <div className="grid gap-2">
      <ResourceSelectorField
        aria-label="Credential"
        items={items}
        selected={selected}
        placeholder={current}
        disabled={disabled}
        searchPlaceholder="Search compatible credentials"
        clearLabel="Anonymous"
        allowClear={anonymous}
        onSelect={(item) => {
          if (item) onChange({ kind: 'Credential', credentialId: item.id });
          else if (anonymous) onChange({ kind: 'Anonymous' });
        }}
        renderItem={(item) => (
          <span>
            {item.name} · {item.method} · {item.destination}
          </span>
        )}
      />
      {isError && <p role="alert">Could not load compatible credentials. Retry before changing access.</p>}
      {value?.kind === 'Credential' && !selected && data && (
        <p role="alert">This selection is unavailable. Choose a compatible credential.</p>
      )}
      {selected && (
        <p className="text-sm break-all">
          {selected.destination}
          {usage === 'Git' && !destination ? '/' + target : ''}
        </p>
      )}
      {anonymous && (
        <Button disabled={disabled} type="button" variant="outline" onClick={() => onChange({ kind: 'Anonymous' })}>
          Use anonymous access
        </Button>
      )}
      {canCreate && (
        <Dialog open={open} onOpenChange={setOpen}>
          <DialogTrigger asChild>
            <Button type="button" variant="outline">
              Create credential
            </Button>
          </DialogTrigger>
          <DialogContent className="max-h-[90vh] overflow-y-auto">
            <DialogTitle>Create credential</DialogTitle>
            <DialogDescription>
              Saving creates a separate credential. Cancelling the parent form will keep it.
            </DialogDescription>
            <FormFieldAccessibilityContext.Provider value={undefined}>
              <CredentialForm
                mode="add"
                inline
                usage={usage}
                method={method}
                destination={destination}
                onClose={() => setOpen(false)}
                onCreated={(created) => {
                  setOpen(false);
                  // The form already refreshed active lists. Use that authorized response.
                  const result = client.getQueryData<ResourceResponse<'listCredentials'>>(credentialKeys.list());
                  if (result?.data.credentials.some((item) => item.id === created.id && compatible(item)))
                    onChange({ kind: 'Credential', credentialId: created.id });
                  else
                    toast.info(
                      'Credential saved separately. Refresh the list and check Use permission before attaching it.',
                    );
                }}
              />
            </FormFieldAccessibilityContext.Provider>
          </DialogContent>
        </Dialog>
      )}
    </div>
  );
}
