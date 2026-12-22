import { CitadelIcons } from '@/lib/icons';
import { methodIcons } from '@/features/credentials/methods';
import { useMutate } from '@/lib/hooks';
import { ownsErrorFeedback } from '@/lib/action-feedback';
import { notifyRequestError } from '@/lib/request-error';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogFooter,
  DialogTitle,
} from '@/components/ui/dialog';
import { ResourceSelectorField } from '@/components/custom/common';
import { LoaderCircle } from 'lucide-react';
import { toast } from 'sonner';
import { useEffect, useRef } from 'react';
import { type AuthorizedCredentialView } from '@/api/generated/api.types';
import {
  type ExternalDraft as ExternalSecretInput,
  emptyReference,
  isReferenceComplete,
  toExternalSecretTestInput,
} from '@/lib/resource-binding-input';
export function useExternalSecretTest(
  input: ExternalSecretInput,
  target?: { scope: import('@/api/generated/api.types').ResourceBindingScope; resourceId: string },
  sourceRevision?: number | string,
) {
  const testExternalSecret = useMutate('testExternalSecret', ownsErrorFeedback);
  const revision = useRef(0);
  useEffect(
    () => () => {
      revision.current++;
    },
    [input, target?.scope, target?.resourceId, sourceRevision],
  );
  const onTest = async () => {
    const attempt = ++revision.current;
    try {
      const result = await testExternalSecret.mutateAsync({
        query: target,
        data: toExternalSecretTestInput(input),
      });

      if (attempt !== revision.current) return;
      if (result.data.success) {
        toast.success(result.data.message);
      } else {
        toast.error(result.data.message);
      }
    } catch (error) {
      if (attempt === revision.current) notifyRequestError(error, { title: 'Failed to test external secret' });
    }
  };
  return { onTest, isTesting: testExternalSecret.isPending };
}

export const EditExternalSecretDialog = ({
  open,
  input,
  providers,
  isPending,
  stale = false,
  onOpenChange,
  onInputChange,
  onSave,
}: {
  open: boolean;
  input: ExternalSecretInput;
  providers: (Pick<AuthorizedCredentialView, 'id' | 'name'> & Partial<AuthorizedCredentialView>)[];
  isPending: boolean;
  stale?: boolean;
  onOpenChange: (open: boolean) => void;
  onInputChange: (input: ExternalSecretInput | ((prev: ExternalSecretInput) => ExternalSecretInput)) => void;
  onSave: () => void;
}) => {
  const provider = providers.find((p) => p.id === input.credentialId);
  const { isTesting, onTest } = useExternalSecretTest(
    input,
    undefined,
    stale || !open ? undefined : provider?.rowVersion,
  );
  const canSave = Boolean(input.name.trim() && provider && isReferenceComplete(input));

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-137.5" onInteractOutside={(e) => e.preventDefault()}>
        <DialogHeader>
          <DialogTitle icon={CitadelIcons.Secret}>Edit shared reference</DialogTitle>
          <DialogDescription>This changes the provider reference for every consumer of this secret.</DialogDescription>
        </DialogHeader>
        {stale && (
          <p role="alert" className="text-sm text-destructive">
            This saved secret changed or is no longer available. Reopen it to review the current source.
          </p>
        )}
        <fieldset disabled={stale || isPending || isTesting}>
          <ExternalSecretFields input={input} providers={providers} onInputChange={onInputChange} />
        </fieldset>
        <DialogFooter>
          <Button type="button" variant="outline" onClick={() => onOpenChange(false)} disabled={isPending || isTesting}>
            Cancel
          </Button>
          <Button
            type="button"
            variant="outline"
            onClick={onTest}
            disabled={stale || !canSave || isPending || isTesting}>
            Test {isTesting && <LoaderCircle className="ml-1 h-3.5 w-3.5 animate-spin" />}
          </Button>
          <Button type="button" onClick={onSave} disabled={stale || !canSave || isPending || isTesting}>
            Save {isPending && <LoaderCircle className="ml-1 h-3.5 w-3.5 animate-spin" />}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
};

export const ExternalSecretFields = ({
  input,
  providers,
  onInputChange,
  inline,
}: {
  inline?: boolean;
  input: ExternalSecretInput;
  providers: (Pick<AuthorizedCredentialView, 'id' | 'name'> & Partial<AuthorizedCredentialView>)[];
  onInputChange: (input: ExternalSecretInput | ((prev: ExternalSecretInput) => ExternalSecretInput)) => void;
}) => (
  <div className="grid gap-4">
    {!inline && (
      <>
        <LabeledInput
          label="Name"
          value={input.name}
          onChange={(name) => onInputChange((prev) => ({ ...prev, name }))}
          placeholder="API_KEY"
          description="Default runtime key used when this secret is added to a resource."
        />
        <div className="grid gap-1.5 text-sm">
          <span className="text-xs text-muted-foreground">Provider</span>
          <ResourceSelectorField
            aria-label="Provider"
            items={providers}
            getIcon={(item) => item.method && methodIcons[item.method]}
            selected={
              providers.find((provider) => provider.id === input.credentialId) ??
              (input.credentialId ? { id: input.credentialId, name: 'Unavailable credential' } : undefined)
            }
            allowClear={false}
            disabled={providers.length === 0}
            placeholder={providers.length ? 'Select provider' : 'No providers'}
            searchPlaceholder="Search providers..."
            onSelect={(provider) =>
              provider &&
              provider.id !== input.credentialId &&
              onInputChange((prev) => ({
                ...emptyReference(provider.id, providers.find((p) => p.id === provider.id)?.method),
                name: prev.name,
              }))
            }
          />
          <span className="text-xs text-muted-foreground">
            Manage connections in Credentials. Testing access reads the secret without displaying its value.
          </span>
        </div>
      </>
    )}
    {providers
      .filter((p) => p.id === input.credentialId)
      .map((p) => (
        <p className="text-xs text-muted-foreground break-all" key={p.id}>
          {[p.destination, p.mountPath, p.project, p.environment, p.config].filter(Boolean).join(' · ')}
        </p>
      ))}
    {input.method !== 'Doppler' && (
      <LabeledInput
        label={input.method === 'Infisical' ? 'Folder' : 'Secret path'}
        value={input.externalPath}
        onChange={(externalPath) => onInputChange((prev) => ({ ...prev, externalPath }))}
        placeholder={input.method === 'Infisical' ? '/' : 'apps/api/prod'}
        description={
          input.method === 'Infisical'
            ? 'Absolute folder. Use / for the root.'
            : 'Path inside the selected mount. Do not include the mount name, /v1, or /data.'
        }
      />
    )}
    <LabeledInput
      label="Secret key"
      value={input.externalKey}
      onChange={(externalKey) => onInputChange((prev) => ({ ...prev, externalKey }))}
      placeholder="api_key"
      description={
        input.method === 'VaultKvV2'
          ? 'Field name inside the Vault secret data object.'
          : 'Exact, case-sensitive provider key.'
      }
    />
    {input.method === 'VaultKvV2' && (
      <LabeledInput
        label="Version"
        type="number"
        value={input.externalVersion?.toString() ?? ''}
        onChange={(value) => onInputChange((prev) => ({ ...prev, externalVersion: value ? Number(value) : null }))}
        placeholder="Latest"
        description="Leave empty to resolve the latest version."
      />
    )}
  </div>
);

const LabeledInput = ({
  label,
  value,
  onChange,
  placeholder,
  type = 'text',
  description,
  disabled,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  type?: string;
  description?: string;
  disabled?: boolean;
}) => (
  <label className="grid gap-1.5 text-sm">
    <span className="text-xs text-muted-foreground">{label}</span>
    <Input
      type={type}
      value={value}
      disabled={disabled}
      placeholder={placeholder}
      onChange={(event) => onChange(event.target.value)}
    />
    {description && <span className="text-xs text-muted-foreground">{description}</span>}
  </label>
);
