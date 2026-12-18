import {
  ResourceBindingKind,
  SecretDeliveryMode,
  type ResourceBindingInput,
  type NewResourceBinding,
  type SecretDefinitionView,
  type ExternalSecretInput,
  type TestExternalSecretInput,
} from '@/api/generated/api.types';

export const EXTERNAL_SECRET_INPUT: ExternalSecretInput = {
  name: '',
  providerId: '',
  externalPath: '',
  externalKey: '',
  externalVersion: null,
};

export const newVariableInput = (): NewResourceBinding => ({
  name: '',
  kind: ResourceBindingKind.Variable,
  value: '',
  secretId: null,
  secretDeliveryMode: null,
  targetPath: null,
});

export const newSecretInput = (secret?: SecretDefinitionView): NewResourceBinding => ({
  name: secret?.name ?? '',
  kind: ResourceBindingKind.Secret,
  value: null,
  secretId: secret?.id ?? null,
  secretDeliveryMode: SecretDeliveryMode.EnvironmentVariable,
  targetPath: null,
});

export const normalizeEntryInput = (entry: NewResourceBinding): NewResourceBinding => ({
  name: entry.name,
  kind: entry.kind,
  value: entry.kind === ResourceBindingKind.Variable ? (entry.value ?? '') : null,
  secretId: entry.kind === ResourceBindingKind.Secret ? entry.secretId : null,
  secretDeliveryMode:
    entry.kind === ResourceBindingKind.Secret
      ? (entry.secretDeliveryMode ?? SecretDeliveryMode.EnvironmentVariable)
      : null,
  targetPath: entry.kind === ResourceBindingKind.Secret ? (entry.targetPath ?? null) : null,
});

export const toUpdateInput = (id: string, entry: NewResourceBinding): ResourceBindingInput => ({
  id,
  ...normalizeEntryInput(entry),
});

export const hasDuplicateEntryName = (entries: NewResourceBinding[]): boolean => {
  const names = new Set<string>();
  for (const entry of entries) {
    const name = entry.name.trim().toLowerCase();
    if (names.has(name)) return true;
    names.add(name);
  }

  return false;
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
