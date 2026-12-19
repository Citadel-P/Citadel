import { SecretDeliveryMode } from '@/api/generated/api.types';
import {
  EXTERNAL_SECRET_INPUT,
  newVariableInput,
  newSecretInput,
  normalizeEntryInput,
  toUpdateInput,
  toExternalSecretTestInput,
  hasDuplicateEntryName,
} from './resource-binding-input';

it('keeps only fields for the chosen binding kind when editing a saved binding', () => {
  const variable = { ...newVariableInput(), name: 'PORT', value: '8000' };
  const secret = {
    ...newSecretInput(),
    name: 'TOKEN',
    secretId: 'ref',
    secretDeliveryMode: SecretDeliveryMode.MountedFile,
    targetPath: '/run/secrets/token',
  };
  expect(toUpdateInput('binding', { ...secret, value: 'old variable' })).toEqual({ id: 'binding', ...secret });
  expect(normalizeEntryInput({ ...secret, kind: variable.kind, name: variable.name, value: variable.value })).toEqual(
    variable,
  );
  const view = { ...secret, id: 'row', providerName: 'vault', secretDeliveryMode: null, targetPath: null };
  expect(normalizeEntryInput(view)).toEqual({ ...newSecretInput(), name: 'TOKEN', secretId: 'ref' });
});

it('checks trimmed names across variables and secrets without case sensitivity', () => {
  const entries = [
    { ...newVariableInput(), name: ' Token ' },
    { ...newSecretInput(), name: 'TOKEN' },
  ];
  expect(hasDuplicateEntryName(entries)).toBe(true);
  expect(hasDuplicateEntryName([{ ...entries[0], name: 'TOKEN_ID' }, entries[1]])).toBe(false);
});

it('sends only the provider lookup fields when testing an external secret', () => {
  expect(
    toExternalSecretTestInput({
      ...EXTERNAL_SECRET_INPUT,
      name: 'APP',
      providerId: 'provider',
      externalPath: ' /apps/test/ ',
      externalKey: 'password',
    }),
  ).toEqual({ providerId: 'provider', externalPath: 'apps/test', externalKey: 'password', externalVersion: null });
});
