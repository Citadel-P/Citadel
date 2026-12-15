import { TableSelectionScope } from '@/components/ui/table-selection';
import type { ResourceResponse } from '@/api/types';
import { useWorkloadReconciliation } from '@/hooks/useWorkloadReconciliation';
import { EmptyValue } from '@/features/tags/components';
import { useRemoveResourceAction } from '@/components/custom/useSettledResourceAction';
import { ResourceSelectorField } from '@/components/custom/common';
import {
  NewResourceBinding,
  ResourceBindingKind,
  SecretDeliveryMode,
  ResourceBindingView,
  ResourceBindingScope,
  ExternalSecretInput,
  InternalSecretInput,
  SecretProviderType,
  TestExternalSecretInput,
  SecretDefinitionView,
  SecretProviderView,
  ExternalSecretPatch,
  ResourceBindingInput,
} from '@/api/generated/api.types';
import { ActionBar } from '@/components/custom/action-bar';
import { createActionsBuilder } from '@/components/custom/actions-builder';
import { ResourceBindingsDataTable } from '@/components/custom/resource-bindings-table';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { DescribedSelect } from './described-select';
import { useSelectedResources } from '@/lib/atoms';
import { useMutate, useRead } from '@/lib/hooks';
import { ChevronDown, KeyRound, LoaderCircle, MoveUpRight, Pencil, Plus, Trash2, Variable } from 'lucide-react';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';
import { useQueryClient } from '@tanstack/react-query';
import { Link } from 'react-router';

export const ENV_DELIVERY_MODE = SecretDeliveryMode.EnvironmentVariable;
export const MOUNTED_FILE_DELIVERY_MODE = SecretDeliveryMode.MountedFile;
const INTERNAL_SECRET_INPUT: InternalSecretInput = { name: '', value: '' };
const EXTERNAL_SECRET_INPUT: ExternalSecretInput = {
  name: '',
  providerId: '',
  externalPath: '',
  externalKey: '',
  externalVersion: null,
};
type SecretSource = 'internal' | 'vault';

const EMPTY_RESOURCE_BINDINGS: ResourceBindingView[] = [];
const EMPTY_SECRET_DEFINITIONS: SecretDefinitionView[] = [];

export const ResourceBindingSummary = ({
  scope,
  resourceId,
  title = 'Bindings',
  description = 'Resource-specific values are managed in the Bindings tab. Global bindings are resolved during deploy.',
}: {
  scope: ResourceBindingScope.Stack | ResourceBindingScope.Deployment | ResourceBindingScope.SwarmService;
  resourceId: string;
  title?: string;
  description?: string;
}) => {
  const args = useMemo(() => ({ scope, resourceId }), [resourceId, scope]);
  const { data, isLoading } = useRead('getResourceBindings', args);
  const effectiveEntries = data?.data.effectiveEntries ?? [];
  const variableCount = effectiveEntries.filter((entry) => entry.kind === ResourceBindingKind.Variable).length;
  const secretCount = effectiveEntries.filter((entry) => entry.kind === ResourceBindingKind.Secret).length;

  const openEnvironmentTab = () => {
    window.location.hash = 'bindings';
  };

  return (
    <div className="rounded-sm border border-dashed bg-muted/20 px-4 py-3">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <div className="flex flex-col gap-1">
          <div className="text-sm font-medium">{title}</div>
          <div className="text-xs text-muted-foreground">{description}</div>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <span className="inline-flex items-center gap-1 rounded-sm border px-2 py-1 text-xs text-muted-foreground">
            <Variable className="size-3" />
            {isLoading ? <EmptyValue /> : variableCount} effective variables
          </span>
          <span className="inline-flex items-center gap-1 rounded-sm border border-dashed px-2 py-1 text-xs text-muted-foreground">
            <KeyRound className="size-3" />
            {isLoading ? <EmptyValue /> : secretCount} effective secrets
          </span>
          <Button type="button" variant="outline" size="sm" onClick={openEnvironmentTab}>
            Open Bindings
          </Button>
        </div>
      </div>
    </div>
  );
};

export const ResourceBindingsTab = ({
  scope,
  resourceId,
  disabled,
}: {
  scope: ResourceBindingScope.Stack | ResourceBindingScope.Deployment | ResourceBindingScope.SwarmService;
  resourceId: string;
  disabled?: boolean;
}) => {
  const args = useMemo(() => ({ scope, resourceId }), [resourceId, scope]);
  const secretQueryArgs = useMemo(() => ({ query: { scope, resourceId } }), [resourceId, scope]);
  const { data, isLoading } = useRead('getResourceBindings', args);
  const { data: secretsData } = useRead('listSecretDefinitions', secretQueryArgs);
  const serverEntries = data?.data.entries ?? EMPTY_RESOURCE_BINDINGS;
  const secrets = useMemo(() => secretsData?.data.secrets ?? EMPTY_SECRET_DEFINITIONS, [secretsData?.data.secrets]);
  const canCreateSecret = !disabled;
  const canManageGlobalSecrets = Boolean(secretsData?.data.capabilities.canWrite);
  const originalInputs = useMemo(() => serverEntries.map(toInputFromView), [serverEntries]);

  return (
    <ResourceBindingsTabEditor
      key={scope + ':' + resourceId}
      scope={scope}
      resourceId={resourceId}
      queryArgs={args}
      disabled={disabled}
      isLoading={isLoading}
      serverEntries={serverEntries}
      originalInputs={originalInputs}
      secrets={secrets}
      canCreateSecret={canCreateSecret}
      canManageGlobalSecrets={canManageGlobalSecrets}
      allowMountedFile={scope === ResourceBindingScope.Stack}
    />
  );
};

function bindingEditConflict(original: ResourceBindingView, entries: ResourceBindingView[]) {
  const current = entries.find((entry) => entry.id === original.id);
  if (!current) return 'This binding was deleted while you were editing. Copy your changes before closing.';
  if (
    current.name !== original.name ||
    current.kind !== original.kind ||
    current.value !== original.value ||
    current.secretId !== original.secretId ||
    current.secretDeliveryMode !== original.secretDeliveryMode ||
    current.targetPath !== original.targetPath
  ) {
    return 'This binding changed while you were editing. Copy your changes and reopen the binding to review it.';
  }
  return null;
}

const ResourceBindingsTabEditor = ({
  scope,
  resourceId,
  queryArgs,
  disabled,
  isLoading,
  serverEntries,
  originalInputs,
  secrets,
  canCreateSecret,
  canManageGlobalSecrets,
  allowMountedFile,
}: {
  scope: ResourceBindingScope.Stack | ResourceBindingScope.Deployment | ResourceBindingScope.SwarmService;
  resourceId: string;
  queryArgs: {
    scope: ResourceBindingScope.Stack | ResourceBindingScope.Deployment | ResourceBindingScope.SwarmService;
    resourceId: string;
  };
  disabled?: boolean;
  isLoading: boolean;
  serverEntries: ResourceBindingView[];
  originalInputs: NewResourceBinding[];
  secrets: SecretDefinitionView[];
  canCreateSecret: boolean;
  canManageGlobalSecrets: boolean;
  allowMountedFile?: boolean;
}) => {
  const queryClient = useQueryClient();
  const reconcile = useWorkloadReconciliation(scope, resourceId);
  const onBindingSaved = async (response: ResourceResponse<'getResourceBindings'>) => {
    const queryKey = ['getResourceBindings', queryArgs] as const;
    // A read started before the write must not replace the saved list.
    await queryClient.cancelQueries({ queryKey, exact: true });
    queryClient.setQueryData(queryKey, response);
    reconcile();
    void queryClient.invalidateQueries({ queryKey, exact: true });
    void queryClient.invalidateQueries({ queryKey: ['listSecretDefinitions'] });
  };
  const create = useMutate('createResourceBinding', { onSuccess: onBindingSaved });
  const update = useMutate('updateResourceBinding', { onSuccess: onBindingSaved });
  const updateExternalSecret = useMutate('updateExternalSecret');
  const testExternalSecret = useMutate('testExternalSecret');
  const [, setSelectedResources] = useSelectedResources<ResourceBindingView>('Binding');
  const [dialog, setDialog] = useState<{ entry: ResourceBindingView | null } | null>(null);
  const editingEntry = dialog?.entry;
  const conflict = editingEntry ? bindingEditConflict(editingEntry, serverEntries) : null;
  const [entryInput, setEntryInput] = useState<NewResourceBinding>(newVariableInput());
  const [editingStoredSecret, setEditingStoredSecret] = useState<SecretDefinitionView | null>(null);
  const [storedSecretInput, setStoredSecretInput] = useState<ExternalSecretInput>(EXTERNAL_SECRET_INPUT);
  const { data: providersData } = useRead('listSecretProviders', undefined, { enabled: editingStoredSecret != null });
  const providers = useMemo(() => providersData?.data.providers ?? [], [providersData?.data.providers]);

  const updateEntry = async (entryId: string, entry: NewResourceBinding) => {
    try {
      await update.mutateAsync({ scope, resourceId, data: toUpdateInput(entryId, entry) });
      toast.success('Resource binding updated');
      return true;
    } catch {
      toast.error(update.validationErrors ?? 'Failed to update resource binding');
      return false;
    }
  };

  const createEntry = useCallback(
    async (entry: NewResourceBinding, message: string) => {
      try {
        await create.mutateAsync({ scope, resourceId, data: entry });
        toast.success(message);
        return true;
      } catch {
        toast.error(create.validationErrors ?? 'Failed to create variable or secret');
        return false;
      }
    },
    [create, resourceId, scope],
  );

  const openAddVariable = () => {
    setEntryInput(newVariableInput());
    setDialog({ entry: null });
  };

  const openAddSecret = () => {
    setEntryInput(newSecretInput(secrets[0]));
    setDialog({ entry: null });
  };

  const openEdit = useCallback((entry: ResourceBindingView) => {
    setEntryInput(toInput(entry));
    setDialog({ entry });
  }, []);

  const openEditStoredSecret = (secret: SecretDefinitionView) => {
    if (secret.providerType !== SecretProviderType.VaultCompatibleKvV2) {
      toast.error('Only Vault-compatible stored secrets can be edited here.');
      return;
    }

    setEditingStoredSecret(secret);
    setStoredSecretInput(toExternalSecretInput(secret));
  };

  const addSecretBinding = useCallback(
    async (secret?: SecretDefinitionView) => {
      if (!secret) return false;
      const next = [...originalInputs, newSecretInput(secret)];
      if (hasDuplicateEntryName(next)) {
        toast.error('A variable or secret key with this name already exists on this resource.');
        return false;
      }

      return await createEntry(newSecretInput(secret), 'Secret added');
    },
    [createEntry, originalInputs],
  );
  const secretCreation = useSecretCreation(addSecretBinding, secrets, {
    scope,
    resourceId,
    allowExternalSecrets: canManageGlobalSecrets,
  });

  const saveDialogEntry = async () => {
    if (!dialog || conflict) return;
    const normalized = normalizeEntryInput(entryInput);
    const next =
      editingEntry == null
        ? [...originalInputs, normalized]
        : originalInputs.map((entry, index) => (serverEntries[index].id === editingEntry.id ? normalized : entry));

    if (hasDuplicateEntryName(next)) {
      toast.error('A variable or secret key with this name already exists on this resource.');
      return;
    }

    const saved = editingEntry
      ? await updateEntry(editingEntry.id, normalized)
      : await createEntry(normalized, 'Resource binding added');
    // A dismissed dialog may have been replaced while its write was pending.
    if (saved) setDialog((current) => (current === dialog ? null : current));
  };

  const saveStoredSecret = async () => {
    if (!editingStoredSecret) return;

    const payload: ExternalSecretPatch = normalizeExternalSecretInput(storedSecretInput);
    try {
      const result = await updateExternalSecret.mutateAsync({
        id: editingStoredSecret.id,
        data: payload,
      } as any);
      setEditingStoredSecret(null);
      await queryClient.invalidateQueries({ queryKey: ['listSecretDefinitions'] });
      reconcile();
      await queryClient.invalidateQueries({ queryKey: ['getResourceBindings', queryArgs] });
      toast.success('Stored secret updated');

      if (entryInput.secretId === editingStoredSecret.id) {
        setEntryInput((prev) => ({ ...prev, name: prev.name || result.data.name }));
      }
    } catch {
      toast.error(updateExternalSecret.validationErrors ?? 'Failed to update stored secret');
    }
  };

  const testStoredSecret = async () => {
    try {
      const result = await testExternalSecret.mutateAsync({
        data: toExternalSecretTestInput(storedSecretInput),
      } as any);

      if (result.data.success) {
        toast.success(result.data.message);
      } else {
        toast.error(result.data.message);
      }
    } catch {
      toast.error(testExternalSecret.validationErrors ?? 'Failed to test external secret');
    }
  };

  const displayEntries = useMemo(
    () =>
      serverEntries.map((entry) => ({
        ...entry,
        capabilities: {
          canRead: !disabled,
          canWrite: !disabled,
          canExecute: !disabled,
        },
      })),
    [disabled, serverEntries],
  );

  const actions = useMemo(
    () =>
      createResourceBindingActions({
        disabled,
        scope,
        resourceId,
        queryArgs,
        onEdit: openEdit,
      }),
    [disabled, openEdit, queryArgs, resourceId, scope],
  );

  useEffect(() => {
    return () => setSelectedResources([]);
  }, [setSelectedResources]);

  return (
    <div className="flex w-full flex-col gap-4">
      <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
        <div className="text-sm text-muted-foreground">
          Define resource-specific variables and secrets. Values here override global Bindings entries with the same
          name.
        </div>
        <div className="flex flex-wrap gap-2">
          <ResourceBindingAddDropdown
            disabled={disabled}
            hasSecrets={secrets.length > 0}
            canCreateSecret={canCreateSecret}
            onAddVariable={openAddVariable}
            onBindSecret={openAddSecret}
            onCreateSecret={() => secretCreation.setOpen(true)}
          />
        </div>
      </div>

      <TableSelectionScope>
        <ResourceBindingsDataTable
          items={displayEntries}
          secrets={secrets}
          isLoading={isLoading}
          actions={actions.dropdown}
        />

        <ActionBar type="Binding" items={displayEntries} actions={Object.values(actions.group)} />
      </TableSelectionScope>

      <GlobalBindingsLink />

      <ResourceBindingDialog
        open={dialog != null}
        input={entryInput}
        secrets={secrets}
        isPending={update.isPending || create.isPending}
        editing={editingEntry != null}
        conflict={conflict}
        allowMountedFile={allowMountedFile}
        onOpenChange={(open) => !open && setDialog(null)}
        onInputChange={setEntryInput}
        onSave={saveDialogEntry}
        onEditStoredSecret={openEditStoredSecret}
      />
      <EditExternalSecretDialog
        open={editingStoredSecret != null}
        input={storedSecretInput}
        providers={providers}
        isPending={updateExternalSecret.isPending}
        isTesting={testExternalSecret.isPending}
        onOpenChange={(open) => !open && setEditingStoredSecret(null)}
        onInputChange={setStoredSecretInput}
        onSave={saveStoredSecret}
        onTest={testStoredSecret}
      />
      <CreateSecretDialog {...secretCreation.dialogProps} />
    </div>
  );
};

const createResourceBindingActions = ({
  disabled,
  scope,
  resourceId,
  queryArgs,
  onEdit,
}: {
  disabled?: boolean;
  scope: ResourceBindingScope.Stack | ResourceBindingScope.Deployment | ResourceBindingScope.SwarmService;
  resourceId: string;
  queryArgs: {
    scope: ResourceBindingScope.Stack | ResourceBindingScope.Deployment | ResourceBindingScope.SwarmService;
    resourceId: string;
  };
  onEdit: (entry: ResourceBindingView) => void;
}) =>
  createActionsBuilder<ResourceBindingView>()
    .addAction({
      key: 'edit',
      type: 'command',
      icon: Pencil,
      requiredCapabilities: ['canWrite'],
      useHandler: ({ resources }) => {
        const selected = Array.isArray(resources) ? resources[0] : resources;
        const multiSelect = Array.isArray(resources) && resources.length > 1;

        return {
          canExecute: !disabled && !!selected && !multiSelect,
          run: () => {
            if (disabled || !selected || multiSelect) return;
            onEdit(selected);
          },
        };
      },
    })
    .addAction({
      key: 'delete',
      type: 'command',
      icon: Trash2,
      confirm: true,
      destructive: true,
      resourceType: 'Binding',
      requiredCapabilities: ['canWrite'],
      useHandler: ({ resources, title }) => {
        const selected = Array.isArray(resources) ? resources : [resources];
        const queryClient = useQueryClient();
        const reconcile = useWorkloadReconciliation(scope, resourceId);
        return useRemoveResourceAction(disabled ? [] : selected, {
          type: 'Binding',
          title,
          mutateKey: 'deleteResourceBinding',
          variables: (entry) => ({ scope, resourceId, id: entry.id }),
          onRemoved: async () => {
            reconcile();
            await queryClient.invalidateQueries({ queryKey: ['getResourceBindings', queryArgs] });
            await queryClient.invalidateQueries({ queryKey: ['listSecretDefinitions'] });
          },
          message: (count) => `${count} ${count === 1 ? 'binding' : 'bindings'} deleted`,
          rejectOnFailure: true,
        });
      },
    })
    .build();

const GlobalBindingsLink = () => (
  <div className="flex flex-row border border-dashed p-2 rounded-md items-center justify-center text-muted-foreground gap-2 ">
    <div>Global entries are inherited automatically and resolved during deploy.</div>
    <Link to="/bindings" className="flex gap-2 items-center justify-center cursor-pointer">
      <span>Global Bindings</span>
      <MoveUpRight className="h-3.5 w-3.5" />
    </Link>
  </div>
);

const ResourceBindingDialog = ({
  open,
  input,
  secrets,
  isPending,
  editing,
  conflict,
  allowMountedFile,
  onOpenChange,
  onInputChange,
  onSave,
  onEditStoredSecret,
}: {
  open: boolean;
  input: NewResourceBinding;
  secrets: SecretDefinitionView[];
  isPending: boolean;
  editing: boolean;
  conflict: string | null;
  allowMountedFile?: boolean;
  onOpenChange: (open: boolean) => void;
  onInputChange: (input: NewResourceBinding | ((prev: NewResourceBinding) => NewResourceBinding)) => void;
  onSave: () => void;
  onEditStoredSecret?: (secret: SecretDefinitionView) => void;
}) => {
  const isSecret = input.kind === ResourceBindingKind.Secret;
  const isMountedFile = input.secretDeliveryMode === MOUNTED_FILE_DELIVERY_MODE;
  const selectedSecret = isSecret ? secrets.find((secret) => secret.id === input.secretId) : undefined;
  const mountedFileTargetPathError = isMountedFile ? getMountedFileTargetPathError(input.targetPath) : null;
  const canSave =
    !conflict &&
    input.name.trim().length > 0 &&
    (!isSecret || (Boolean(input.secretId) && (!isMountedFile || mountedFileTargetPathError == null)));

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-137.5" onInteractOutside={(event) => event.preventDefault()}>
        <DialogHeader>
          <DialogTitle>{editing ? 'Edit entry' : isSecret ? 'Add secret key' : 'Add variable'}</DialogTitle>
          <DialogDescription>
            {isSecret
              ? 'Add a resource-specific runtime key that points to a stored secret.'
              : 'Add a resource-specific variable. It overrides a global variable with the same name.'}
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-4 py-4">
          <div>
            <Label>Name</Label>
            <Input
              value={input.name}
              placeholder="DATABASE_URL"
              onChange={(event) => onInputChange((prev) => ({ ...prev, name: event.target.value }))}
            />
          </div>
          {isSecret ? (
            <>
              <div>
                <Label>Secret</Label>
                <div className="flex gap-2">
                  <ResourceSelectorField
                    aria-label="Secret"
                    items={secrets}
                    selected={
                      selectedSecret ?? (input.secretId ? { id: input.secretId, name: input.secretId } : undefined)
                    }
                    allowClear={false}
                    disabled={secrets.length === 0}
                    className="flex-1"
                    placeholder={secrets.length ? 'Select secret' : 'No secrets'}
                    searchPlaceholder="Search secrets..."
                    onSelect={(secret) => secret && onInputChange((prev) => ({ ...prev, secretId: secret.id }))}
                  />
                  {selectedSecret?.providerType === SecretProviderType.VaultCompatibleKvV2 && onEditStoredSecret && (
                    <Button type="button" variant="outline" onClick={() => onEditStoredSecret(selectedSecret)}>
                      Edit Stored Secret
                    </Button>
                  )}
                </div>
              </div>
              {allowMountedFile && (
                <div>
                  <Label>Delivery</Label>
                  <DescribedSelect
                    value={input.secretDeliveryMode ?? ENV_DELIVERY_MODE}
                    onValueChange={(secretDeliveryMode) =>
                      onInputChange((prev) => ({
                        ...prev,
                        secretDeliveryMode:
                          secretDeliveryMode === MOUNTED_FILE_DELIVERY_MODE
                            ? MOUNTED_FILE_DELIVERY_MODE
                            : ENV_DELIVERY_MODE,
                        targetPath: secretDeliveryMode === MOUNTED_FILE_DELIVERY_MODE ? (prev.targetPath ?? '') : null,
                      }))
                    }
                    options={[
                      {
                        value: ENV_DELIVERY_MODE,
                        label: 'Environment variable',
                        description: 'Used for compose interpolation.',
                      },
                      {
                        value: MOUNTED_FILE_DELIVERY_MODE,
                        label: 'Mounted file',
                        description: 'A read-only container file for images that support *_FILE settings.',
                      },
                    ]}
                    aria-label="Source"
                    className="w-55"
                    contentClassName="w-80"
                  />
                </div>
              )}
              {allowMountedFile && isMountedFile && (
                <div>
                  <Label>Target path</Label>
                  <Input
                    value={input.targetPath ?? ''}
                    placeholder="/run/secrets/postgres_password"
                    onChange={(event) => onInputChange((prev) => ({ ...prev, targetPath: event.target.value }))}
                  />
                  <div className="mt-1 text-xs text-muted-foreground">
                    Absolute container file path, for example /run/secrets/postgres_password. Reference this path from a
                    compose *_FILE environment variable when the image supports it.
                  </div>
                  {mountedFileTargetPathError && (
                    <div className="mt-1 text-xs text-destructive">{mountedFileTargetPathError}</div>
                  )}
                </div>
              )}
            </>
          ) : (
            <div>
              <Label>Value</Label>
              <Input
                value={input.value ?? ''}
                placeholder="Value"
                onChange={(event) => onInputChange((prev) => ({ ...prev, value: event.target.value }))}
              />
            </div>
          )}
        </div>
        {conflict && (
          <p role="alert" className="text-sm text-status-warning-foreground">
            {conflict}
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)} disabled={isPending}>
            Cancel
          </Button>
          <Button onClick={onSave} disabled={!canSave || isPending}>
            Save
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
};

export const EditExternalSecretDialog = ({
  open,
  input,
  providers,
  isPending,
  isTesting,
  onOpenChange,
  onInputChange,
  onSave,
  onTest,
}: {
  open: boolean;
  input: ExternalSecretInput;
  providers: SecretProviderView[];
  isPending: boolean;
  isTesting: boolean;
  onOpenChange: (open: boolean) => void;
  onInputChange: (input: ExternalSecretInput | ((prev: ExternalSecretInput) => ExternalSecretInput)) => void;
  onSave: () => void;
  onTest: () => void;
}) => {
  const canSave = Boolean(
    input.name.trim() && input.providerId && input.externalPath.trim() && input.externalKey.trim(),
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
        <ExternalSecretFields input={input} providers={providers} onInputChange={onInputChange} />
        <DialogFooter>
          <Button type="button" variant="outline" onClick={() => onOpenChange(false)} disabled={isPending || isTesting}>
            Cancel
          </Button>
          <Button type="button" variant="outline" onClick={onTest} disabled={!canSave || isPending || isTesting}>
            Test {isTesting && <LoaderCircle className="ml-1 h-3.5 w-3.5 animate-spin" />}
          </Button>
          <Button type="button" onClick={onSave} disabled={!canSave || isPending || isTesting}>
            Save {isPending && <LoaderCircle className="ml-1 h-3.5 w-3.5 animate-spin" />}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
};

const ExternalSecretFields = ({
  input,
  providers,
  onInputChange,
}: {
  input: ExternalSecretInput;
  providers: SecretProviderView[];
  onInputChange: (input: ExternalSecretInput | ((prev: ExternalSecretInput) => ExternalSecretInput)) => void;
}) => (
  <div className="grid gap-4">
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
          providers.find((provider) => provider.id === input.providerId) ??
          (input.providerId ? { id: input.providerId, name: input.providerId } : undefined)
        }
        allowClear={false}
        disabled={providers.length === 0}
        placeholder={providers.length ? 'Select provider' : 'No providers'}
        searchPlaceholder="Search providers..."
        onSelect={(provider) => provider && onInputChange((prev) => ({ ...prev, providerId: provider.id }))}
      />
      <span className="text-xs text-muted-foreground">
        Create providers in the Secret Providers section. The secret value is fetched only during apply.
      </span>
    </div>
    <LabeledInput
      label="Path"
      value={input.externalPath}
      onChange={(externalPath) => onInputChange((prev) => ({ ...prev, externalPath }))}
      placeholder="apps/api/prod"
      description="Path inside the selected mount. Do not include the mount name, /v1, or /data."
    />
    <LabeledInput
      label="Key"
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

const getMountedFileTargetPathError = (targetPath?: string | null): string | null => {
  const value = targetPath?.trim();
  if (!value) return 'Target path is required.';
  if (!value.startsWith('/') || value.includes('\\')) return 'Use an absolute Linux container path.';
  if (value === '/' || value.endsWith('/')) return 'Target path must point to a file.';
  if (value.split('/').some((segment) => segment === '.' || segment === '..')) {
    return 'Target path cannot contain relative path segments.';
  }
  if (
    value === '/etc/passwd' ||
    value === '/etc/shadow' ||
    value.startsWith('/proc/') ||
    value.startsWith('/sys/') ||
    value.startsWith('/dev/')
  ) {
    return 'Target path uses a protected container path.';
  }

  return null;
};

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

export const ResourceBindingAddDropdown = ({
  disabled,
  hasSecrets,
  canCreateSecret,
  onAddVariable,
  onBindSecret,
  onCreateSecret,
}: {
  disabled?: boolean;
  hasSecrets: boolean;
  canCreateSecret: boolean;
  onAddVariable: () => void;
  onBindSecret: () => void;
  onCreateSecret: () => void;
}) => (
  <DropdownMenu>
    <DropdownMenuTrigger asChild>
      <Button type="button" variant="outline" size="sm" disabled={disabled} className="h-9">
        Add Binding
        <ChevronDown className="size-3.5" />
      </Button>
    </DropdownMenuTrigger>
    <DropdownMenuContent align="end" className="min-w-40">
      <DropdownMenuItem onClick={onAddVariable}>
        <Variable className="size-3.5" />
        Add variable
      </DropdownMenuItem>
      <DropdownMenuItem disabled={!hasSecrets} onClick={onBindSecret}>
        <KeyRound className="size-3.5" />
        Add secret key
      </DropdownMenuItem>
      <DropdownMenuItem disabled={!canCreateSecret} onClick={onCreateSecret}>
        <Plus className="size-3.5" />
        Create stored secret
      </DropdownMenuItem>
    </DropdownMenuContent>
  </DropdownMenu>
);

export const useSecretCreation = (
  addSecretBinding: (secret?: SecretDefinitionView) => boolean | Promise<boolean>,
  existingSecrets: SecretDefinitionView[] = EMPTY_SECRET_DEFINITIONS,
  options?: {
    scope: ResourceBindingScope.Stack | ResourceBindingScope.Deployment | ResourceBindingScope.SwarmService;
    resourceId: string;
    allowExternalSecrets: boolean;
  },
) => {
  const queryClient = useQueryClient();
  const createInternalSecret = useMutate('createInternalSecret');
  const createExternalSecret = useMutate('createExternalSecret');
  const testExternalSecret = useMutate('testExternalSecret');
  const [open, setOpen] = useState(false);
  const [selectedSource, setSource] = useState<SecretSource>('internal');
  const [internalInput, setInternalInput] = useState<InternalSecretInput>(INTERNAL_SECRET_INPUT);
  const [externalDraft, setExternalInput] = useState<ExternalSecretInput>(EXTERNAL_SECRET_INPUT);
  const allowExternalSecrets = options?.allowExternalSecrets ?? true;
  const source = allowExternalSecrets ? selectedSource : 'internal';
  const { data: providersData } = useRead('listSecretProviders', undefined, {
    enabled: allowExternalSecrets && open && source === 'vault',
  });
  const providers = useMemo(() => providersData?.data.providers ?? [], [providersData?.data.providers]);

  const externalInput = { ...externalDraft, providerId: externalDraft.providerId || providers[0]?.id || '' };

  const resetSecretInputs = () => {
    setInternalInput(INTERNAL_SECRET_INPUT);
    setExternalInput({ ...EXTERNAL_SECRET_INPUT, providerId: providers[0]?.id ?? '' });
  };

  const createSecret = async () => {
    const requestedName = (source === 'internal' ? internalInput.name : externalInput.name).trim();
    const existingSecret = existingSecrets.find((secret) => secret.name.toLowerCase() === requestedName.toLowerCase());
    if (existingSecret) {
      const added = await addSecretBinding(existingSecret);
      if (!added) return;
      resetSecretInputs();
      setOpen(false);
      return;
    }

    try {
      const result =
        source === 'internal'
          ? await createInternalSecret.mutateAsync({
              query: options ? { scope: options.scope, resourceId: options.resourceId } : undefined,
              data: internalInput,
            })
          : await createExternalSecret.mutateAsync({
              data: normalizeExternalSecretInput(externalInput),
            });

      const added = await addSecretBinding(result.data);
      if (!added) return;
      resetSecretInputs();
      setOpen(false);
      await queryClient.invalidateQueries({ queryKey: ['listSecretDefinitions'] });
    } catch {
      toast.error(
        source === 'internal'
          ? (createInternalSecret.validationErrors ?? 'Failed to create secret')
          : (createExternalSecret.validationErrors ?? 'Failed to create external secret'),
      );
    }
  };

  const testSecret = async () => {
    try {
      const result = await testExternalSecret.mutateAsync({
        data: toExternalSecretTestInput(externalInput),
      } as any);

      if (result.data.success) {
        toast.success(result.data.message);
      } else {
        toast.error(result.data.message);
      }
    } catch {
      toast.error(testExternalSecret.validationErrors ?? 'Failed to test external secret');
    }
  };

  return {
    setOpen,
    dialogProps: {
      open,
      source,
      allowExternalSecrets,
      providers,
      internalInput,
      externalInput,
      isPending: createInternalSecret.isPending || createExternalSecret.isPending,
      isTesting: testExternalSecret.isPending,
      onOpenChange: setOpen,
      onSourceChange: setSource,
      onInternalInputChange: setInternalInput,
      onExternalInputChange: setExternalInput,
      onCreate: createSecret,
      onTest: testSecret,
    },
  };
};

export const normalizeExternalSecretInput = (input: ExternalSecretInput): ExternalSecretInput => ({
  ...input,
  externalPath: input.externalPath.trim().replace(/^\/+|\/+$/g, ''),
  externalVersion: input.externalVersion ?? null,
});

export const toExternalSecretInput = (secret: SecretDefinitionView): ExternalSecretInput => ({
  name: secret.name,
  providerId: secret.providerId ?? '',
  externalPath: secret.externalPath ?? '',
  externalKey: secret.externalKey ?? '',
  externalVersion: secret.externalVersion ?? null,
});

export const toExternalSecretTestInput = (input: ExternalSecretInput): TestExternalSecretInput => {
  const normalized = normalizeExternalSecretInput(input);
  return {
    providerId: normalized.providerId,
    externalPath: normalized.externalPath,
    externalKey: normalized.externalKey,
    externalVersion: normalized.externalVersion,
  };
};

export const CreateSecretDialog = ({
  open,
  source,
  allowExternalSecrets,
  providers,
  internalInput,
  externalInput,
  isPending,
  isTesting,
  onOpenChange,
  onSourceChange,
  onInternalInputChange,
  onExternalInputChange,
  onCreate,
  onTest,
}: {
  open: boolean;
  source: SecretSource;
  allowExternalSecrets: boolean;
  providers: SecretProviderView[];
  internalInput: InternalSecretInput;
  externalInput: ExternalSecretInput;
  isPending: boolean;
  isTesting: boolean;
  onOpenChange: (open: boolean) => void;
  onSourceChange: (source: SecretSource) => void;
  onInternalInputChange: (input: InternalSecretInput | ((prev: InternalSecretInput) => InternalSecretInput)) => void;
  onExternalInputChange: (input: ExternalSecretInput | ((prev: ExternalSecretInput) => ExternalSecretInput)) => void;
  onCreate: () => void;
  onTest: () => void;
}) => {
  const canCreate =
    source === 'internal'
      ? Boolean(internalInput.name.trim())
      : Boolean(
          externalInput.name.trim() &&
          externalInput.providerId &&
          externalInput.externalPath.trim() &&
          externalInput.externalKey.trim(),
        );

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-137.5" onInteractOutside={(e) => e.preventDefault()}>
        <DialogHeader>
          <DialogTitle>Create Stored Secret</DialogTitle>
          <DialogDescription>
            {allowExternalSecrets
              ? 'Internal secrets are stored encrypted by Citadel. Vault secrets store only the provider reference and are resolved during deploy.'
              : 'Internal secrets are stored encrypted by Citadel and redacted from logs.'}
          </DialogDescription>
        </DialogHeader>
        <div className="grid gap-4">
          {allowExternalSecrets && (
            <div className="grid gap-1.5 text-sm">
              <span className="text-xs text-muted-foreground">Source</span>
              <Select value={source} onValueChange={(value) => onSourceChange(value as SecretSource)}>
                <SelectTrigger className="w-55" aria-label="Source">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="internal">Internal encrypted</SelectItem>
                  <SelectItem value="vault">Vault-compatible KV v2</SelectItem>
                </SelectContent>
              </Select>
            </div>
          )}

          {source === 'internal' ? (
            <>
              <LabeledInput
                label="Name"
                value={internalInput.name}
                onChange={(name) => onInternalInputChange((prev) => ({ ...prev, name }))}
                placeholder="API_KEY"
                description="Default runtime key used when this secret is added to a resource."
              />
              <LabeledInput
                label="Value"
                type="password"
                value={internalInput.value}
                onChange={(value) => onInternalInputChange((prev) => ({ ...prev, value }))}
                placeholder="Secret value"
                description="Stored encrypted and redacted from logs."
              />
            </>
          ) : (
            <>
              <LabeledInput
                label="Name"
                value={externalInput.name}
                onChange={(name) => onExternalInputChange((prev) => ({ ...prev, name }))}
                placeholder="API_KEY"
                description="Default runtime key used when this secret is added to a resource."
              />
              <div className="grid gap-1.5 text-sm">
                <span className="text-xs text-muted-foreground">Provider</span>
                <ResourceSelectorField
                  aria-label="Provider"
                  items={providers}
                  selected={
                    providers.find((provider) => provider.id === externalInput.providerId) ??
                    (externalInput.providerId
                      ? { id: externalInput.providerId, name: externalInput.providerId }
                      : undefined)
                  }
                  allowClear={false}
                  disabled={providers.length === 0}
                  className="w-55"
                  placeholder={providers.length ? 'Select provider' : 'No providers'}
                  searchPlaceholder="Search providers..."
                  onSelect={(provider) =>
                    provider && onExternalInputChange((prev) => ({ ...prev, providerId: provider.id }))
                  }
                />
                <span className="text-xs text-muted-foreground">
                  Create providers in the Secret Providers section. The secret value is fetched only during apply.
                </span>
              </div>
              <LabeledInput
                label="Path"
                value={externalInput.externalPath}
                onChange={(externalPath) => onExternalInputChange((prev) => ({ ...prev, externalPath }))}
                placeholder="apps/api/prod"
                description="Path inside the selected mount. Do not include the mount name, /v1, or /data."
              />
              <LabeledInput
                label="Key"
                value={externalInput.externalKey}
                onChange={(externalKey) => onExternalInputChange((prev) => ({ ...prev, externalKey }))}
                placeholder="api_key"
                description="Field name inside the Vault secret data object."
              />
              <LabeledInput
                label="Version"
                type="number"
                value={externalInput.externalVersion?.toString() ?? ''}
                onChange={(value) =>
                  onExternalInputChange((prev) => ({ ...prev, externalVersion: value ? Number(value) : null }))
                }
                placeholder="Latest"
                description="Leave empty to resolve the latest version."
              />
            </>
          )}
        </div>
        <DialogFooter>
          <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          {source === 'vault' && (
            <Button type="button" variant="outline" onClick={onTest} disabled={!canCreate || isPending || isTesting}>
              Test {isTesting && <LoaderCircle className="ml-1 h-3.5 w-3.5 animate-spin" />}
            </Button>
          )}
          <Button type="button" onClick={onCreate} disabled={!canCreate || isPending}>
            Create {isPending && <LoaderCircle className="ml-1 h-3.5 w-3.5 animate-spin" />}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
};

export const toInput = (entry: ResourceBindingView): NewResourceBinding => ({
  name: entry.name,
  kind: entry.kind,
  value: entry.kind === ResourceBindingKind.Variable ? (entry.value ?? '') : null,
  secretId: entry.kind === ResourceBindingKind.Secret ? entry.secretId : null,
  secretDeliveryMode:
    entry.kind === ResourceBindingKind.Secret ? (entry.secretDeliveryMode ?? ENV_DELIVERY_MODE) : null,
  targetPath: entry.kind === ResourceBindingKind.Secret ? (entry.targetPath ?? null) : null,
});

const newVariableInput = (): NewResourceBinding => ({
  name: '',
  kind: ResourceBindingKind.Variable,
  value: '',
  secretId: null,
  secretDeliveryMode: null,
  targetPath: null,
});

const newSecretInput = (secret?: SecretDefinitionView): NewResourceBinding => ({
  name: secret?.name ?? '',
  kind: ResourceBindingKind.Secret,
  value: null,
  secretId: secret?.id ?? null,
  secretDeliveryMode: ENV_DELIVERY_MODE,
  targetPath: null,
});

const normalizeEntryInput = (entry: NewResourceBinding): NewResourceBinding => ({
  name: entry.name,
  kind: entry.kind,
  value: entry.kind === ResourceBindingKind.Variable ? (entry.value ?? '') : null,
  secretId: entry.kind === ResourceBindingKind.Secret ? entry.secretId : null,
  secretDeliveryMode:
    entry.kind === ResourceBindingKind.Secret ? (entry.secretDeliveryMode ?? ENV_DELIVERY_MODE) : null,
  targetPath: entry.kind === ResourceBindingKind.Secret ? (entry.targetPath ?? null) : null,
});

const toUpdateInput = (id: string, entry: NewResourceBinding): ResourceBindingInput => ({
  id,
  ...normalizeEntryInput(entry),
});

const hasDuplicateEntryName = (entries: NewResourceBinding[]): boolean => {
  const names = new Set<string>();
  for (const entry of entries) {
    const name = entry.name.trim().toLowerCase();
    if (names.has(name)) return true;
    names.add(name);
  }

  return false;
};

export const toInputFromView = (entry: ResourceBindingView): NewResourceBinding => ({
  name: entry.name,
  kind: entry.kind,
  value: entry.kind === ResourceBindingKind.Variable ? (entry.value ?? '') : null,
  secretId: entry.kind === ResourceBindingKind.Secret ? entry.secretId : null,
  secretDeliveryMode:
    entry.kind === ResourceBindingKind.Secret ? (entry.secretDeliveryMode ?? ENV_DELIVERY_MODE) : null,
  targetPath: entry.kind === ResourceBindingKind.Secret ? (entry.targetPath ?? null) : null,
});
