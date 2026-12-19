import {
  type SecretDefinitionView,
  type ExternalSecretInput,
  type TestExternalSecretInput,
} from '@/api/generated/api.types';

export const EXTERNAL_SECRET_INPUT: ExternalSecretInput = {
  name: '',
  credentialId: '',
  externalPath: '',
  externalKey: '',
  externalVersion: null,
};

export const normalizeExternalSecretInput = (input: ExternalSecretInput): ExternalSecretInput => ({
  ...input,
  externalPath: input.externalPath.replace(/^[\s/]+|[\s/]+$/g, ''),
  externalKey: input.externalKey.trim(),
  externalVersion: input.externalVersion ?? null,
});

export const toExternalSecretInput = (secret: SecretDefinitionView): ExternalSecretInput => ({
  name: secret.name,
  credentialId: secret.credentialId ?? '',
  externalPath: secret.externalPath ?? '',
  externalKey: secret.externalKey ?? '',
  externalVersion: secret.externalVersion ?? null,
});

export const toExternalSecretTestInput = (input: ExternalSecretInput): TestExternalSecretInput => {
  const normalized = normalizeExternalSecretInput(input);
  return {
    credentialId: normalized.credentialId,
    externalPath: normalized.externalPath,
    externalKey: normalized.externalKey,
    externalVersion: normalized.externalVersion,
  };
};

export const bindingSources = ['Citadel', 'Vault / OpenBao', 'Restricted'];

export function bindingSource(secret?: SecretDefinitionView) {
  if (secret?.providerType === 'InternalEncrypted') return 'Citadel';
  return secret?.credentialId ? 'Vault / OpenBao' : 'Restricted';
}

export function savedSecretLabel(secret: SecretDefinitionView, localScope = 'Local') {
  const connection = secret.credentialName ?? bindingSource(secret);
  const scope = secret.global ? 'Global' : localScope;
  return [
    secret.name,
    connection,
    scope,
    secret.externalPath,
    secret.externalKey,
    secret.externalVersion ? 'v' + secret.externalVersion : undefined,
  ]
    .filter(Boolean)
    .join(' · ');
}

export function savedSecretOptions(secrets: SecretDefinitionView[], localScope = 'Local') {
  const options = secrets.map((secret) => ({ id: secret.id, name: savedSecretLabel(secret, localScope) }));
  const counts = new Map<string, number>();
  for (const { name } of options) counts.set(name, (counts.get(name) ?? 0) + 1);
  return options.map(({ id, name }) => ({
    id,
    name: counts.get(name) === 1 ? name : name + ' · ' + id.slice(-8),
  }));
}
