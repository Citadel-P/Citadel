import {
  type SecretDefinitionView,
  type ExternalSecretInput,
  type TestExternalSecretInput,
} from '@/api/generated/api.types';

export interface ExternalDraft {
  method: 'VaultKvV2' | 'Infisical' | 'Doppler';
  name: string;
  credentialId: string;
  externalPath: string;
  externalKey: string;
  externalVersion: number | null;
}

export function emptyReference(credentialId = '', method?: string): ExternalDraft {
  return {
    method: method === 'Infisical' || method === 'Doppler' ? method : 'VaultKvV2',
    name: '',
    credentialId,
    externalPath: method === 'Infisical' ? '/' : '',
    externalKey: '',
    externalVersion: null,
  };
}
export const EXTERNAL_SECRET_INPUT = emptyReference();

export function toExternalSecretTestInput(input: ExternalDraft): TestExternalSecretInput {
  const { method, credentialId, externalPath, externalKey, externalVersion } = input;
  if (method === 'Doppler') return { method, credentialId, externalKey };
  if (method === 'Infisical') return { method, credentialId, externalKey, externalPath };
  return {
    method,
    credentialId,
    externalPath: externalPath.replace(/^[\s/]+|[\s/]+$/g, ''),
    externalKey: externalKey.trim(),
    externalVersion,
  };
}

export function isReferenceComplete(input: ExternalDraft) {
  const reference = toExternalSecretTestInput(input);
  if (!reference.credentialId || !reference.externalKey.trim()) return false;
  if (reference.method === 'Doppler') return true;
  if (!reference.externalPath?.trim()) return false;
  if (reference.method === 'Infisical') return true;
  const version = reference.externalVersion;
  return version == null || (Number.isInteger(version) && version > 0 && version <= 2_147_483_647);
}

export const normalizeExternalSecretInput = (input: ExternalDraft): ExternalSecretInput => ({
  name: input.name,
  reference: toExternalSecretTestInput(input),
});

export const toExternalSecretInput = (secret: SecretDefinitionView): ExternalDraft => ({
  ...emptyReference(secret.credentialId ?? '', secret.providerType),
  name: secret.name,
  externalPath: secret.externalPath ?? (secret.providerType === 'Infisical' ? '/' : ''),
  externalKey: secret.externalKey ?? '',
  externalVersion: secret.externalVersion ?? null,
});

export const bindingSources = ['Citadel', 'Vault / OpenBao', 'Infisical', 'Doppler', 'Restricted'];

export function bindingSource(secret?: SecretDefinitionView) {
  if (secret?.providerType === 'InternalEncrypted') return 'Citadel';
  if (!secret?.credentialId) return 'Restricted';
  return secret.providerType === 'Infisical' || secret.providerType === 'Doppler'
    ? secret.providerType
    : 'Vault / OpenBao';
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
  const options = secrets.map((secret) => ({
    id: secret.id,
    name: savedSecretLabel(secret, localScope),
    source: bindingSource(secret),
  }));
  const counts = new Map<string, number>();
  for (const { name } of options) counts.set(name, (counts.get(name) ?? 0) + 1);
  return options.map(({ id, name, source }) => ({
    id,
    source,
    name: counts.get(name) === 1 ? name : name + ' · ' + id.slice(-8),
  }));
}
