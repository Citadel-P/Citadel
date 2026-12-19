import { useState } from 'react';
import { Link } from 'react-router';
import { ExternalLink, Globe, Plus } from 'lucide-react';
import { toast } from 'sonner';
import { useQueryClient } from '@tanstack/react-query';
import { Authentication, CredentialMethod as Method, RegistryKind } from '@/api/generated/api.types';
import type { ResourceResponse } from '@/api/types';
import { AlertMessage } from '@/components/custom/alert-message';
import { ResourceSelectorField } from '@/components/custom/common';
import { FormFieldAccessibilityContext } from '@/components/custom/form-field-accessibility';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogTrigger,
  DialogTitle,
  DialogDescription,
  DialogContent,
  DialogHeader,
} from '@/components/ui/dialog';
import { containsCredential } from '@/lib/form-drafts';
import { CitadelIcons } from '@/lib/icons';
import { CredentialForm } from './form/form';
import { methodLabels, type Usage } from './methods';
import { credentialKeys } from './queries';
import { useCredentialsGroup } from './useCredentialsGroup';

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
  usage: Exclude<Usage, 'SecretProvider'>;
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
  const { data, credentials, isError, isLoading, isFetching, refetch } = useCredentialsGroup([], true);
  if (containsCredential(target, usage === 'Git' ? 'url' : 'registryHost')) {
    return (
      <div role="alert">
        <AlertMessage type="error" title="Remove the embedded login before choosing authentication." />
      </div>
    );
  }
  const destination = usage === 'Git' ? gitDestination(target) : target.trim().toLowerCase();
  const method = provider ? Method[provider] : destination.startsWith('ssh:') ? Method.SshKey : undefined;
  const compatible = (item: NonNullable<typeof credentials>[number]) =>
    item.canUse &&
    item.usage === usage &&
    (!method || item.method === method) &&
    (!destination || item.destination === destination);
  const items = (credentials ?? []).filter(compatible);
  // An unchanged association is safe to keep even when the actor cannot select it again.
  const keeping = !value && existing?.authenticated;
  const linked = keeping ? credentials?.find((item) => item.id === existing.credentialId) : undefined;
  const selected = value?.kind === 'Credential' ? items.find((item) => item.id === value.credentialId) : linked;
  const canCreate = !!data?.data.capabilities.canWrite && !disabled && !isError;
  const allowAnonymous =
    provider !== RegistryKind.DockerHub && (usage !== 'Git' || (!!destination && !destination.startsWith('ssh:')));
  const anonymous = value?.kind === 'Anonymous' || (!value && existing?.authenticated === false);
  const placeholder = anonymous ? 'Anonymous' : keeping ? 'Existing credential' : 'Choose authentication';
  const unavailable = value?.kind === 'Credential' && !selected && !!data;
  const relativePath = usage === 'Git' && !destination && target ? '/' + target : '';

  return (
    <div className="grid min-w-0 max-w-lg gap-2">
      <div className="flex min-w-0 flex-col gap-2 sm:flex-row">
        <ResourceSelectorField
          aria-label="Credential"
          className="min-w-0 sm:flex-1"
          items={isError ? [] : items}
          selected={isError ? undefined : selected}
          placeholder={placeholder}
          disabled={disabled || (isError && !allowAnonymous)}
          searchPlaceholder="Search compatible credentials"
          emptyMessage={isLoading ? 'Loading credentials…' : 'No matching credentials.'}
          clearLabel="Use anonymous access"
          clearSelected={anonymous}
          allowClear={allowAnonymous}
          onSelect={(item) => {
            if (item) onChange({ kind: 'Credential', credentialId: item.id });
            else if (allowAnonymous) onChange({ kind: 'Anonymous' });
          }}
          renderItem={(item) => (
            <span className="flex min-w-0 items-start gap-2.5">
              <CitadelIcons.Credential aria-hidden className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
              <span className="grid min-w-0 gap-0.5">
                <span className="break-all font-medium">{item.name}</span>
                <span className="text-xs text-muted-foreground [overflow-wrap:anywhere]">
                  {methodLabels[item.method]}
                  {!destination && <> · {item.destination}</>}
                </span>
              </span>
            </span>
          )}
        />
        {canCreate && (
          <Dialog open={open} onOpenChange={setOpen}>
            <DialogTrigger asChild>
              <Button type="button" variant="outline">
                <Plus aria-hidden />
                Create credential
              </Button>
            </DialogTrigger>
            <DialogContent className="flex max-h-[90dvh] flex-col gap-0 overflow-hidden p-0">
              <DialogHeader className="px-(--surface-padding) py-4 pr-12">
                <DialogTitle className="flex items-center gap-2">
                  <CitadelIcons.Credential aria-hidden className="size-5 text-muted-foreground" />
                  Create credential
                </DialogTitle>
                <DialogDescription>
                  This credential is saved separately, even if you cancel the{' '}
                  {usage === 'Git' ? 'Git repository' : 'container registry'} form.
                </DialogDescription>
              </DialogHeader>
              <FormFieldAccessibilityContext.Provider value={undefined}>
                <CredentialForm
                  mode="add"
                  inline
                  disabled={disabled}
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
      {isError ? (
        <div role="alert">
          <AlertMessage
            type="error"
            defaultExpanded
            action={
              <Button type="button" size="sm" variant="outline" disabled={isFetching} onClick={() => void refetch()}>
                Retry
              </Button>
            }>
            Could not load compatible credentials.
          </AlertMessage>
        </div>
      ) : unavailable ? (
        <div role="alert">
          <AlertMessage type="warning" defaultExpanded>
            This selection is unavailable. Choose a compatible credential.
          </AlertMessage>
        </div>
      ) : selected ? (
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-x-3 gap-y-1 text-xs">
          <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-muted-foreground">
            <span>{methodLabels[selected.method]}</span>
            <span className="font-mono [overflow-wrap:anywhere]">
              {selected.destination}
              {relativePath}
            </span>
          </span>
          {selected.capabilities?.canRead && (
            <Link
              className="table-link inline-flex items-center gap-1"
              target="_blank"
              rel="noopener noreferrer"
              to={'/credentials/edit/' + selected.id}>
              View credential <ExternalLink aria-hidden className="size-3" />
              <span className="sr-only"> (opens in a new tab)</span>
            </Link>
          )}
        </div>
      ) : (
        <p className="text-xs leading-relaxed text-muted-foreground [overflow-wrap:anywhere]">
          {keeping ? (
            'Leave this unchanged to keep the existing credential.'
          ) : anonymous ? (
            <span className="inline-flex items-center gap-1.5">
              <Globe aria-hidden className="size-3.5" />
              No login will be sent.
            </span>
          ) : (
            <AccessHint usage={usage} destination={destination} allowAnonymous={allowAnonymous} />
          )}
        </p>
      )}
    </div>
  );
}

function AccessHint({
  usage,
  destination,
  allowAnonymous,
}: {
  usage: Exclude<Usage, 'SecretProvider'>;
  destination: string;
  allowAnonymous: boolean;
}) {
  if (!destination) {
    return usage === 'Git'
      ? 'For a relative path, choose a credential to supply the Git host.'
      : 'Enter a registry host to narrow the list of credentials.';
  }
  const host = <span className="font-mono">{destination}</span>;
  if (allowAnonymous) return <>Choose a credential for {host} or use anonymous access.</>;
  return (
    <>
      Choose {usage === 'Git' ? 'an SSH key' : 'a Docker Hub credential'} for {host}.
    </>
  );
}
