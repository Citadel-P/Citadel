import { EXTERNAL_SECRET_INPUT, isReferenceComplete, toExternalSecretTestInput } from './resource-binding-input';

it('sends only the provider lookup fields when testing an external secret', () => {
  expect(
    toExternalSecretTestInput({
      ...EXTERNAL_SECRET_INPUT,
      name: 'APP',
      credentialId: 'provider',
      externalPath: ' / apps/test / ',
      externalKey: ' password ',
    }),
  ).toEqual({
    method: 'VaultKvV2',
    credentialId: 'provider',
    externalPath: 'apps/test',
    externalKey: 'password',
    externalVersion: null,
  });
});

it('preserves root folders and omits incompatible fields after a provider change', () => {
  const draft = {
    ...EXTERNAL_SECRET_INPUT,
    credentialId: 'provider',
    externalPath: '/',
    externalKey: 'MixedCase',
    externalVersion: 4,
  };
  expect(toExternalSecretTestInput({ ...draft, method: 'Infisical' })).toEqual({
    credentialId: 'provider',
    method: 'Infisical',
    externalPath: '/',
    externalKey: 'MixedCase',
  });
  expect(toExternalSecretTestInput({ ...draft, method: 'Doppler' })).toEqual({
    credentialId: 'provider',
    method: 'Doppler',
    externalKey: 'MixedCase',
  });
});

it('validates paths after normalization and only accepts a positive int32 Vault version', () => {
  const draft = { ...EXTERNAL_SECRET_INPUT, credentialId: 'provider', externalPath: '/', externalKey: 'Key' };
  expect(isReferenceComplete(draft)).toBe(false);
  expect(isReferenceComplete({ ...draft, method: 'Infisical' })).toBe(true);
  expect(isReferenceComplete({ ...draft, method: 'Doppler', externalPath: '' })).toBe(true);
  for (const version of [0, -1, 0.5, 2_147_483_648]) {
    expect(isReferenceComplete({ ...draft, externalPath: 'apps/api', externalVersion: version })).toBe(false);
  }
  expect(isReferenceComplete({ ...draft, externalPath: 'apps/api', externalVersion: 1 })).toBe(true);
});
