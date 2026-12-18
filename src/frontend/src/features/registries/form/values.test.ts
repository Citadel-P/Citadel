import { RegistryKind } from '@/api/generated/api.types';
import { registrySettings, registryUpdate } from './values';
it('keeps login material out of provider settings and preserves omitted authentication', () => {
  expect(registrySettings(RegistryKind.GitHub)).toEqual({ $type: 'GitHub', ownerKind: 'Organization', nameSpace: '' });
  expect(registryUpdate({ configuration: { $type: 'Custom', nameSpace: '' } }, 7)).toEqual({
    configuration: { $type: 'Custom' },
    rowVersion: 7,
  });
  expect(registryUpdate({ authentication: { kind: 'Anonymous' } }, 9)).toEqual({
    authentication: { kind: 'Anonymous' },
    rowVersion: 9,
  });
});
