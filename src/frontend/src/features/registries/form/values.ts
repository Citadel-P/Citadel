import { RegistryKind, RegistryOwnerKind, RegistryPatch, RegistrySpec } from '@/api/generated/api.types';
export function registrySettings(kind: RegistryKind): RegistrySpec {
  return kind === RegistryKind.GitHub
    ? { $type: kind, nameSpace: '', ownerKind: RegistryOwnerKind.Organization }
    : { $type: kind };
}
export function registryUpdate(value: RegistryPatch, rowVersion: number): RegistryPatch {
  const config = value.configuration;
  if (config?.$type === 'Custom' && !config.nameSpace)
    return { ...value, rowVersion, configuration: { $type: 'Custom' } };
  return { ...value, rowVersion };
}
