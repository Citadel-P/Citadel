import { useMutate } from '@/lib/hooks';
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
import { type ExternalSecretInput } from '@/api/generated/api.types';
import { toExternalSecretTestInput } from '@/lib/resource-binding-input';
export function useExternalSecretTest(
  input: ExternalSecretInput,
  target?: { scope: import('@/api/generated/api.types').ResourceBindingScope; resourceId: string },
) {
  const testExternalSecret = useMutate('testExternalSecret');
  const onTest = async () => {
    try {
      const result = await testExternalSecret.mutateAsync({
        query: target,
        data: toExternalSecretTestInput(input),
      });

      if (result.data.success) {
        toast.success(result.data.message);
      } else {
        toast.error(result.data.message);
      }
    } catch {
      toast.error(testExternalSecret.validationErrors ?? 'Failed to test external secret');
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
  providers: { id: string; name: string }[];
  isPending: boolean;
  stale?: boolean;
  onOpenChange: (open: boolean) => void;
  onInputChange: (input: ExternalSecretInput | ((prev: ExternalSecretInput) => ExternalSecretInput)) => void;
  onSave: () => void;
}) => {
  const { isTesting, onTest } = useExternalSecretTest(input);
  const canSave = Boolean(
    input.name.trim() && input.credentialId && input.externalPath.trim() && input.externalKey.trim(),
  );

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-137.5" onInteractOutside={(e) => e.preventDefault()}>
        <DialogHeader>
          <DialogTitle>Edit Stored Secret</DialogTitle>
          <DialogDescription>
            Update the Vault reference used by resource secret keys. Existing bindings keep pointing to this stored
            secret.
          </DialogDescription>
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
  providers: { id: string; name: string }[];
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
            selected={
              providers.find((provider) => provider.id === input.credentialId) ??
              (input.credentialId ? { id: input.credentialId, name: input.credentialId } : undefined)
            }
            allowClear={false}
            disabled={providers.length === 0}
            placeholder={providers.length ? 'Select provider' : 'No providers'}
            searchPlaceholder="Search providers..."
            onSelect={(provider) => provider && onInputChange((prev) => ({ ...prev, credentialId: provider.id }))}
          />
          <span className="text-xs text-muted-foreground">
            Manage connections in Credentials. The secret value is fetched only during apply.
          </span>
        </div>
      </>
    )}
    <LabeledInput
      label="Secret path"
      value={input.externalPath}
      onChange={(externalPath) => onInputChange((prev) => ({ ...prev, externalPath }))}
      placeholder="apps/api/prod"
      description="Path inside the selected mount. Do not include the mount name, /v1, or /data."
    />
    <LabeledInput
      label="Secret key"
      value={input.externalKey}
      onChange={(externalKey) => onInputChange((prev) => ({ ...prev, externalKey }))}
      placeholder="api_key"
      description="Field name inside the Vault secret data object."
    />
    <LabeledInput
      label="Version"
      type="number"
      value={input.externalVersion?.toString() ?? ''}
      onChange={(value) => onInputChange((prev) => ({ ...prev, externalVersion: value ? Number(value) : null }))}
      placeholder="Latest"
      description="Leave empty to resolve the latest version."
    />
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
