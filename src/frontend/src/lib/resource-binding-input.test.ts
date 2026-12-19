import { EXTERNAL_SECRET_INPUT, toExternalSecretTestInput } from './resource-binding-input';

it('sends only the provider lookup fields when testing an external secret', () => {
  expect(
    toExternalSecretTestInput({
      ...EXTERNAL_SECRET_INPUT,
      name: 'APP',
      credentialId: 'provider',
      externalPath: ' / apps/test / ',
      externalKey: ' password ',
    }),
  ).toEqual({ credentialId: 'provider', externalPath: 'apps/test', externalKey: 'password', externalVersion: null });
});
